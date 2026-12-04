//! Embedded in-window Word Studio (`.docx`) update handlers, powered by `rust_docx`.

use crate::QuickAgentApp;
use crate::kernel::{open_path_in_os, strip_verbatim_prefix};
use crate::state::*;
use iced::Task;
use rust_docx::ast::{Align, Block, Cell, Document, Row, Run};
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

fn clone_block_with_fresh_ids(st: &mut WordStudioState, block: &Block) -> Block {
    match block {
        Block::Heading { level, align, runs, .. } => Block::Heading {
            id: st.next_id("h"),
            level: *level,
            align: *align,
            runs: runs.clone(),
        },
        Block::Paragraph { align, runs, .. } => Block::Paragraph {
            id: st.next_id("p"),
            align: *align,
            runs: runs.clone(),
        },
        Block::ListItem { ordered, level, runs, .. } => Block::ListItem {
            id: st.next_id("li"),
            ordered: *ordered,
            level: *level,
            runs: runs.clone(),
        },
        Block::Table { rows, .. } => {
            let new_rows = rows
                .iter()
                .map(|r| Row {
                    id: st.next_id("tr"),
                    cells: r
                        .cells
                        .iter()
                        .map(|c| Cell {
                            id: st.next_id("tc"),
                            blocks: c
                                .blocks
                                .iter()
                                .map(|b| clone_block_with_fresh_ids(st, b))
                                .collect(),
                        })
                        .collect(),
                })
                .collect();
            Block::Table {
                id: st.next_id("tbl"),
                rows: new_rows,
            }
        }
        Block::Image {
            media_id,
            width_px,
            height_px,
            alt,
            ..
        } => Block::Image {
            id: st.next_id("img"),
            media_id: media_id.clone(),
            width_px: *width_px,
            height_px: *height_px,
            alt: alt.clone(),
        },
        Block::PageBreak { .. } => Block::PageBreak {
            id: st.next_id("pb"),
        },
    }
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
                self.state.word_studio.notice = Some("已无损加载 Word 文档".into());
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
            BlockEditorAction(action) => {
                let is_edit = action.is_edit();
                self.state.word_studio.block_editor.perform(action);
                if is_edit {
                    let new_text = self.state.word_studio.block_editor.text();
                    let st = &mut self.state.word_studio;
                    if let Some(idx) = st.selected_block
                        && let Some(block) = st.document.blocks.get_mut(idx)
                        && let Some(runs) = block.runs_mut()
                    {
                        update_runs_text(runs, new_text);
                        st.dirty = true;
                        st.rebuild_derived();
                    }
                }
                Task::none()
            }
            SelectTableCell(bidx, row, col) => {
                self.state.word_studio.select_table_cell(bidx, row, col);
                Task::none()
            }
            CellEditorAction(action) => {
                let is_edit = action.is_edit();
                self.state.word_studio.cell_editor.perform(action);
                if is_edit {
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
                    WordBlockKind::Paragraph => Block::Paragraph { id, align, runs },
                    WordBlockKind::Heading1 => Block::Heading { id, level: 1, align, runs },
                    WordBlockKind::Heading2 => Block::Heading { id, level: 2, align, runs },
                    WordBlockKind::Heading3 => Block::Heading { id, level: 3, align, runs },
                    WordBlockKind::BulletList => Block::ListItem { id, ordered: false, level: 0, runs },
                    WordBlockKind::OrderedList => Block::ListItem { id, ordered: true, level: 0, runs },
                    WordBlockKind::Table | WordBlockKind::PageBreak => return Task::none(),
                };
                st.push_undo();
                st.document.blocks[idx] = converted;
                st.dirty = true;
                st.rebuild_derived();
                Task::none()
            }
            InsertBlock(kind) => {
                let st = &mut self.state.word_studio;
                st.push_undo();
                let block = match kind {
                    WordBlockKind::Paragraph => Block::Paragraph {
                        id: st.next_id("p"),
                        align: Align::Left,
                        runs: vec![make_run("")],
                    },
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
            MoveBlock(delta) => {
                let st = &mut self.state.word_studio;
                let Some(idx) = st.selected_block else { return Task::none(); };
                let target = idx as isize + delta;
                if target < 0 || target as usize >= st.document.blocks.len() {
                    return Task::none();
                }
                let target = target as usize;
                st.push_undo();
                st.document.blocks.swap(idx, target);
                st.dirty = true;
                st.rebuild_derived();
                st.select_block(target);
                Task::none()
            }
            DuplicateBlock => {
                let st = &mut self.state.word_studio;
                let Some(idx) = st.selected_block else { return Task::none(); };
                let Some(orig) = st.document.blocks.get(idx).cloned() else { return Task::none(); };
                st.push_undo();
                let dup = clone_block_with_fresh_ids(st, &orig);
                st.document.blocks.insert(idx + 1, dup);
                st.dirty = true;
                st.rebuild_derived();
                st.select_block(idx + 1);
                Task::none()
            }
            DeleteBlock => {
                let st = &mut self.state.word_studio;
                let Some(idx) = st.selected_block else { return Task::none(); };
                if idx >= st.document.blocks.len() {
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
                st.select_block(idx.min(st.document.blocks.len().saturating_sub(1)));
                Task::none()
            }
            ToggleBold => {
                let st = &mut self.state.word_studio;
                st.push_undo();
                if mutate_selected_runs(st, |runs| {
                    let next = !runs.first().and_then(|r| r.bold).unwrap_or(false);
                    for r in runs.iter_mut() {
                        r.bold = next.then_some(true);
                    }
                }) {
                    st.dirty = true;
                }
                Task::none()
            }
            ToggleItalic => {
                let st = &mut self.state.word_studio;
                st.push_undo();
                if mutate_selected_runs(st, |runs| {
                    let next = !runs.first().and_then(|r| r.italic).unwrap_or(false);
                    for r in runs.iter_mut() {
                        r.italic = next.then_some(true);
                    }
                }) {
                    st.dirty = true;
                }
                Task::none()
            }
            ToggleUnderline => {
                let st = &mut self.state.word_studio;
                st.push_undo();
                if mutate_selected_runs(st, |runs| {
                    let next = !runs.first().and_then(|r| r.underline).unwrap_or(false);
                    for r in runs.iter_mut() {
                        r.underline = next.then_some(true);
                    }
                }) {
                    st.dirty = true;
                }
                Task::none()
            }
            ToggleStrike => {
                let st = &mut self.state.word_studio;
                st.push_undo();
                if mutate_selected_runs(st, |runs| {
                    let next = !runs.first().and_then(|r| r.strike).unwrap_or(false);
                    for r in runs.iter_mut() {
                        r.strike = next.then_some(true);
                    }
                }) {
                    st.dirty = true;
                }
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
            SetFontSize(opt) => {
                let st = &mut self.state.word_studio;
                st.push_undo();
                if mutate_selected_runs(st, |runs| {
                    for r in runs.iter_mut() {
                        r.font_size_pt = Some(opt.pt());
                    }
                }) {
                    st.dirty = true;
                }
                Task::none()
            }
            SetTextColor(color) => {
                let st = &mut self.state.word_studio;
                st.push_undo();
                if mutate_selected_runs(st, |runs| {
                    for r in runs.iter_mut() {
                        r.color = color.clone();
                    }
                }) {
                    st.dirty = true;
                }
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
                Task::none()
            }
            FindQueryChanged(q) => {
                self.state.word_studio.find_query = q;
                Task::none()
            }
            ReplaceTextChanged(v) => {
                self.state.word_studio.replace_text = v;
                Task::none()
            }
            ToggleCaseSensitive => {
                self.state.word_studio.find_case_sensitive = !self.state.word_studio.find_case_sensitive;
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
                st.saving = true;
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
                        Message::Word(Saved(res))
                    },
                    |m| m,
                )
            }
            Saved(Ok(path)) => {
                self.state.word_studio.saving = false;
                self.state.word_studio.dirty = false;
                self.state.word_studio.file_path = Some(path.clone());
                self.state.word_studio.notice = Some("已无损保存 .docx".into());
                self.update(Message::Word(RefreshFiles))
            }
            Saved(Err(err)) => {
                self.state.word_studio.saving = false;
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
        }
    }
}
