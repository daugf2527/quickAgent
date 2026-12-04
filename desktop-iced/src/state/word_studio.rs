//! Embedded in-window Word Studio (`.docx`) state, powered in-process by `rust_docx`.

use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use iced::widget::{image, text_editor};
use rust_docx::ast::{Align, Block, Cell, Document, Margins, Page, Row, Run};
use rust_docx::ops;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WordSidebarTab {
    #[default]
    Files,
    Outline,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordTemplate {
    Blank,
    TechSpec,
    MeetingNotes,
}

impl WordTemplate {
    pub const ALL: [Self; 3] = [Self::Blank, Self::TechSpec, Self::MeetingNotes];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordPagePreset {
    A4Portrait,
    A4Landscape,
    Letter,
    B5,
}

impl WordPagePreset {
    pub const ALL: [Self; 4] = [
        Self::A4Portrait,
        Self::A4Landscape,
        Self::Letter,
        Self::B5,
    ];

    pub fn from_page(page: &Page) -> Self {
        if (page.width_mm - 297.0).abs() < 4.0 && (page.height_mm - 210.0).abs() < 4.0 {
            Self::A4Landscape
        } else if (page.width_mm - 215.9).abs() < 4.0 && (page.height_mm - 279.4).abs() < 4.0 {
            Self::Letter
        } else if (page.width_mm - 176.0).abs() < 4.0 && (page.height_mm - 250.0).abs() < 4.0 {
            Self::B5
        } else {
            Self::A4Portrait
        }
    }

    pub fn dimensions_mm(self) -> (f64, f64) {
        match self {
            Self::A4Portrait => (210.0, 297.0),
            Self::A4Landscape => (297.0, 210.0),
            Self::Letter => (215.9, 279.4),
            Self::B5 => (176.0, 250.0),
        }
    }
}

impl std::fmt::Display for WordPagePreset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::A4Portrait => write!(f, "A4 纵向 (210×297mm)"),
            Self::A4Landscape => write!(f, "A4 横向 (297×210mm)"),
            Self::Letter => write!(f, "Letter (216×279mm)"),
            Self::B5 => write!(f, "B5 (176×250mm)"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordMarginPreset {
    Standard,
    Moderate,
    Narrow,
    Wide,
}

impl WordMarginPreset {
    pub const ALL: [Self; 4] = [
        Self::Standard,
        Self::Moderate,
        Self::Narrow,
        Self::Wide,
    ];

    pub fn from_margins(m: &Margins) -> Self {
        if m.left <= 15.0 {
            Self::Narrow
        } else if m.left <= 21.0 {
            Self::Moderate
        } else if m.left >= 34.0 {
            Self::Wide
        } else {
            Self::Standard
        }
    }

    pub fn to_margins(self) -> Margins {
        match self {
            Self::Standard => Margins { top: 25.4, right: 25.4, bottom: 25.4, left: 25.4 },
            Self::Moderate => Margins { top: 22.0, right: 19.0, bottom: 22.0, left: 19.0 },
            Self::Narrow => Margins { top: 12.7, right: 12.7, bottom: 12.7, left: 12.7 },
            Self::Wide => Margins { top: 25.4, right: 38.0, bottom: 25.4, left: 38.0 },
        }
    }
}

impl std::fmt::Display for WordMarginPreset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Standard => write!(f, "标准边距 (25.4mm)"),
            Self::Moderate => write!(f, "适中边距 (19mm)"),
            Self::Narrow => write!(f, "窄边距 (12.7mm)"),
            Self::Wide => write!(f, "宽边距 (38mm)"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordFontSizeOption {
    Pt10,
    Pt11,
    Pt12,
    Pt14,
    Pt16,
    Pt18,
    Pt22,
    Pt26,
}

impl WordFontSizeOption {
    pub const ALL: [Self; 8] = [
        Self::Pt10,
        Self::Pt11,
        Self::Pt12,
        Self::Pt14,
        Self::Pt16,
        Self::Pt18,
        Self::Pt22,
        Self::Pt26,
    ];

    pub fn pt(self) -> f64 {
        match self {
            Self::Pt10 => 10.0,
            Self::Pt11 => 11.0,
            Self::Pt12 => 12.0,
            Self::Pt14 => 14.0,
            Self::Pt16 => 16.0,
            Self::Pt18 => 18.0,
            Self::Pt22 => 22.0,
            Self::Pt26 => 26.0,
        }
    }

    pub fn nearest(pt: f64) -> Self {
        Self::ALL
            .into_iter()
            .min_by(|a, b| {
                (a.pt() - pt)
                    .abs()
                    .partial_cmp(&(b.pt() - pt).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .unwrap_or(Self::Pt11)
    }
}

impl std::fmt::Display for WordFontSizeOption {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} pt", self.pt() as u32)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordBlockKind {
    Paragraph,
    Heading1,
    Heading2,
    Heading3,
    BulletList,
    OrderedList,
    Table,
    PageBreak,
}

#[derive(Debug, Clone)]
pub struct WordFileEntry {
    pub name: String,
    pub rel_path: String,
    pub abs_path: String,
}

#[derive(Debug, Clone)]
pub struct WordOutlineItem {
    pub block_index: usize,
    pub level: u8,
    pub title: String,
}

#[derive(Debug, Clone)]
pub enum WordMessage {
    Enter(Option<String>),
    RefreshFiles,
    FilesLoaded(Vec<WordFileEntry>),
    OpenFile(String),
    FileLoaded(Result<(String, Document), String>),
    ToggleSidebar,
    SetSidebarTab(WordSidebarTab),
    ToggleInspector,
    SearchChanged(String),
    ToggleNewDoc,
    NewDocNameChanged(String),
    SetNewDocTemplate(WordTemplate),
    CreateNewDoc,
    TitleChanged(String),
    SelectBlock(usize),
    BlockEditorAction(text_editor::Action),
    SelectTableCell(usize, usize, usize),
    CellEditorAction(text_editor::Action),
    TableAddRow,
    TableRemoveRow,
    TableAddCol,
    TableRemoveCol,
    ConvertBlock(WordBlockKind),
    InsertBlock(WordBlockKind),
    MoveBlock(isize),
    DuplicateBlock,
    DeleteBlock,
    ToggleBold,
    ToggleItalic,
    ToggleUnderline,
    ToggleStrike,
    SetAlign(Align),
    SetFontSize(WordFontSizeOption),
    SetTextColor(Option<String>),
    SetPagePreset(WordPagePreset),
    SetMarginPreset(WordMarginPreset),
    SetZoom(u16),
    ToggleFindBar,
    FindQueryChanged(String),
    ReplaceTextChanged(String),
    ToggleCaseSensitive,
    RunReplaceAll,
    Undo,
    Redo,
    Save,
    Saved(Result<String, String>),
    RevealFile,
    ExportMarkdown,
}

const MAX_UNDO: usize = 40;

pub struct WordStudioState {
    pub file_path: Option<String>,
    pub document: Document,
    pub dirty: bool,
    pub saving: bool,
    pub loading: bool,
    pub sidebar_open: bool,
    pub sidebar_tab: WordSidebarTab,
    pub inspector_open: bool,
    pub files: Vec<WordFileEntry>,
    pub search: String,
    pub outline: Vec<WordOutlineItem>,
    pub selected_block: Option<usize>,
    pub block_editor: text_editor::Content,
    pub selected_cell: Option<(usize, usize)>,
    pub cell_editor: text_editor::Content,
    pub media_handles: BTreeMap<String, image::Handle>,
    pub zoom_pct: u16,
    pub find_open: bool,
    pub find_query: String,
    pub replace_text: String,
    pub find_case_sensitive: bool,
    pub creating_new: bool,
    pub new_doc_name: String,
    pub new_doc_template: WordTemplate,
    pub undo_stack: Vec<Document>,
    pub redo_stack: Vec<Document>,
    pub notice: Option<String>,
    pub error: Option<String>,
    next_id_seq: u64,
}

impl Default for WordStudioState {
    fn default() -> Self {
        let mut s = Self {
            file_path: None,
            document: template_document(WordTemplate::TechSpec, "未命名文档"),
            dirty: false,
            saving: false,
            loading: false,
            sidebar_open: true,
            sidebar_tab: WordSidebarTab::Files,
            inspector_open: true,
            files: Vec::new(),
            search: String::new(),
            outline: Vec::new(),
            selected_block: None,
            block_editor: text_editor::Content::new(),
            selected_cell: None,
            cell_editor: text_editor::Content::new(),
            media_handles: BTreeMap::new(),
            zoom_pct: 100,
            find_open: false,
            find_query: String::new(),
            replace_text: String::new(),
            find_case_sensitive: false,
            creating_new: false,
            new_doc_name: String::new(),
            new_doc_template: WordTemplate::TechSpec,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            notice: None,
            error: None,
            next_id_seq: 100,
        };
        s.rebuild_derived();
        if !s.document.blocks.is_empty() {
            s.select_block(0);
        }
        s
    }
}

impl WordStudioState {
    pub fn next_id(&mut self, prefix: &str) -> String {
        loop {
            self.next_id_seq += 1;
            let candidate = format!("{prefix}-{}", self.next_id_seq);
            let exists = self.document.blocks.iter().any(|b| {
                if b.id() == candidate {
                    return true;
                }
                if let Block::Table { rows, .. } = b {
                    rows.iter().any(|r| {
                        r.id == candidate
                            || r.cells.iter().any(|c| {
                                c.id == candidate
                                    || c.blocks.iter().any(|cb| cb.id() == candidate)
                            })
                    })
                } else {
                    false
                }
            });
            if !exists {
                return candidate;
            }
        }
    }

    pub fn load_document(&mut self, path: Option<String>, doc: Document) {
        self.file_path = path;
        self.document = doc;
        self.dirty = false;
        self.loading = false;
        self.saving = false;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.selected_cell = None;
        self.error = None;
        self.rebuild_media_handles();
        self.rebuild_derived();
        if self.document.blocks.is_empty() {
            self.selected_block = None;
            self.block_editor = text_editor::Content::new();
        } else {
            self.select_block(0);
        }
    }

    pub fn push_undo(&mut self) {
        self.undo_stack.push(self.document.clone());
        if self.undo_stack.len() > MAX_UNDO {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        self.redo_stack.push(self.document.clone());
        self.document = prev;
        self.dirty = true;
        self.rebuild_derived();
        self.resync_selection();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        self.undo_stack.push(self.document.clone());
        self.document = next;
        self.dirty = true;
        self.rebuild_derived();
        self.resync_selection();
        true
    }

    pub fn rebuild_derived(&mut self) {
        self.outline = self
            .document
            .blocks
            .iter()
            .enumerate()
            .filter_map(|(idx, b)| {
                let h = ops::heading(b)?;
                Some(WordOutlineItem {
                    block_index: idx,
                    level: h.level,
                    title: if h.text.trim().is_empty() {
                        format!("（空标题 H{}）", h.level)
                    } else {
                        h.text
                    },
                })
            })
            .collect();
    }

    pub fn rebuild_media_handles(&mut self) {
        self.media_handles.clear();
        for (id, media) in &self.document.media {
            if let Ok(bytes) = B64.decode(media.data_base64.trim()) {
                self.media_handles
                    .insert(id.clone(), image::Handle::from_bytes(bytes));
            }
        }
    }

    pub fn resync_selection(&mut self) {
        if self.document.blocks.is_empty() {
            self.selected_block = None;
            self.selected_cell = None;
            self.block_editor = text_editor::Content::new();
            self.cell_editor = text_editor::Content::new();
            return;
        }
        let idx = self
            .selected_block
            .unwrap_or(0)
            .min(self.document.blocks.len().saturating_sub(1));
        self.select_block(idx);
    }

    pub fn select_block(&mut self, index: usize) {
        if index >= self.document.blocks.len() {
            return;
        }
        self.selected_block = Some(index);
        self.selected_cell = None;
        match &self.document.blocks[index] {
            Block::Heading { runs, .. }
            | Block::Paragraph { runs, .. }
            | Block::ListItem { runs, .. } => {
                self.block_editor = text_editor::Content::with_text(&ops::text(runs));
            }
            Block::Table { rows, .. } => {
                self.block_editor = text_editor::Content::new();
                if !rows.is_empty() && !rows[0].cells.is_empty() {
                    self.select_table_cell(index, 0, 0);
                }
            }
            Block::Image { .. } | Block::PageBreak { .. } => {
                self.block_editor = text_editor::Content::new();
            }
        }
    }

    pub fn select_table_cell(&mut self, block_index: usize, row: usize, col: usize) {
        self.selected_block = Some(block_index);
        if let Some(Block::Table { rows, .. }) = self.document.blocks.get(block_index)
            && let Some(cell) = rows.get(row).and_then(|r| r.cells.get(col))
        {
            self.selected_cell = Some((row, col));
            let text = cell
                .blocks
                .iter()
                .filter_map(|b| b.runs().map(ops::text))
                .collect::<Vec<_>>()
                .join("\n");
            self.cell_editor = text_editor::Content::with_text(&text);
        }
    }

    pub fn selected_primary_run(&self) -> Option<&Run> {
        let idx = self.selected_block?;
        match self.document.blocks.get(idx)? {
            Block::Heading { runs, .. }
            | Block::Paragraph { runs, .. }
            | Block::ListItem { runs, .. } => runs.first(),
            Block::Table { rows, .. } => {
                let (r, c) = self.selected_cell?;
                rows.get(r)?
                    .cells
                    .get(c)?
                    .blocks
                    .first()?
                    .runs()?
                    .first()
            }
            _ => None,
        }
    }

    pub fn selected_align(&self) -> Align {
        let Some(idx) = self.selected_block else {
            return Align::Left;
        };
        match self.document.blocks.get(idx) {
            Some(Block::Heading { align, .. } | Block::Paragraph { align, .. }) => *align,
            _ => Align::Left,
        }
    }

    pub fn word_count(&self) -> usize {
        ops::word_count(&self.document)
    }

    pub fn table_count(&self) -> usize {
        self.document
            .blocks
            .iter()
            .filter(|b| matches!(b, Block::Table { .. }))
            .count()
    }

    pub fn image_count(&self) -> usize {
        self.document
            .blocks
            .iter()
            .filter(|b| matches!(b, Block::Image { .. }))
            .count()
    }

    pub fn find_match_count(&self) -> usize {
        if self.find_query.is_empty() {
            return 0;
        }
        let mut clone = self.document.clone();
        ops::replace(
            &mut clone,
            &self.find_query,
            "",
            self.find_case_sensitive,
            true,
        )
        .unwrap_or(0)
    }

    pub fn to_markdown(&self) -> String {
        let mut out = String::new();
        for b in &self.document.blocks {
            match b {
                Block::Heading { level, runs, .. } => {
                    out.push_str(&"#".repeat((*level).clamp(1, 3) as usize));
                    out.push(' ');
                    out.push_str(&ops::text(runs));
                    out.push_str("\n\n");
                }
                Block::Paragraph { runs, .. } => {
                    let t = ops::text(runs);
                    if !t.is_empty() {
                        out.push_str(&t);
                        out.push_str("\n\n");
                    }
                }
                Block::ListItem {
                    ordered,
                    level,
                    runs,
                    ..
                } => {
                    let indent = "  ".repeat((*level).min(4) as usize);
                    let marker = if *ordered { "1. " } else { "- " };
                    out.push_str(&format!("{indent}{marker}{}\n", ops::text(runs)));
                }
                Block::Table { rows, .. } => {
                    for (ri, r) in rows.iter().enumerate() {
                        let vals: Vec<String> = r
                            .cells
                            .iter()
                            .map(|c| {
                                c.blocks
                                    .iter()
                                    .filter_map(|cb| cb.runs().map(ops::text))
                                    .collect::<Vec<_>>()
                                    .join(" ")
                                    .replace('|', "\\|")
                            })
                            .collect();
                        out.push_str(&format!("| {} |\n", vals.join(" | ")));
                        if ri == 0 {
                            let sep = vec!["---"; vals.len().max(1)].join(" | ");
                            out.push_str(&format!("| {sep} |\n"));
                        }
                    }
                    out.push('\n');
                }
                Block::Image { alt, .. } => {
                    out.push_str(&format!("![{alt}](embedded-image)\n\n"));
                }
                Block::PageBreak { .. } => {
                    out.push_str("---\n\n");
                }
            }
        }
        out
    }
}

pub fn make_run(text: impl Into<String>) -> Run {
    Run {
        text: text.into(),
        ..Run::default()
    }
}

pub fn make_table_block(
    next_id: &mut impl FnMut(&str) -> String,
    rows_data: &[&[&str]],
) -> Block {
    let rows = rows_data
        .iter()
        .enumerate()
        .map(|(ri, cols)| {
            let cells = cols
                .iter()
                .map(|cell_txt| Cell {
                    id: next_id("tc"),
                    blocks: vec![Block::Paragraph {
                        id: next_id("tp"),
                        align: Align::Left,
                        runs: vec![Run {
                            text: (*cell_txt).to_owned(),
                            bold: if ri == 0 { Some(true) } else { None },
                            ..Run::default()
                        }],
                    }],
                })
                .collect();
            Row {
                id: next_id("tr"),
                cells,
            }
        })
        .collect();
    Block::Table {
        id: next_id("tbl"),
        rows,
    }
}

pub fn template_document(template: WordTemplate, title: &str) -> Document {
    let mut seq = 1u64;
    let mut nid = |prefix: &str| {
        seq += 1;
        format!("{prefix}-{seq}")
    };
    let blocks = match template {
        WordTemplate::Blank => vec![
            Block::Heading {
                id: nid("h"),
                level: 1,
                align: Align::Left,
                runs: vec![make_run(title)],
            },
            Block::Paragraph {
                id: nid("p"),
                align: Align::Left,
                runs: vec![make_run("在此开始输入正文内容…")],
            },
        ],
        WordTemplate::TechSpec => vec![
            Block::Heading {
                id: nid("h"),
                level: 1,
                align: Align::Left,
                runs: vec![make_run(title)],
            },
            Block::Paragraph {
                id: nid("p"),
                align: Align::Left,
                runs: vec![Run {
                    text: "本窗口内置 Word 工作台直接复用进程内 rust-docx 引擎，无损读写 .docx 文档并支持 A4 纸面排版、样式与表格编辑。".into(),
                    font_size_pt: Some(11.0),
                    ..Run::default()
                }],
            },
            Block::Heading {
                id: nid("h"),
                level: 2,
                align: Align::Left,
                runs: vec![make_run("1. 架构目标与核心能力")],
            },
            Block::ListItem {
                id: nid("li"),
                ordered: false,
                level: 0,
                runs: vec![make_run("所见即所得 A4 纸张画布，点击任意段落或表格单元格即刻编辑")],
            },
            Block::ListItem {
                id: nid("li"),
                ordered: false,
                level: 0,
                runs: vec![make_run("完整标题大纲导航、批量查找替换、撤销/重做与页面边距配置")],
            },
            Block::ListItem {
                id: nid("li"),
                ordered: false,
                level: 0,
                runs: vec![make_run("保留原 .docx 样式与包内资源，支持原子保存与一键导出 Markdown")],
            },
            Block::Heading {
                id: nid("h"),
                level: 2,
                align: Align::Left,
                runs: vec![make_run("2. 里程碑排期")],
            },
            make_table_block(
                &mut nid,
                &[
                    &["阶段", "模块范围", "交付标准", "当前状态"],
                    &["Phase 0", "3×2 创作台 + Markdown", "去 Web 化、分屏实时预览", "已完成"],
                    &["Phase 1", "本窗口 Word 工作台", "A4 排版、表格、无损 .docx", "进行中"],
                    &["Phase 2", "本窗口 Excel 工作台", "多工作表网格与公式求值", "待开始"],
                ],
            ),
            Block::Heading {
                id: nid("h"),
                level: 2,
                align: Align::Left,
                runs: vec![make_run("3. 验收与风险备忘")],
            },
            Block::Paragraph {
                id: nid("p"),
                align: Align::Left,
                runs: vec![make_run("所有路径读写均遵循 Linux / Windows / macOS 跨平台规范，使用临时文件原子替换避免保存中断损坏文档。")],
            },
        ],
        WordTemplate::MeetingNotes => vec![
            Block::Heading {
                id: nid("h"),
                level: 1,
                align: Align::Left,
                runs: vec![make_run(title)],
            },
            Block::Paragraph {
                id: nid("p"),
                align: Align::Left,
                runs: vec![make_run("时间：2026-12-04  |  参会人：产品、研发、设计")],
            },
            Block::Heading {
                id: nid("h"),
                level: 2,
                align: Align::Left,
                runs: vec![make_run("会议议题")],
            },
            Block::ListItem {
                id: nid("li"),
                ordered: true,
                level: 0,
                runs: vec![make_run("确认桌面端 Office 套件全内嵌方案与交互规范")],
            },
            Block::ListItem {
                id: nid("li"),
                ordered: true,
                level: 0,
                runs: vec![make_run("明确各阶段无头视觉验收与回归单测门禁")],
            },
            Block::Heading {
                id: nid("h"),
                level: 2,
                align: Align::Left,
                runs: vec![make_run("行动项")],
            },
            make_table_block(
                &mut nid,
                &[
                    &["事项", "负责人", "截止时间"],
                    &["完成 Word 工作台无头双主题验图", "桌面端团队", "本周五"],
                ],
            ),
        ],
    };
    Document {
        version: 1,
        title: title.to_owned(),
        page: Page::default(),
        blocks,
        media: BTreeMap::new(),
        preserved_package_base64: None,
    }
}

/// Cross-platform relative path normalizer for newly created `.docx` documents.
pub fn normalize_new_word_relpath(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().replace('\\', "/");
    let stripped = trimmed.trim_start_matches("./");
    if stripped.is_empty() {
        return Err("请输入文档名称（例如 docs/方案.docx）".into());
    }
    if stripped.starts_with('/') || stripped.contains(':') {
        return Err("请填写工作区内的相对路径，不能使用绝对路径或盘符".into());
    }
    if stripped.split('/').any(|seg| seg.is_empty() || seg == "." || seg == "..") {
        return Err("路径不能包含 `..` 或空目录段".into());
    }
    let lower = stripped.to_ascii_lowercase();
    if lower.ends_with(".docx") {
        Ok(stripped.to_owned())
    } else {
        Ok(format!("{stripped}.docx"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_template_roundtrips_through_rust_docx_ooxml() {
        let doc = template_document(WordTemplate::TechSpec, "架构评审文档");
        doc.validate().expect("template document must be valid AST");
        let bytes = rust_docx::ooxml::export(&doc).expect("export docx bytes");
        let parsed = rust_docx::ooxml::parse(&bytes).expect("parse docx bytes");
        assert!(parsed.blocks.len() >= 8);
        assert!(ops::word_count(&parsed) > 40);
    }

    #[test]
    fn word_undo_redo_and_find_replace_work() {
        let mut st = WordStudioState::default();
        let before = st.find_match_count();
        assert_eq!(before, 0);
        st.find_query = "rust-docx".into();
        assert_eq!(st.find_match_count(), 1);
        st.push_undo();
        let replaced = ops::replace(&mut st.document, "rust-docx", "QuickDocx", false, false)
            .expect("replace succeeds");
        assert_eq!(replaced, 1);
        assert_eq!(st.find_match_count(), 0);
        assert!(st.undo());
        assert_eq!(st.find_match_count(), 1);
        assert!(st.redo());
        assert_eq!(st.find_match_count(), 0);
    }

    #[test]
    fn normalize_new_word_relpath_enforces_cross_platform_workspace_bounds() {
        assert_eq!(
            normalize_new_word_relpath("docs\\q4-plan"),
            Ok("docs/q4-plan.docx".into())
        );
        assert_eq!(
            normalize_new_word_relpath("report.DOCX"),
            Ok("report.DOCX".into())
        );
        assert!(normalize_new_word_relpath("../escape.docx").is_err());
        assert!(normalize_new_word_relpath("C:\\temp\\bad.docx").is_err());
        assert!(normalize_new_word_relpath("/etc/passwd").is_err());
    }
}
