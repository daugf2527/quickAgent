//! Embedded in-window Word Studio (`.docx`) update handlers, powered by `rust_docx`.

use crate::QuickAgentApp;
use crate::kernel::{open_path_in_os, pick_local_files_dialog, strip_verbatim_prefix};
use crate::state::*;
use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use iced::Task;
use rust_docx::ast::{Align, Block, Cell, Document, Media, Row, Run};
use rust_docx::{ooxml, ops};
use std::path::{Path, PathBuf};

fn scan_workspace_word_files(root: &str) -> Vec<WordFileEntry> {
    let root_path = Path::new(root);
    if !root_path.is_dir() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let walker = ignore::WalkBuilder::new(root_path)
        .hidden(false)
        .git_ignore(true)
        .filter_entry(|entry| {
            let name = entry.file_name().to_string_lossy();
            !matches!(
                name.as_ref(),
                ".git" | "target" | "node_modules" | "dist" | ".venv" | "__pycache__" | "bundled_plugins"
            )
        })
        .max_depth(Some(6))
        .build();

    for entry in walker.flatten() {
        if !entry.file_type().is_some_and(|ft| ft.is_file()) {
            continue;
        }
        let path = entry.path();
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();
        if ext == "docx"
            && let Ok(rel) = path.strip_prefix(root_path)
        {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("document.docx")
                .to_owned();
            if name.starts_with("~$") {
                continue;
            }
            let rel_path = rel.to_string_lossy().replace('\\', "/");
            let abs_path = strip_verbatim_prefix(&path.to_string_lossy()).replace('\\', "/");
            out.push(WordFileEntry {
                name,
                rel_path,
                abs_path,
            });
        }
        if out.len() >= 160 {
            break;
        }
    }
    out.sort_by(|a, b| a.rel_path.cmp(&b.rel_path));
    out
}

fn resolve_word_path(ws: &str, raw: &str) -> PathBuf {
    let clean = strip_verbatim_prefix(raw);
    let p = Path::new(&clean);
    if p.is_absolute() || ws.trim().is_empty() {
        p.to_path_buf()
    } else {
        Path::new(ws).join(p)
    }
}

fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("创建目录失败：{e}"))?;
    }
    let tmp = path.with_extension(format!(
        "docx.tmp.{}",
        std::process::id()
    ));
    std::fs::write(&tmp, bytes).map_err(|e| format!("写入临时文件失败：{e}"))?;
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        // Windows fallback when destination already exists
        std::fs::write(path, bytes).map_err(|e| format!("保存失败（{err} / {e}）"))?;
    }
    Ok(())
}

fn mutate_selected_runs(st: &mut WordStudioState, f: impl FnOnce(&mut Vec<Run>)) -> bool {
    let Some(idx) = st.selected_block else {
        return false;
    };
    let Some(block) = st.document.blocks.get_mut(idx) else {
        return false;
    };
    if let Some(runs) = block.runs_mut() {
        if runs.is_empty() {
            runs.push(Run::default());
        }
        f(runs);
        return true;
    }
    if let Block::Table { rows, .. } = block
        && let Some((r, c)) = st.selected_cell
        && let Some(cell) = rows.get_mut(r).and_then(|row| row.cells.get_mut(c))
        && let Some(first) = cell.blocks.first_mut()
        && let Some(runs) = first.runs_mut()
    {
        if runs.is_empty() {
            runs.push(Run::default());
        }
        f(runs);
        return true;
    }
    false
}

fn update_runs_text(runs: &mut Vec<Run>, new_text: String) {
    let template = runs.first().cloned().unwrap_or_default();
    *runs = vec![Run {
        text: new_text,
        ..template
    }];
}

fn probe_image_mime_and_size(bytes: &[u8]) -> Option<(&'static str, f64, f64)> {
    if bytes.len() >= 24 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]).max(1) as f64;
        let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]).max(1) as f64;
        return Some(("image/png", w, h));
    }
    if bytes.len() >= 10 && (bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a")) {
        let w = u16::from_le_bytes([bytes[6], bytes[7]]).max(1) as f64;
        let h = u16::from_le_bytes([bytes[8], bytes[9]]).max(1) as f64;
        return Some(("image/gif", w, h));
    }
    if bytes.len() >= 26 && bytes.starts_with(b"BM") {
        let w = i32::from_le_bytes([bytes[18], bytes[19], bytes[20], bytes[21]]).unsigned_abs().max(1) as f64;
        let h = i32::from_le_bytes([bytes[22], bytes[23], bytes[24], bytes[25]]).unsigned_abs().max(1) as f64;
        return Some(("image/bmp", w, h));
    }
    if bytes.len() >= 4 && bytes.starts_with(b"\xff\xd8\xff") {
        let mut i = 2usize;
        while i + 9 < bytes.len() {
            if bytes[i] != 0xFF {
                i += 1;
                continue;
            }
            let marker = bytes[i + 1];
            i += 2;
            if marker == 0xD8 || marker == 0xD9 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
                continue;
            }
            if i + 2 > bytes.len() {
                break;
            }
            let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
            if matches!(marker, 0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF)
                && i + 7 < bytes.len()
            {
                let h = u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]).max(1) as f64;
                let w = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]).max(1) as f64;
                return Some(("image/jpeg", w, h));
            }
            if seg_len < 2 {
                break;
            }
            i += seg_len;
        }
        return Some(("image/jpeg", 420.0, 280.0));
    }
    if bytes.starts_with(b"II*\0") || bytes.starts_with(b"MM\0*") {
        return Some(("image/tiff", 420.0, 280.0));
    }
    None
}

impl QuickAgentApp {
    pub(super) fn update_word(&mut self, msg: WordMessage) -> Task<Message> {
        use WordMessage::*;
        match msg {
            Enter(opt_path) => {
                self.state.active_dock = ActiveDock::Word;
                self.state.word_studio.error = None;
                self.state.word_studio.notice = None;
                let mut batch = vec![self.update(Message::Word(RefreshFiles))];
                if let Some(path) = opt_path.filter(|p| !p.trim().is_empty()) {
                    batch.push(self.update(Message::Word(OpenFile(path))));
                }
                Task::batch(batch)
            }
            RefreshFiles => {
                let ws = self.state.active_workspace();
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || scan_workspace_word_files(&ws))
                            .await
                            .unwrap_or_default()
                    },
                    |files| Message::Word(FilesLoaded(files)),
                )
            }
            FilesLoaded(files) => {
                self.state.word_studio.files = files;
                Task::none()
            }
            OpenFile(raw_path) => {
                let ws = self.state.active_workspace();
                let resolved = resolve_word_path(&ws, &raw_path);
                let display = strip_verbatim_prefix(&resolved.to_string_lossy()).replace('\\', "/");
                self.state.word_studio.loading = true;
                self.state.word_studio.error = None;
                self.state.word_studio.notice = None;
                Task::perform(
                    async move {
                        let res = tokio::task::spawn_blocking(move || {
                            let bytes = std::fs::read(&resolved)
                                .map_err(|e| format!("读取 .docx 失败：{e}"))?;
                            let mut doc = ooxml::parse(&bytes)
                                .map_err(|e| format!("解析 .docx 失败：{e}"))?;
                            if doc.title.trim().is_empty() || doc.title == "未命名文档" {
                                if let Some(stem) = resolved.file_stem().and_then(|s| s.to_str()) {
                                    doc.title = stem.to_owned();
                                }
                            }
                            Ok::<(String, Document), String>((display, doc))
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("任务异常：{e}")));
                        Message::Word(FileLoaded(res))
                    },
                    |m| m,
                )
            }
            FileLoaded(Ok((path, doc))) => {
                self.state.word_studio.load_document(Some(path), doc);
                self.state.word_studio.notice = Some("已打开 .docx".into());
                Task::none()
            }
            FileLoaded(Err(err)) => {
                self.state.word_studio.loading = false;
                self.state.word_studio.error = Some(err);
                Task::none()
            }
            ToggleSidebar => {
                self.state.word_studio.sidebar_open = !self.state.word_studio.sidebar_open;
                Task::none()
            }
            SetSidebarTab(tab) => {
                self.state.word_studio.sidebar_tab = tab;
                Task::none()
            }
            ToggleInspector => {
                self.state.word_studio.inspector_open = !self.state.word_studio.inspector_open;
                Task::none()
            }
            SearchChanged(q) => {
                self.state.word_studio.search = q;
                Task::none()
            }
            ToggleNewDoc => {
                self.state.word_studio.creating_new = !self.state.word_studio.creating_new;
                self.state.word_studio.error = None;
                if self.state.word_studio.creating_new && self.state.word_studio.new_doc_name.is_empty() {
                    self.state.word_studio.new_doc_name = "docs/新方案.docx".into();
                }
                Task::none()
            }
            NewDocNameChanged(name) => {
                self.state.word_studio.new_doc_name = name;
                Task::none()
            }
            SetNewDocTemplate(tpl) => {
                self.state.word_studio.new_doc_template = tpl;
                Task::none()
            }
            CreateNewDoc => {
                let raw = self.state.word_studio.new_doc_name.clone();
                let rel = match normalize_new_word_relpath(&raw) {
                    Ok(r) => r,
                    Err(e) => {
                        self.state.word_studio.error = Some(e);
                        return Task::none();
                    }
                };
                let ws = self.state.active_workspace();
                let target = if ws.trim().is_empty() {
                    PathBuf::from(&rel)
                } else {
                    Path::new(&ws).join(&rel)
                };
                let title = target
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("新文档")
                    .to_owned();
                let doc = template_document(self.state.word_studio.new_doc_template, &title);
                let bytes = match ooxml::export(&doc) {
                    Ok(b) => b,
                    Err(e) => {
                        self.state.word_studio.error = Some(format!("生成 .docx 失败：{e}"));
                        return Task::none();
                    }
                };
                if let Err(e) = atomic_write_bytes(&target, &bytes) {
                    self.state.word_studio.error = Some(e);
                    return Task::none();
                }
                let display = strip_verbatim_prefix(&target.to_string_lossy()).replace('\\', "/");
                self.state.word_studio.creating_new = false;
                self.state.word_studio.new_doc_name.clear();
                self.state.word_studio.load_document(Some(display), doc);
                self.state.word_studio.notice = Some(format!("已创建 {rel}"));
                self.update(Message::Word(RefreshFiles))
            }
            TitleChanged(title) => {
                self.state.word_studio.document.title = title;
                self.state.word_studio.dirty = true;
                Task::none()
            }
            SelectBlock(idx) => {
                self.state.word_studio.select_block(idx);
                Task::none()
            }
            Paper(action) => {
                let hide = !matches!(action, PaperEdit::Place(_, true) | PaperEdit::SelectWord(_));
                if hide {
                    self.state.word_studio.floating_menu = None;
                }
                self.state.word_studio.paper_action(action);
                Task::none()
            }
            ScrollPaper(dy) => iced::widget::operation::scroll_by(
                iced::widget::Id::new("word-paper-scroll"),
                iced::widget::scrollable::AbsoluteOffset { x: 0.0, y: dy },
            ),
            SelectTableCell(bidx, row, col) => {
                self.state.word_studio.select_table_cell(bidx, row, col);
                Task::none()
            }
            CellEditorAction(action) => {
                let is_edit = action.is_edit();
                self.state.word_studio.cell_editor.perform(action);
                if is_edit {
                    self.state.word_studio.push_undo();
                    let new_text = self.state.word_studio.cell_editor.text();
                    let st = &mut self.state.word_studio;
                    if mutate_selected_runs(st, |runs| update_runs_text(runs, new_text)) {
                        st.dirty = true;
                    }
                }
                Task::none()
            }
            TableAddRow => {
                let st = &mut self.state.word_studio;
                let Some(idx) = st.selected_block else { return Task::none(); };
                let col_count = match st.document.blocks.get(idx) {
                    Some(Block::Table { rows, .. }) => rows.first().map(|r| r.cells.len()).unwrap_or(3).max(1),
                    _ => return Task::none(),
                };
                st.push_undo();
                let new_row_id = st.next_id("tr");
                let mut cells = Vec::with_capacity(col_count);
                for _ in 0..col_count {
                    cells.push(Cell {
                        id: st.next_id("tc"),
                        blocks: vec![Block::Paragraph {
                            id: st.next_id("tp"),
                            align: Align::Left,
                            runs: vec![make_run("")],
                        }],
                        shading: None,
                        col_span: None,
                        valign: Default::default(),
                    });
                }
                if let Some(Block::Table { rows, .. }) = st.document.blocks.get_mut(idx) {
                    let insert_at = st.selected_cell.map(|(r, _)| r + 1).unwrap_or(rows.len()).min(rows.len());
                    rows.insert(insert_at, Row { id: new_row_id, cells });
                    st.dirty = true;
                    st.select_table_cell(idx, insert_at, 0);
                }
                Task::none()
            }
            TableRemoveRow => {
                let st = &mut self.state.word_studio;
                let Some(idx) = st.selected_block else { return Task::none(); };
                let Some((r, c)) = st.selected_cell else { return Task::none(); };
                let can_remove = matches!(
                    st.document.blocks.get(idx),
                    Some(Block::Table { rows, .. }) if rows.len() > 1 && r < rows.len()
                );
                if !can_remove {
                    st.notice = Some("表格至少保留 1 行".into());
                    return Task::none();
                }
                st.push_undo();
                if let Some(Block::Table { rows, .. }) = st.document.blocks.get_mut(idx) {
                    rows.remove(r);
                    let nr = r.min(rows.len().saturating_sub(1));
                    let nc = c.min(rows[nr].cells.len().saturating_sub(1));
                    st.dirty = true;
                    st.select_table_cell(idx, nr, nc);
                }
                Task::none()
            }
            TableAddCol => {
                let st = &mut self.state.word_studio;
                let Some(idx) = st.selected_block else { return Task::none(); };
                let row_count = match st.document.blocks.get(idx) {
                    Some(Block::Table { rows, .. }) => rows.len(),
                    _ => return Task::none(),
                };
                st.push_undo();
                let mut new_cells = Vec::with_capacity(row_count);
                for ri in 0..row_count {
                    new_cells.push(Cell {
                        id: st.next_id("tc"),
                        blocks: vec![Block::Paragraph {
                            id: st.next_id("tp"),
                            align: Align::Left,
                            runs: vec![Run {
                                text: if ri == 0 { "新列".into() } else { String::new() },
                                bold: if ri == 0 { Some(true) } else { None },
                                ..Run::default()
                            }],
                        }],
                        shading: if ri == 0 { Some("#F1F5F9".into()) } else { None },
                        col_span: None,
                        valign: Default::default(),
                    });
                }
                if let Some(Block::Table { rows, .. }) = st.document.blocks.get_mut(idx) {
                    let insert_c = st.selected_cell.map(|(_, c)| c + 1).unwrap_or_else(|| {
                        rows.first().map(|r| r.cells.len()).unwrap_or(0)
                    });
                    for (row, cell) in rows.iter_mut().zip(new_cells.into_iter()) {
                        let pos = insert_c.min(row.cells.len());
                        row.cells.insert(pos, cell);
                    }
                    st.dirty = true;
                    let r = st.selected_cell.map(|(r, _)| r).unwrap_or(0);
                    st.select_table_cell(idx, r, insert_c);
                }
                Task::none()
            }
            TableRemoveCol => {
                let st = &mut self.state.word_studio;
                let Some(idx) = st.selected_block else { return Task::none(); };
                let Some((r, c)) = st.selected_cell else { return Task::none(); };
                let can_remove = matches!(
                    st.document.blocks.get(idx),
                    Some(Block::Table { rows, .. }) if rows.first().is_some_and(|row| row.cells.len() > 1 && c < row.cells.len())
                );
                if !can_remove {
                    st.notice = Some("表格至少保留 1 列".into());
                    return Task::none();
                }
                st.push_undo();
                if let Some(Block::Table { rows, .. }) = st.document.blocks.get_mut(idx) {
                    for row in rows.iter_mut() {
                        if c < row.cells.len() {
                            row.cells.remove(c);
                        }
                    }
                    let nc = c.min(rows[r].cells.len().saturating_sub(1));
                    st.dirty = true;
                    st.select_table_cell(idx, r, nc);
                }
                Task::none()
            }
            ConvertBlock(kind) => {
                let st = &mut self.state.word_studio;
                let Some(idx) = st.selected_block else { return Task::none(); };
                let Some(existing) = st.document.blocks.get(idx).cloned() else { return Task::none(); };
                let Some(runs) = existing.runs().map(|r| r.to_vec()) else {
                    return Task::none();
                };
                let id = existing.id().to_owned();
                let align = match &existing {
                    Block::Heading { align, .. } | Block::Paragraph { align, .. } => *align,
                    _ => Align::Left,
                };
                let converted = match kind {
                    WordBlockKind::Paragraph | WordBlockKind::Quote | WordBlockKind::Divider => {
                        Block::Paragraph { id: id.clone(), align, runs }
                    }
                    WordBlockKind::Heading1 => Block::Heading { id: id.clone(), level: 1, align, runs },
                    WordBlockKind::Heading2 => Block::Heading { id: id.clone(), level: 2, align, runs },
                    WordBlockKind::Heading3 => Block::Heading { id: id.clone(), level: 3, align, runs },
                    WordBlockKind::Heading4 => Block::Heading { id: id.clone(), level: 4, align, runs },
                    WordBlockKind::BulletList => Block::ListItem { id: id.clone(), ordered: false, level: 0, runs },
                    WordBlockKind::OrderedList => Block::ListItem { id: id.clone(), ordered: true, level: 0, runs },
                    WordBlockKind::Table | WordBlockKind::PageBreak => return Task::none(),
                };
                st.push_undo();
                st.document.blocks[idx] = converted;
                if matches!(kind, WordBlockKind::Quote) {
                    let entry = st.document.block_styles.entry(id).or_default();
                    entry.border_left = Some("#3B82F6".into());
                    entry.shading = Some("#F8FAFC".into());
                } else if matches!(kind, WordBlockKind::Divider) {
                    let entry = st.document.block_styles.entry(id).or_default();
                    entry.divider = true;
                } else if matches!(kind, WordBlockKind::Paragraph) {
                    if let Some(entry) = st.document.block_styles.get_mut(&id) {
                        entry.border_left = None;
                        entry.divider = false;
                    }
                }
                if st
                    .floating_menu
                    .is_some_and(|m| m.kind == WordFloatingKind::ContextMenu)
                {
                    st.floating_menu = None;
                }
                st.dirty = true;
                st.rebuild_derived();
                Task::none()
            }
            InsertBlock(kind) => {
                let st = &mut self.state.word_studio;
                st.push_undo();
                let mut quote_id: Option<String> = None;
                let mut divider_id: Option<String> = None;
                let block = match kind {
                    WordBlockKind::Paragraph => Block::Paragraph {
                        id: st.next_id("p"),
                        align: Align::Left,
                        runs: vec![make_run("")],
                    },
                    WordBlockKind::Quote => {
                        let bid = st.next_id("q");
                        quote_id = Some(bid.clone());
                        Block::Paragraph {
                            id: bid,
                            align: Align::Left,
                            runs: vec![make_run("重点引用内容…")],
                        }
                    }
                    WordBlockKind::Divider => {
                        let bid = st.next_id("hr");
                        divider_id = Some(bid.clone());
                        Block::Paragraph {
                            id: bid,
                            align: Align::Left,
                            runs: vec![make_run(" ")],
                        }
                    }
                    WordBlockKind::Heading1 => Block::Heading {
                        id: st.next_id("h"),
                        level: 1,
                        align: Align::Left,
                        runs: vec![make_run("新一级标题")],
                    },
                    WordBlockKind::Heading2 => Block::Heading {
                        id: st.next_id("h"),
                        level: 2,
                        align: Align::Left,
                        runs: vec![make_run("新二级标题")],
                    },
                    WordBlockKind::Heading3 => Block::Heading {
                        id: st.next_id("h"),
                        level: 3,
                        align: Align::Left,
                        runs: vec![make_run("新三级标题")],
                    },
                    WordBlockKind::Heading4 => Block::Heading {
                        id: st.next_id("h"),
                        level: 4,
                        align: Align::Left,
                        runs: vec![make_run("新四级标题")],
                    },
                    WordBlockKind::BulletList => Block::ListItem {
                        id: st.next_id("li"),
                        ordered: false,
                        level: 0,
                        runs: vec![make_run("列表要点")],
                    },
                    WordBlockKind::OrderedList => Block::ListItem {
                        id: st.next_id("li"),
                        ordered: true,
                        level: 0,
                        runs: vec![make_run("编号条目")],
                    },
                    WordBlockKind::Table => {
                        let mut nid = |prefix: &str| st.next_id(prefix);
                        make_table_block(
                            &mut nid,
                            &[
                                &["列标题 1", "列标题 2", "列标题 3"],
                                &["内容", "内容", "内容"],
                            ],
                        )
                    }
                    WordBlockKind::PageBreak => Block::PageBreak {
                        id: st.next_id("pb"),
                    },
                };
                if let Some(qid) = quote_id {
                    let entry = st.document.block_styles.entry(qid).or_default();
                    entry.border_left = Some("#3B82F6".into());
                    entry.shading = Some("#F8FAFC".into());
                }
                if let Some(did) = divider_id {
                    let entry = st.document.block_styles.entry(did).or_default();
                    entry.divider = true;
                }
                let insert_at = st
                    .selected_block
                    .map(|i| i + 1)
                    .unwrap_or(st.document.blocks.len())
                    .min(st.document.blocks.len());
                st.document.blocks.insert(insert_at, block);
                st.dirty = true;
                st.rebuild_derived();
                st.select_block(insert_at);
                Task::none()
            }
            DeleteTable => {
                let st = &mut self.state.word_studio;
                let Some(idx) = st.selected_block else { return Task::none(); };
                if !matches!(st.document.blocks.get(idx), Some(Block::Table { .. })) {
                    return Task::none();
                }
                st.push_undo();
                st.document.blocks.remove(idx);
                if st.document.blocks.is_empty() {
                    let id = st.next_id("p");
                    st.document.blocks.push(Block::Paragraph {
                        id,
                        align: Align::Left,
                        runs: vec![make_run("")],
                    });
                }
                st.dirty = true;
                st.rebuild_derived();
                st.resync_selection();
                Task::none()
            }
            SetAlign(new_align) => {
                let st = &mut self.state.word_studio;
                let Some(idx) = st.selected_block else { return Task::none(); };
                st.push_undo();
                if let Some(block) = st.document.blocks.get_mut(idx) {
                    match block {
                        Block::Heading { align, .. } | Block::Paragraph { align, .. } => {
                            *align = new_align;
                            st.dirty = true;
                        }
                        Block::Table { rows, .. } => {
                            if let Some((r, c)) = st.selected_cell
                                && let Some(cell) = rows.get_mut(r).and_then(|row| row.cells.get_mut(c))
                                && let Some(Block::Paragraph { align, .. }) = cell.blocks.first_mut()
                            {
                                *align = new_align;
                                st.dirty = true;
                            }
                        }
                        _ => {}
                    }
                }
                Task::none()
            }
            ToggleBold
            | ToggleItalic
            | ToggleUnderline
            | ToggleStrike
            | ToggleSuperscript
            | ToggleSubscript
            | SetFontFamily(_)
            | SetFontSize(_)
            | StepFontSize(_)
            | SetTextColor(_)
            | SetHighlight(_) => {
                let st = &mut self.state.word_studio;
                let run = st.selected_primary_run();
                let bold = !run.and_then(|r| r.bold).unwrap_or(false);
                let italic = !run.and_then(|r| r.italic).unwrap_or(false);
                let underline = !run.and_then(|r| r.underline).unwrap_or(false);
                let strike = !run.and_then(|r| r.strike).unwrap_or(false);
                let cur_va = run.and_then(|r| r.vert_align.as_deref()).map(str::to_owned);
                let cur_pt = run.and_then(|r| r.font_size_pt).unwrap_or(11.0);
                let stepped_pt = WordFontSizeOption::nearest(cur_pt)
                    .step(if let StepFontSize(d) = msg { d } else { 0 })
                    .pt();
                let apply = |r: &mut Run| match &msg {
                    ToggleBold => r.bold = Some(bold),
                    ToggleItalic => r.italic = Some(italic),
                    ToggleUnderline => r.underline = Some(underline),
                    ToggleStrike => r.strike = Some(strike),
                    ToggleSuperscript => {
                        r.vert_align = if cur_va.as_deref() == Some("superscript") {
                            None
                        } else {
                            Some("superscript".into())
                        };
                    }
                    ToggleSubscript => {
                        r.vert_align = if cur_va.as_deref() == Some("subscript") {
                            None
                        } else {
                            Some("subscript".into())
                        };
                    }
                    SetFontFamily(opt) => r.font_family = opt.ooxml_name().map(str::to_owned),
                    SetFontSize(opt) => r.font_size_pt = Some(opt.pt()),
                    StepFontSize(_) => r.font_size_pt = Some(stepped_pt),
                    SetTextColor(color) => r.color = color.clone(),
                    SetHighlight(hl) => r.highlight = hl.clone(),
                    _ => unreachable!(),
                };
                if st.selected_cell.is_some() {
                    st.push_undo();
                    if mutate_selected_runs(st, |runs| runs.iter_mut().for_each(apply)) {
                        st.dirty = true;
                    }
                } else {
                    st.format_paper(apply);
                    return iced::widget::operation::focus(iced::widget::Id::new("word-paper-editor"));
                }
                Task::none()
            }
            SetSpaceBeforeAfter(before, after) => {
                self.state.word_studio.mutate_selected_block_styles(|s| {
                    s.space_before_pt = before;
                    s.space_after_pt = after;
                });
                Task::none()
            }
            SetParagraphShading(hex) => {
                self.state.word_studio.mutate_selected_block_styles(|s| {
                    s.shading = hex.clone();
                });
                Task::none()
            }
            ToggleBoxBorder => {
                let enable = self.state.word_studio.selected_block_style().border_box.is_none();
                self.state.word_studio.mutate_selected_block_styles(|s| {
                    s.border_box = enable.then(|| "#CBD5E1".into());
                });
                Task::none()
            }
            SetRibbonTab(tab) => {
                self.state.word_studio.ribbon_tab = tab;
                self.state.word_studio.floating_menu = None;
                Task::none()
            }
            SwitchDocTab(idx) => {
                self.state.word_studio.switch_doc_tab(idx);
                Task::none()
            }
            CloseDocTab(idx) => {
                self.state.word_studio.close_doc_tab(idx);
                Task::none()
            }
            ToggleRuler => {
                self.state.word_studio.show_ruler = !self.state.word_studio.show_ruler;
                Task::none()
            }
            TogglePilcrow => {
                self.state.word_studio.show_pilcrow = !self.state.word_studio.show_pilcrow;
                Task::none()
            }
            LinkUrlDraftChanged(s) => {
                self.state.word_studio.link_url_draft = s;
                Task::none()
            }
            ApplyHyperlink => {
                let url = self.state.word_studio.link_url_draft.trim().to_owned();
                if url.is_empty() {
                    self.state.word_studio.notice = Some("请先输入超链接地址（例如 https://...）".into());
                    return Task::none();
                }
                let st = &mut self.state.word_studio;
                if st.selected_cell.is_some() {
                    st.push_undo();
                    if mutate_selected_runs(st, |runs| {
                        for r in runs.iter_mut() {
                            r.link = Some(url.clone());
                            r.underline = Some(true);
                        }
                    }) {
                        st.dirty = true;
                    }
                } else {
                    let u = url.clone();
                    st.format_paper(move |r| {
                        r.link = Some(u.clone());
                        r.underline = Some(true);
                    });
                }
                st.notice = Some(format!("已设置超链接：{url}"));
                Task::none()
            }
            ClearHyperlink => {
                let st = &mut self.state.word_studio;
                if st.selected_cell.is_some() {
                    st.push_undo();
                    if mutate_selected_runs(st, |runs| {
                        for r in runs.iter_mut() {
                            r.link = None;
                        }
                    }) {
                        st.dirty = true;
                    }
                } else {
                    st.format_paper(|r| {
                        r.link = None;
                    });
                }
                st.notice = Some("已清除超链接".into());
                Task::none()
            }
            InsertToc => {
                let st = &mut self.state.word_studio;
                st.push_undo();
                let count = ops::insert_or_update_toc(&mut st.document);
                st.dirty = true;
                st.rebuild_derived();
                st.resync_selection();
                st.notice = Some(if count == 0 {
                    "文档暂无标题，已插入空目录占位".into()
                } else {
                    format!("已自动生成/更新目录（共 {count} 条标题）")
                });
                Task::none()
            }
            InsertQuoteBlock => self.update(Message::Word(InsertBlock(WordBlockKind::Quote))),
            InsertDivider => self.update(Message::Word(InsertBlock(WordBlockKind::Divider))),
            TableSetCellShading(hex) => {
                let st = &mut self.state.word_studio;
                if let Some(idx) = st.selected_block
                    && let Some((r, c)) = st.selected_cell
                {
                    st.push_undo();
                    if let Some(Block::Table { rows, .. }) = st.document.blocks.get_mut(idx)
                        && let Some(cell) = rows.get_mut(r).and_then(|row| row.cells.get_mut(c))
                    {
                        cell.shading = hex;
                        st.dirty = true;
                    }
                } else {
                    st.notice = Some("请先点击选中表格中的单元格".into());
                }
                Task::none()
            }
            TableToggleMergeRight => {
                let st = &mut self.state.word_studio;
                st.floating_menu = None;
                if let Some(idx) = st.selected_block
                    && let Some((r, c)) = st.selected_cell
                {
                    st.push_undo();
                    if let Some(Block::Table { rows, .. }) = st.document.blocks.get_mut(idx)
                        && let Some(row) = rows.get_mut(r)
                        && c + 1 < row.cells.len()
                    {
                        let right = row.cells.remove(c + 1);
                        let right_text = right
                            .blocks
                            .iter()
                            .filter_map(|b| b.runs().map(ops::text))
                            .collect::<Vec<_>>()
                            .join(" ");
                        let right_span = right.col_span.unwrap_or(1);
                        if let Some(cell) = row.cells.get_mut(c) {
                            cell.col_span = Some(cell.col_span.unwrap_or(1).saturating_add(right_span));
                            if !right_text.trim().is_empty()
                                && let Some(Block::Paragraph { runs, .. }) = cell.blocks.first_mut()
                            {
                                runs.push(make_run(format!(" {right_text}")));
                            }
                        }
                        st.dirty = true;
                        st.select_table_cell(idx, r, c);
                        st.notice = Some("已向右合并单元格".into());
                    } else {
                        st.undo_stack.pop();
                        st.notice = Some("当前单元格右侧无可合并列".into());
                    }
                } else {
                    st.notice = Some("请先选中表格单元格".into());
                }
                Task::none()
            }
            TableSplitCell => {
                let st = &mut self.state.word_studio;
                st.floating_menu = None;
                if let Some(idx) = st.selected_block
                    && let Some((r, c)) = st.selected_cell
                {
                    let cur_span = match st.document.blocks.get(idx) {
                        Some(Block::Table { rows, .. }) => rows
                            .get(r)
                            .and_then(|row| row.cells.get(c))
                            .and_then(|cell| cell.col_span)
                            .unwrap_or(1),
                        _ => 1,
                    };
                    if cur_span > 1 {
                        st.push_undo();
                        let new_cell = Cell {
                            id: st.next_id("tc"),
                            blocks: vec![Block::Paragraph {
                                id: st.next_id("tp"),
                                align: Align::Left,
                                runs: vec![make_run("")],
                            }],
                            shading: None,
                            col_span: None,
                            valign: Default::default(),
                        };
                        if let Some(Block::Table { rows, .. }) = st.document.blocks.get_mut(idx)
                            && let Some(row) = rows.get_mut(r)
                            && let Some(cell) = row.cells.get_mut(c)
                        {
                            cell.col_span = (cur_span - 1 > 1).then_some(cur_span - 1);
                            row.cells.insert(c + 1, new_cell);
                            st.dirty = true;
                            st.select_table_cell(idx, r, c);
                            st.notice = Some("已拆分合并单元格".into());
                        }
                    } else {
                        st.notice = Some("当前单元格未合并，无需拆分".into());
                    }
                }
                Task::none()
            }
            TableInsertRowRelative(below) => {
                let st = &mut self.state.word_studio;
                st.floating_menu = None;
                let Some(idx) = st.selected_block else { return Task::none(); };
                let col_count = match st.document.blocks.get(idx) {
                    Some(Block::Table { rows, .. }) => rows.first().map(|r| r.cells.len()).unwrap_or(3).max(1),
                    _ => return Task::none(),
                };
                st.push_undo();
                let new_row_id = st.next_id("tr");
                let mut cells = Vec::with_capacity(col_count);
                for _ in 0..col_count {
                    cells.push(Cell {
                        id: st.next_id("tc"),
                        blocks: vec![Block::Paragraph {
                            id: st.next_id("tp"),
                            align: Align::Left,
                            runs: vec![make_run("")],
                        }],
                        shading: None,
                        col_span: None,
                        valign: Default::default(),
                    });
                }
                if let Some(Block::Table { rows, .. }) = st.document.blocks.get_mut(idx) {
                    let base_r = st.selected_cell.map(|(r, _)| r).unwrap_or(rows.len().saturating_sub(1));
                    let insert_at = if below { (base_r + 1).min(rows.len()) } else { base_r.min(rows.len()) };
                    rows.insert(insert_at, Row { id: new_row_id, cells });
                    st.dirty = true;
                    st.select_table_cell(idx, insert_at, 0);
                }
                Task::none()
            }
            TableInsertColRelative(right) => {
                let st = &mut self.state.word_studio;
                st.floating_menu = None;
                let Some(idx) = st.selected_block else { return Task::none(); };
                let row_count = match st.document.blocks.get(idx) {
                    Some(Block::Table { rows, .. }) => rows.len(),
                    _ => return Task::none(),
                };
                st.push_undo();
                let mut new_cells = Vec::with_capacity(row_count);
                for ri in 0..row_count {
                    new_cells.push(Cell {
                        id: st.next_id("tc"),
                        blocks: vec![Block::Paragraph {
                            id: st.next_id("tp"),
                            align: Align::Left,
                            runs: vec![Run {
                                text: if ri == 0 { "新列".into() } else { String::new() },
                                bold: if ri == 0 { Some(true) } else { None },
                                ..Run::default()
                            }],
                        }],
                        shading: if ri == 0 { Some("#F1F5F9".into()) } else { None },
                        col_span: None,
                        valign: Default::default(),
                    });
                }
                if let Some(Block::Table { rows, .. }) = st.document.blocks.get_mut(idx) {
                    let base_c = st.selected_cell.map(|(_, c)| c).unwrap_or(0);
                    let insert_c = if right { base_c + 1 } else { base_c };
                    for (row, cell) in rows.iter_mut().zip(new_cells.into_iter()) {
                        let pos = insert_c.min(row.cells.len());
                        row.cells.insert(pos, cell);
                    }
                    st.dirty = true;
                    let r = st.selected_cell.map(|(r, _)| r).unwrap_or(0);
                    st.select_table_cell(idx, r, insert_c);
                }
                Task::none()
            }
            SetTableBorderStyle(style) => {
                let st = &mut self.state.word_studio;
                st.floating_menu = None;
                if let Some(idx) = st.selected_block
                    && let Some(Block::Table { id, .. }) = st.document.blocks.get(idx)
                {
                    let tid = id.clone();
                    st.push_undo();
                    let entry = st.document.block_styles.entry(tid).or_default();
                    entry.border_box = style.as_tag().map(str::to_owned);
                    st.dirty = true;
                    st.notice = Some(match style {
                        WordTableBorderStyle::FullGrid => "已切换为全边框表格".into(),
                        WordTableBorderStyle::ThreeLine => "已切换为学术三线表".into(),
                        WordTableBorderStyle::Borderless => "已切换为无边框表格".into(),
                    });
                }
                Task::none()
            }
            InsertCodeBlock => {
                let st = &mut self.state.word_studio;
                st.floating_menu = None;
                st.push_undo();
                let bid = st.next_id("code");
                let insert_at = st
                    .selected_block
                    .map(|i| i + 1)
                    .unwrap_or(st.document.blocks.len())
                    .min(st.document.blocks.len());
                st.document.blocks.insert(
                    insert_at,
                    Block::Paragraph {
                        id: bid.clone(),
                        align: Align::Left,
                        runs: vec![Run {
                            text: "// 在此输入代码片段…".into(),
                            font_family: Some("Consolas".into()),
                            font_size_pt: Some(10.0),
                            color: Some("#0F172A".into()),
                            ..Run::default()
                        }],
                    },
                );
                let entry = st.document.block_styles.entry(bid).or_default();
                entry.shading = Some("#F1F5F9".into());
                entry.border_box = Some("#CBD5E1".into());
                entry.line_spacing = Some(1.3);
                st.dirty = true;
                st.rebuild_derived();
                st.select_block(insert_at);
                Task::none()
            }
            InsertCurrentDate => {
                let secs = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs() as i64 + 8 * 3600)
                    .unwrap_or(0);
                let z = secs.div_euclid(86_400) + 719_468;
                let era = z.div_euclid(146_097);
                let doe = z - era * 146_097;
                let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
                let y = yoe + era * 400;
                let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
                let mp = (5 * doy + 2) / 153;
                let d = doy - (153 * mp + 2) / 5 + 1;
                let m = if mp < 10 { mp + 3 } else { mp - 9 };
                let y = if m <= 2 { y + 1 } else { y };
                let today = format!("{y:04}-{m:02}-{d:02}");
                self.state.word_studio.floating_menu = None;
                self.state.word_studio.paper_action(PaperEdit::Insert(today));
                Task::none()
            }
            SetViewMode(mode) => {
                self.state.word_studio.view_mode = mode;
                self.state.word_studio.floating_menu = None;
                Task::none()
            }
            DragMarginMm { is_left, mm } => {
                let m = (mm * 10.0).round() / 10.0;
                if is_left {
                    self.state.word_studio.document.page.margins_mm.left = m;
                } else {
                    self.state.word_studio.document.page.margins_mm.right = m;
                }
                self.state.word_studio.dirty = true;
                Task::none()
            }
            AdjustZoomDelta(delta) => {
                let cur = self.state.word_studio.zoom_pct as i16;
                self.state.word_studio.zoom_pct = (cur + delta).clamp(75, 135) as u16;
                Task::none()
            }
            OpenActiveLink => {
                self.state.word_studio.floating_menu = None;
                if let Some(url) = self
                    .state
                    .word_studio
                    .selected_primary_run()
                    .and_then(|r| r.link.as_deref())
                    .map(str::trim)
                    .filter(|u| !u.is_empty())
                {
                    let _ = open_path_in_os(Path::new(url));
                    self.state.word_studio.notice = Some(format!("已打开链接：{url}"));
                }
                Task::none()
            }
            PastePlainText => {
                self.state.word_studio.floating_menu = None;
                iced::clipboard::read().map(|txt| {
                    let plain = txt.map(|s| s.replace('\r', ""));
                    Message::Word(PasteClipboard(plain))
                })
            }
            ToggleOrientation => {
                let st = &mut self.state.word_studio;
                st.push_undo();
                std::mem::swap(&mut st.document.page.width_mm, &mut st.document.page.height_mm);
                st.dirty = true;
                st.notice = Some(if st.document.page.width_mm > st.document.page.height_mm {
                    "已切换为横向纸张".into()
                } else {
                    "已切换为纵向纸张".into()
                });
                Task::none()
            }
            WatermarkDraftChanged(s) => {
                self.state.word_studio.watermark_draft = s;
                Task::none()
            }
            ApplyWatermark(wm) => {
                let st = &mut self.state.word_studio;
                st.push_undo();
                let clean = wm.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
                st.watermark_draft = clean.clone().unwrap_or_default();
                st.document.page.watermark_text = clean.clone();
                st.dirty = true;
                st.notice = Some(match clean {
                    Some(w) => format!("已设置水印：{w}"),
                    None => "已清除页面水印".into(),
                });
                Task::none()
            }
            SetPageBackground(bg) => {
                let st = &mut self.state.word_studio;
                st.push_undo();
                st.document.page.background_color = bg;
                st.dirty = true;
                Task::none()
            }
            ApplyPresetStyle(preset) => {
                let st = &mut self.state.word_studio;
                st.push_undo();
                let n = ops::apply_preset_style(&mut st.document, preset);
                st.dirty = true;
                st.rebuild_derived();
                st.notice = Some(format!(
                    "已应用「{}」（重排 {n} 个内容块，可 Ctrl+Z 撤销）",
                    preset.label()
                ));
                Task::none()
            }
            ToggleReviewPanel => {
                self.state.word_studio.review_panel_open = !self.state.word_studio.review_panel_open;
                self.state.word_studio.floating_menu = None;
                Task::none()
            }
            CommentDraftChanged(s) => {
                self.state.word_studio.comment_draft = s;
                Task::none()
            }
            AddComment => {
                let draft = self.state.word_studio.comment_draft.clone();
                if self.state.word_studio.add_comment_to_selected(draft) {
                    self.state.word_studio.comment_draft.clear();
                    self.state.word_studio.review_panel_open = true;
                    self.state.word_studio.notice = Some("已添加批注（将随 word/comments.xml 原生保存）".into());
                } else {
                    self.state.word_studio.notice = Some("请先选中一个段落并输入批注内容".into());
                }
                Task::none()
            }
            ToggleCommentResolved(id) => {
                let st = &mut self.state.word_studio;
                st.push_undo();
                if let Some(c) = st.document.comments.iter_mut().find(|c| c.id == id) {
                    c.resolved = !c.resolved;
                    st.dirty = true;
                }
                Task::none()
            }
            DeleteComment(id) => {
                let st = &mut self.state.word_studio;
                st.push_undo();
                let before = st.document.comments.len();
                st.document.comments.retain(|c| c.id != id);
                if st.document.comments.len() != before {
                    st.dirty = true;
                }
                Task::none()
            }
            JumpToBlockId(bid) => {
                self.state.word_studio.select_block_by_id(&bid);
                Task::none()
            }
            AcceptAiRevision(id) => {
                self.state.word_studio.accept_ai_revision(id);
                Task::none()
            }
            RejectAiRevision(id) => {
                if self.state.word_studio.reject_ai_revision(id) {
                    self.state.word_studio.notice = Some("已拒绝该条 AI 修订并恢复原文".into());
                }
                Task::none()
            }
            AcceptAllAiRevisions => {
                self.state.word_studio.accept_all_ai_revisions();
                self.state.word_studio.notice = Some("已接受全部 AI 修订".into());
                Task::none()
            }
            RejectAllAiRevisions => {
                if self.state.word_studio.reject_all_ai_revisions() {
                    self.state.word_studio.notice = Some("已拒绝全部 AI 修订并还原原文".into());
                }
                Task::none()
            }
            TriggerAiProofread => {
                let target = self
                    .state
                    .word_studio
                    .file_path
                    .clone()
                    .unwrap_or_else(|| self.state.word_studio.document.title.clone());
                let prompt = format!(
                    "请使用 word 工具全面校对当前文档（{target}）：检查错别字、语法不通顺、中英文标点混用与术语不一致问题；对明确错误直接修改对应段落（系统会在右侧审阅面板展示逐段差异供我接受或拒绝），对需要我决策的建议请通过 word__manage_comments 添加批注。"
                );
                self.state.code_chat.open = true;
                self.state.code_chat.draft = prompt.clone();
                self.state.code_chat.draft_editor = iced::widget::text_editor::Content::with_text(&prompt);
                self.state.word_studio.review_panel_open = true;
                self.state.word_studio.floating_menu = None;
                self.state.word_studio.notice = Some("已在右侧 AI 助手填入校对指令，按发送即可开始智能校对".into());
                Task::none()
            }
            TriggerAiSelectionAction(action_name) => {
                let target = self
                    .state
                    .word_studio
                    .file_path
                    .clone()
                    .unwrap_or_else(|| self.state.word_studio.document.title.clone());
                let sel = self.state.word_studio.paper_selected_text();
                let snippet = if sel.trim().is_empty() {
                    self.state
                        .word_studio
                        .selected_block
                        .and_then(|i| self.state.word_studio.document.blocks.get(i))
                        .and_then(|b| b.runs())
                        .map(ops::text)
                        .unwrap_or_default()
                } else {
                    sel
                };
                let prompt = format!(
                    "请使用 word 工具对文档（{target}）中的以下内容进行「{action_name}」处理，直接写回对应段落以便我在审阅面板逐段确认：\n\n「{snippet}」"
                );
                self.state.code_chat.open = true;
                self.state.code_chat.draft = prompt.clone();
                self.state.code_chat.draft_editor = iced::widget::text_editor::Content::with_text(&prompt);
                self.state.word_studio.review_panel_open = true;
                self.state.word_studio.floating_menu = None;
                self.state.word_studio.notice = Some(format!("已在右侧 AI 助手填入「{action_name}」指令"));
                Task::none()
            }
            ShowFloatingMenu(menu) => {
                self.state.word_studio.floating_menu = Some(menu);
                Task::none()
            }
            HideFloatingMenu => {
                self.state.word_studio.floating_menu = None;
                Task::none()
            }
            ContextRightClick { caret, menu } => {
                if let Some(c) = caret {
                    self.state.word_studio.paper_action(PaperEdit::Place(c, false));
                }
                match menu.target {
                    WordContextTarget::Table(bidx) => {
                        if self.state.word_studio.selected_block != Some(bidx) {
                            self.state.word_studio.select_block(bidx);
                        }
                    }
                    WordContextTarget::Image(bidx) => {
                        self.state.word_studio.select_block(bidx);
                    }
                    WordContextTarget::Text => {}
                }
                self.state.word_studio.floating_menu = Some(menu);
                Task::none()
            }
            CopySelection => {
                let text = self.state.word_studio.paper_selected_text();
                self.state.word_studio.floating_menu = None;
                if text.is_empty() {
                    return Task::none();
                }
                self.state.word_studio.notice = Some("已复制选中内容".into());
                iced::clipboard::write(text)
            }
            CutSelection => {
                let text = self.state.word_studio.paper_selected_text();
                self.state.word_studio.floating_menu = None;
                if text.is_empty() {
                    return Task::none();
                }
                self.state.word_studio.paper_action(PaperEdit::Erase {
                    forward: true,
                    word: false,
                });
                self.state.word_studio.notice = Some("已剪切选中内容".into());
                iced::clipboard::write(text)
            }
            RequestPaste => {
                self.state.word_studio.floating_menu = None;
                iced::clipboard::read().map(|txt| Message::Word(PasteClipboard(txt)))
            }
            PasteClipboard(Some(txt)) => {
                if !txt.is_empty() {
                    self.state.word_studio.paper_action(PaperEdit::Insert(txt));
                }
                Task::none()
            }
            PasteClipboard(None) => Task::none(),
            DismissNotice => {
                self.state.word_studio.notice = None;
                self.state.word_studio.error = None;
                Task::none()
            }
            SetLineSpacing(opt) => {
                let val = opt.value();
                self.state.word_studio.mutate_selected_block_styles(|s| {
                    s.line_spacing = if (val - 1.15).abs() < 0.01 { None } else { Some(val) };
                });
                Task::none()
            }
            ToggleFirstLineIndent => {
                let enable = self.state.word_studio.selected_block_style().first_line_indent_chars.unwrap_or(0.0) <= 0.0;
                self.state.word_studio.mutate_selected_block_styles(|s| {
                    s.first_line_indent_chars = enable.then_some(2.0);
                });
                Task::none()
            }
            AdjustIndent(delta) => {
                let st = &mut self.state.word_studio;
                if let Some(idx) = st.selected_block
                    && let Some(Block::ListItem { level, .. }) = st.document.blocks.get(idx)
                {
                    let next = ((*level as i16) + delta as i16).clamp(0, 8) as u8;
                    if next != *level {
                        st.push_undo();
                        if let Some(Block::ListItem { level, .. }) = st.document.blocks.get_mut(idx) {
                            *level = next;
                            st.dirty = true;
                        }
                    }
                    return Task::none();
                }
                st.mutate_selected_block_styles(|s| {
                    let cur = s.indent_level.unwrap_or(0) as i16;
                    let next = (cur + delta as i16).clamp(0, 6) as u8;
                    s.indent_level = (next > 0).then_some(next);
                });
                Task::none()
            }
            ToggleFormatPainter => {
                let st = &mut self.state.word_studio;
                st.floating_menu = None;
                if st.format_painter.is_some() {
                    st.format_painter = None;
                    st.notice = Some("已退出格式刷".into());
                } else {
                    let mut tpl = st.selected_primary_run().cloned().unwrap_or_default();
                    tpl.text.clear();
                    st.format_painter = Some(tpl);
                    st.notice = Some("格式刷已启用：拖选或点击目标文字即可应用格式".into());
                }
                Task::none()
            }
            ApplyFormatPainter => {
                if self.state.word_studio.apply_format_painter() {
                    self.state.word_studio.notice = Some("已应用格式刷".into());
                }
                Task::none()
            }
            ClearFormatting => {
                let st = &mut self.state.word_studio;
                st.floating_menu = None;
                if st.selected_cell.is_some() {
                    st.push_undo();
                    if mutate_selected_runs(st, |runs| {
                        for r in runs.iter_mut() {
                            r.bold = None;
                            r.italic = None;
                            r.underline = None;
                            r.strike = None;
                            r.color = None;
                            r.highlight = None;
                            r.font_size_pt = None;
                            r.font_family = None;
                        }
                    }) {
                        st.dirty = true;
                    }
                } else {
                    st.clear_paper_formatting();
                }
                st.notice = Some("已清除格式".into());
                Task::none()
            }
            SetHeaderText(val) => {
                let st = &mut self.state.word_studio;
                let trimmed = val.trim().to_owned();
                st.document.page.header_text = (!trimmed.is_empty()).then_some(val);
                st.dirty = true;
                Task::none()
            }
            SetFooterText(val) => {
                let st = &mut self.state.word_studio;
                let trimmed = val.trim().to_owned();
                st.document.page.footer_text = (!trimmed.is_empty()).then_some(val);
                st.dirty = true;
                Task::none()
            }
            TogglePageNumbers => {
                let st = &mut self.state.word_studio;
                st.push_undo();
                st.document.page.show_page_numbers = !st.document.page.show_page_numbers;
                st.dirty = true;
                Task::none()
            }
            SetPagePreset(preset) => {
                let (w, h) = preset.dimensions_mm();
                let st = &mut self.state.word_studio;
                st.push_undo();
                st.document.page.width_mm = w;
                st.document.page.height_mm = h;
                st.dirty = true;
                Task::none()
            }
            SetMarginPreset(preset) => {
                let st = &mut self.state.word_studio;
                st.push_undo();
                st.document.page.margins_mm = preset.to_margins();
                st.dirty = true;
                Task::none()
            }
            SetZoom(pct) => {
                self.state.word_studio.zoom_pct = pct.clamp(75, 135);
                Task::none()
            }
            ToggleFindBar => {
                self.state.word_studio.find_open = !self.state.word_studio.find_open;
                self.state.word_studio.floating_menu = None;
                Task::none()
            }
            FindQueryChanged(q) => {
                self.state.word_studio.find_query = q;
                self.state.word_studio.find_active_index = 0;
                Task::none()
            }
            ReplaceTextChanged(v) => {
                self.state.word_studio.replace_text = v;
                Task::none()
            }
            ToggleCaseSensitive => {
                self.state.word_studio.find_case_sensitive = !self.state.word_studio.find_case_sensitive;
                self.state.word_studio.find_active_index = 0;
                Task::none()
            }
            FindStep(delta) => {
                let st = &mut self.state.word_studio;
                let matches = st.find_matches();
                if matches.is_empty() {
                    st.notice = Some("未找到匹配项".into());
                } else {
                    let len = matches.len() as isize;
                    let cur = (st.find_active_index as isize).rem_euclid(len);
                    let next = (cur + delta).rem_euclid(len) as usize;
                    st.jump_to_find_match(next);
                }
                Task::none()
            }
            ReplaceCurrent => {
                if self.state.word_studio.replace_current_find_match() {
                    self.state.word_studio.notice = Some("已替换当前匹配".into());
                } else {
                    self.state.word_studio.notice = Some("没有可替换的匹配项".into());
                }
                Task::none()
            }
            PickInsertImage => Task::perform(
                async {
                    tokio::task::spawn_blocking(pick_local_files_dialog)
                        .await
                        .unwrap_or_default()
                },
                |paths| Message::Word(ImagesPicked(paths)),
            ),
            ImagesPicked(paths) => {
                let st = &mut self.state.word_studio;
                let mut inserted = 0usize;
                for raw in paths {
                    let clean = strip_verbatim_prefix(&raw);
                    let Ok(bytes) = std::fs::read(&clean) else {
                        continue;
                    };
                    let Some((mime, nat_w, nat_h)) = probe_image_mime_and_size(&bytes) else {
                        st.error = Some(format!("暂不支持该图片格式（支持 PNG/JPEG/GIF/BMP/TIFF）：{clean}"));
                        continue;
                    };
                    if inserted == 0 {
                        st.push_undo();
                    }
                    let max_w = 420.0_f64;
                    let scale = if nat_w > max_w { max_w / nat_w } else { 1.0 };
                    let width_px = (nat_w * scale).clamp(48.0, 580.0);
                    let height_px = (nat_h * scale).clamp(32.0, 720.0);
                    let media_id = st.next_id("img");
                    let alt = Path::new(&clean)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("image")
                        .to_owned();
                    st.document.media.insert(
                        media_id.clone(),
                        Media {
                            mime: mime.to_owned(),
                            data_base64: B64.encode(&bytes),
                        },
                    );
                    let block_id = st.next_id("pic");
                    let insert_at = st
                        .selected_block
                        .map(|i| i + 1)
                        .unwrap_or(st.document.blocks.len())
                        .min(st.document.blocks.len());
                    st.document.blocks.insert(
                        insert_at,
                        Block::Image {
                            id: block_id,
                            media_id,
                            width_px,
                            height_px,
                            alt,
                            align: Some(Align::Center),
                        },
                    );
                    st.selected_block = Some(insert_at);
                    inserted += 1;
                }
                if inserted > 0 {
                    st.dirty = true;
                    st.rebuild_media_handles();
                    st.rebuild_derived();
                    st.notice = Some(format!("已插入 {inserted} 张图片"));
                }
                Task::none()
            }
            SetImageWidth(idx, target_w) => {
                let st = &mut self.state.word_studio;
                if let Some(Block::Image { width_px, height_px, .. }) = st.document.blocks.get(idx) {
                    let ratio = if *width_px > 1.0 { *height_px / *width_px } else { 0.66 };
                    st.push_undo();
                    if let Some(Block::Image { width_px, height_px, .. }) = st.document.blocks.get_mut(idx) {
                        *width_px = target_w.clamp(80.0, 600.0);
                        *height_px = (*width_px * ratio).clamp(48.0, 760.0);
                        st.dirty = true;
                    }
                }
                Task::none()
            }
            DeleteImage(idx) => {
                let st = &mut self.state.word_studio;
                if matches!(st.document.blocks.get(idx), Some(Block::Image { .. })) {
                    st.push_undo();
                    st.document.blocks.remove(idx);
                    st.dirty = true;
                    st.rebuild_derived();
                    st.resync_selection();
                    st.notice = Some("已删除图片".into());
                }
                Task::none()
            }
            RunReplaceAll => {
                let st = &mut self.state.word_studio;
                if st.find_query.is_empty() {
                    return Task::none();
                }
                let q = st.find_query.clone();
                let v = st.replace_text.clone();
                let cs = st.find_case_sensitive;
                st.push_undo();
                match ops::replace(&mut st.document, &q, &v, cs, false) {
                    Ok(0) => {
                        st.undo_stack.pop();
                        st.notice = Some("未找到匹配内容".into());
                    }
                    Ok(n) => {
                        st.dirty = true;
                        st.rebuild_derived();
                        st.resync_selection();
                        st.notice = Some(format!("已替换 {n} 处匹配"));
                    }
                    Err(e) => {
                        st.undo_stack.pop();
                        st.error = Some(format!("替换失败：{e}"));
                    }
                }
                Task::none()
            }
            Undo => {
                if self.state.word_studio.undo() {
                    self.state.word_studio.notice = Some("已撤销".into());
                }
                Task::none()
            }
            Redo => {
                if self.state.word_studio.redo() {
                    self.state.word_studio.notice = Some("已重做".into());
                }
                Task::none()
            }
            Save => {
                let ws = self.state.active_workspace();
                let st = &mut self.state.word_studio;
                if st.saving { return Task::none(); }
                let target = if let Some(existing) = st.file_path.as_deref() {
                    PathBuf::from(strip_verbatim_prefix(existing))
                } else {
                    let base = if st.document.title.trim().is_empty() {
                        "untitled".to_owned()
                    } else {
                        st.document.title.trim().replace(['/', '\\', ':'], "_")
                    };
                    let rel = format!("{base}.docx");
                    if ws.trim().is_empty() {
                        PathBuf::from(rel)
                    } else {
                        Path::new(&ws).join(rel)
                    }
                };
                if let Err(e) = st.document.validate() {
                    st.error = Some(format!("文档校验失败：{e}"));
                    return Task::none();
                }
                let doc = st.document.clone();
                let display = strip_verbatim_prefix(&target.to_string_lossy()).replace('\\', "/");
                let epoch = st.paper_epoch;
                st.saving = true;
                st.saving_document = Some(doc.clone());
                st.error = None;
                Task::perform(
                    async move {
                        let res = tokio::task::spawn_blocking(move || {
                            let bytes = ooxml::export(&doc)
                                .map_err(|e| format!("导出 .docx 失败：{e}"))?;
                            atomic_write_bytes(&target, &bytes)?;
                            Ok::<String, String>(display)
                        })
                        .await
                        .unwrap_or_else(|e| Err(format!("保存异常：{e}")));
                        Message::Word(Saved(epoch, res))
                    },
                    |m| m,
                )
            }
            Saved(epoch, _) if epoch != self.state.word_studio.paper_epoch => Task::none(),
            Saved(_, Ok(path)) => {
                self.state.word_studio.saving = false;
                let snapshot = self.state.word_studio.saving_document.take();
                self.state.word_studio.dirty = snapshot.as_ref() != Some(&self.state.word_studio.document);
                self.state.word_studio.file_path = Some(path.clone());
                self.state.word_studio.sync_active_tab_snapshot();
                self.state.word_studio.notice = Some("已保存 .docx".into());
                self.update(Message::Word(RefreshFiles))
            }
            Saved(_, Err(err)) => {
                self.state.word_studio.saving = false;
                self.state.word_studio.saving_document = None;
                self.state.word_studio.error = Some(err);
                Task::none()
            }
            RevealFile => {
                if let Some(p) = self.state.word_studio.file_path.as_deref() {
                    let path = Path::new(p);
                    let dir = path.parent().unwrap_or(path);
                    let _ = open_path_in_os(dir);
                }
                Task::none()
            }
            ExportMarkdown => {
                let md = self.state.word_studio.to_markdown();
                let title = self.state.word_studio.document.title.clone();
                let md_path = self.state.word_studio.file_path.as_deref().map(|p| {
                    let pb = PathBuf::from(p).with_extension("md");
                    strip_verbatim_prefix(&pb.to_string_lossy()).replace('\\', "/")
                });
                if let Some(path) = md_path.as_deref() {
                    if let Err(e) = std::fs::write(path, &md) {
                        self.state.word_studio.error = Some(format!("导出 Markdown 失败：{e}"));
                        return Task::none();
                    }
                    self.state.word_studio.notice = Some(format!("已导出 Markdown：{path}"));
                    return self.update(Message::Markdown(MarkdownMessage::Enter(Some(
                        path.to_owned(),
                    ))));
                }
                self.state.markdown_studio.load_document(None, md);
                self.state.markdown_studio.doc_title = format!("{title}.md");
                self.state.markdown_studio.dirty = true;
                self.state.markdown_studio.notice = Some("已从 Word 导出至 Markdown 工作台".into());
                self.state.active_dock = ActiveDock::Markdown;
                Task::none()
            }
            ExportHtml => {
                let html = self.state.word_studio.to_html();
                let ws = self.state.active_workspace();
                let target = if let Some(p) = self.state.word_studio.file_path.as_deref() {
                    PathBuf::from(strip_verbatim_prefix(p)).with_extension("html")
                } else {
                    let base = if self.state.word_studio.document.title.trim().is_empty() {
                        "untitled".to_owned()
                    } else {
                        self.state.word_studio.document.title.trim().replace(['/', '\\', ':'], "_")
                    };
                    let rel = format!("{base}.html");
                    if ws.trim().is_empty() {
                        PathBuf::from(rel)
                    } else {
                        Path::new(&ws).join(rel)
                    }
                };
                if let Some(parent) = target.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                let display = strip_verbatim_prefix(&target.to_string_lossy()).replace('\\', "/");
                match std::fs::write(&target, html) {
                    Ok(()) => {
                        self.state.word_studio.notice = Some(format!("已导出可打印 HTML：{display}"));
                    }
                    Err(e) => {
                        self.state.word_studio.error = Some(format!("导出 HTML 失败：{e}"));
                    }
                }
                Task::none()
            }
            ExportTypesetPdf
            | ExportTypesetPdfDone(_)
            | TableSetCellValign(_)
            | TableToggleKeepTogether
            | TableApplyZebra
            | SetImageAlign(_, _)
            | InsertTocBlock => self.handle_word_ext(msg),
            ActionPoll(Err(_)) => {
                self.state.word_studio.action_polling = false;
                Task::none()
            }
            ActionPoll(Ok(payload)) => {
                self.state.word_studio.action_polling = false;
                if let Some(seq) = payload["latest_seq"].as_u64().or_else(|| payload["seq"].as_u64()) {
                    self.state.word_studio.action_seq = self.state.word_studio.action_seq.max(seq);
                }
                let Some(actions) = payload["actions"].as_array() else {
                    return Task::none();
                };
                for item in actions {
                    if let Some(seq) = item["seq"].as_u64() {
                        self.state.word_studio.action_seq = self.state.word_studio.action_seq.max(seq);
                    }
                }
                let ws = self.state.active_workspace();
                let mut tasks = Vec::new();
                for item in actions {
                    let kind = item["action"].as_str().unwrap_or("");
                    let params = &item["params"];
                    match kind {
                        "document_updated" => {
                            let Some(raw_path) = params["path"].as_str().filter(|s| !s.trim().is_empty()) else {
                                continue;
                            };
                            let resolved = resolve_word_path(&ws, raw_path);
                            let display = strip_verbatim_prefix(&resolved.to_string_lossy()).replace('\\', "/");
                            let created = params["created"].as_bool().unwrap_or(false);
                            if created {
                                tasks.push(self.update(Message::Word(RefreshFiles)));
                            }
                            let same_open = self.state.word_studio.file_path.as_deref().is_some_and(|cur| {
                                let a = cur.replace('\\', "/");
                                if cfg!(windows) { a.eq_ignore_ascii_case(&display) } else { a == display }
                            });
                            let auto_open_created = created
                                && self.state.active_dock == ActiveDock::Word
                                && self.state.word_studio.file_path.is_none();
                            if same_open || auto_open_created {
                                let focus_block_id = params["focus_block_id"].as_str().map(str::to_owned);
                                let tool = params["tool"].as_str().unwrap_or("word").to_owned();
                                tasks.push(
                                    Task::future(async move {
                                        tokio::task::spawn_blocking(move || {
                                            let bytes = std::fs::read(&resolved).ok()?;
                                            let mut doc = ooxml::parse(&bytes).ok()?;
                                            if doc.title.trim().is_empty() || doc.title == "未命名文档" {
                                                if let Some(stem) = resolved.file_stem().and_then(|s| s.to_str()) {
                                                    doc.title = stem.to_owned();
                                                }
                                            }
                                            Some((display, doc))
                                        })
                                        .await
                                        .ok()
                                        .flatten()
                                    })
                                    .then(move |loaded| match loaded {
                                        Some((path, doc)) => Task::done(Message::Word(AiSyncedReload {
                                            path,
                                            doc,
                                            focus_block_id: focus_block_id.clone(),
                                            tool: tool.clone(),
                                            find_query: None,
                                            zoom_pct: None,
                                            open_inspector: None,
                                            message: None,
                                        })),
                                        None => Task::none(),
                                    }),
                                );
                            }
                        }
                        "focus_view" => {
                            self.state.active_dock = ActiveDock::Word;
                            let focus_block_id = params["block_id"].as_str().map(str::to_owned);
                            let find_query = params["find_query"].as_str().map(str::to_owned);
                            let zoom_pct = params["zoom_pct"].as_u64().map(|z| z.clamp(75, 135) as u16);
                            let open_inspector = params["open_inspector"].as_bool();
                            let message = params["message"].as_str().map(str::to_owned);
                            if let Some(raw_path) = params["path"].as_str().filter(|s| !s.trim().is_empty()) {
                                let resolved = resolve_word_path(&ws, raw_path);
                                let display = strip_verbatim_prefix(&resolved.to_string_lossy()).replace('\\', "/");
                                let same_open = self.state.word_studio.file_path.as_deref().is_some_and(|cur| {
                                    let a = cur.replace('\\', "/");
                                    if cfg!(windows) { a.eq_ignore_ascii_case(&display) } else { a == display }
                                });
                                if !same_open && resolved.is_file() {
                                    tasks.push(
                                        Task::future(async move {
                                            tokio::task::spawn_blocking(move || {
                                                let bytes = std::fs::read(&resolved).ok()?;
                                                let mut doc = ooxml::parse(&bytes).ok()?;
                                                if doc.title.trim().is_empty() || doc.title == "未命名文档" {
                                                    if let Some(stem) = resolved.file_stem().and_then(|s| s.to_str()) {
                                                        doc.title = stem.to_owned();
                                                    }
                                                }
                                                Some((display, doc))
                                            })
                                            .await
                                            .ok()
                                            .flatten()
                                        })
                                        .then(move |loaded| match loaded {
                                            Some((path, doc)) => Task::done(Message::Word(AiSyncedReload {
                                                path,
                                                doc,
                                                focus_block_id: focus_block_id.clone(),
                                                tool: String::new(),
                                                find_query: find_query.clone(),
                                                zoom_pct,
                                                open_inspector,
                                                message: message.clone(),
                                            })),
                                            None => Task::none(),
                                        }),
                                    );
                                    continue;
                                }
                            }
                            let st = &mut self.state.word_studio;
                            if let Some(bid) = focus_block_id.as_deref() {
                                st.select_block_by_id(bid);
                            }
                            if let Some(q) = find_query {
                                st.find_open = !q.is_empty();
                                st.find_query = q;
                                st.find_active_index = 0;
                                if !st.find_query.is_empty() {
                                    st.jump_to_find_match(0);
                                }
                            }
                            if let Some(z) = zoom_pct {
                                st.zoom_pct = z;
                            }
                            if let Some(open) = open_inspector {
                                st.inspector_open = open;
                            }
                            if let Some(msg) = message {
                                st.notice = Some(msg);
                            }
                        }
                        _ => {}
                    }
                }
                if payload["truncated"].as_bool() == Some(true)
                    && tasks.is_empty()
                    && let Some(path) = self.state.word_studio.file_path.clone()
                {
                    tasks.push(self.update(Message::Word(OpenFile(path))));
                }
                Task::batch(tasks)
            }
            AiSyncedReload {
                path,
                doc,
                focus_block_id,
                tool,
                find_query,
                zoom_pct,
                open_inspector,
                message,
            } => {
                let st = &mut self.state.word_studio;
                st.apply_ai_synced_document(path, doc, focus_block_id.as_deref(), &tool);
                if let Some(q) = find_query {
                    st.find_open = !q.is_empty();
                    st.find_query = q;
                    st.find_active_index = 0;
                    if !st.find_query.is_empty() {
                        st.jump_to_find_match(0);
                    }
                }
                if let Some(z) = zoom_pct {
                    st.zoom_pct = z;
                }
                if let Some(open) = open_inspector {
                    st.inspector_open = open;
                }
                if let Some(msg) = message {
                    st.notice = Some(msg);
                }
                Task::none()
            }
        }
    }
}
