//! Embedded in-window Word Studio (`.docx`) state, powered in-process by `rust_docx`.

use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use iced::widget::{image, text_editor};
use rust_docx::ast::{Align, Block, BlockStyle, Cell, Document, Margins, Page, Row, Run};
use rust_docx::ops;
use std::collections::BTreeMap;

mod paper;
pub use paper::*;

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
pub enum WordFontFamilyOption {
    Default,
    MicrosoftYaHei,
    SimSun,
    SimHei,
    KaiTi,
    TimesNewRoman,
    Arial,
    Monospace,
}

impl WordFontFamilyOption {
    pub const ALL: [Self; 8] = [
        Self::Default,
        Self::MicrosoftYaHei,
        Self::SimSun,
        Self::SimHei,
        Self::KaiTi,
        Self::TimesNewRoman,
        Self::Arial,
        Self::Monospace,
    ];

    pub fn ooxml_name(self) -> Option<&'static str> {
        match self {
            Self::Default => None,
            Self::MicrosoftYaHei => Some("Microsoft YaHei"),
            Self::SimSun => Some("SimSun"),
            Self::SimHei => Some("SimHei"),
            Self::KaiTi => Some("KaiTi"),
            Self::TimesNewRoman => Some("Times New Roman"),
            Self::Arial => Some("Arial"),
            Self::Monospace => Some("Consolas"),
        }
    }

    pub fn from_ooxml(name: Option<&str>) -> Self {
        let Some(raw) = name.map(str::trim).filter(|s| !s.is_empty()) else {
            return Self::Default;
        };
        let lower = raw.to_ascii_lowercase();
        if lower.contains("yahei") || raw.contains("雅黑") {
            Self::MicrosoftYaHei
        } else if lower.contains("simsun") || lower.contains("song") || raw.contains("宋体") {
            Self::SimSun
        } else if lower.contains("simhei") || lower.contains("heiti") || raw.contains("黑体") {
            Self::SimHei
        } else if lower.contains("kaiti") || raw.contains("楷体") {
            Self::KaiTi
        } else if lower.contains("times") {
            Self::TimesNewRoman
        } else if lower.contains("arial") || lower.contains("helvetica") {
            Self::Arial
        } else if lower.contains("consolas")
            || lower.contains("courier")
            || lower.contains("mono")
            || raw.contains("等宽")
        {
            Self::Monospace
        } else {
            Self::Default
        }
    }
}

impl std::fmt::Display for WordFontFamilyOption {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Default => write!(f, "默认字体"),
            Self::MicrosoftYaHei => write!(f, "微软雅黑"),
            Self::SimSun => write!(f, "宋体"),
            Self::SimHei => write!(f, "黑体"),
            Self::KaiTi => write!(f, "楷体"),
            Self::TimesNewRoman => write!(f, "Times New Roman"),
            Self::Arial => write!(f, "Arial"),
            Self::Monospace => write!(f, "等宽代码"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordLineSpacingOption {
    Single,
    Normal,
    OneHalf,
    Double,
}

impl WordLineSpacingOption {
    pub const ALL: [Self; 4] = [Self::Single, Self::Normal, Self::OneHalf, Self::Double];

    pub fn value(self) -> f64 {
        match self {
            Self::Single => 1.0,
            Self::Normal => 1.15,
            Self::OneHalf => 1.5,
            Self::Double => 2.0,
        }
    }

    pub fn nearest(val: Option<f64>) -> Self {
        let v = val.unwrap_or(1.15);
        Self::ALL
            .into_iter()
            .min_by(|a, b| {
                (a.value() - v)
                    .abs()
                    .partial_cmp(&(b.value() - v).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .unwrap_or(Self::Normal)
    }
}

impl std::fmt::Display for WordLineSpacingOption {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Single => write!(f, "1.0× 行距"),
            Self::Normal => write!(f, "1.15× 行距"),
            Self::OneHalf => write!(f, "1.5× 行距"),
            Self::Double => write!(f, "2.0× 行距"),
        }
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
    Paper(PaperEdit),
    ScrollPaper(f32),
    SelectTableCell(usize, usize, usize),
    CellEditorAction(text_editor::Action),
    TableAddRow,
    TableRemoveRow,
    TableAddCol,
    TableRemoveCol,
    ConvertBlock(WordBlockKind),
    InsertBlock(WordBlockKind),
    DeleteTable,
    ToggleBold,
    ToggleItalic,
    ToggleUnderline,
    ToggleStrike,
    SetAlign(Align),
    SetFontFamily(WordFontFamilyOption),
    SetFontSize(WordFontSizeOption),
    SetTextColor(Option<String>),
    SetHighlight(Option<String>),
    SetLineSpacing(WordLineSpacingOption),
    ToggleFirstLineIndent,
    AdjustIndent(i8),
    ToggleFormatPainter,
    ApplyFormatPainter,
    ClearFormatting,
    SetPagePreset(WordPagePreset),
    SetMarginPreset(WordMarginPreset),
    SetHeaderText(String),
    SetFooterText(String),
    TogglePageNumbers,
    SetZoom(u16),
    ToggleFindBar,
    FindQueryChanged(String),
    ReplaceTextChanged(String),
    ToggleCaseSensitive,
    FindStep(isize),
    ReplaceCurrent,
    RunReplaceAll,
    PickInsertImage,
    ImagesPicked(Vec<String>),
    SetImageWidth(usize, f64),
    DeleteImage(usize),
    Undo,
    Redo,
    Save,
    Saved(u64, Result<String, String>),
    RevealFile,
    ExportMarkdown,
    ExportHtml,
    ActionPoll(Result<serde_json::Value, String>),
    AiSyncedReload {
        path: String,
        doc: Document,
        focus_block_id: Option<String>,
        tool: String,
        find_query: Option<String>,
        zoom_pct: Option<u16>,
        open_inspector: Option<bool>,
        message: Option<String>,
    },
}

const MAX_UNDO: usize = 40;

pub struct WordStudioState {
    pub file_path: Option<String>,
    pub document: Document,
    pub dirty: bool,
    pub saving: bool,
    pub saving_document: Option<Document>,
    pub loading: bool,
    pub sidebar_open: bool,
    pub sidebar_tab: WordSidebarTab,
    pub inspector_open: bool,
    pub files: Vec<WordFileEntry>,
    pub search: String,
    pub outline: Vec<WordOutlineItem>,
    pub selected_block: Option<usize>,
    pub paper: WordSelection,
    pub paper_epoch: u64,
    pending_run: Option<Run>,
    input_group: Option<InputGroup>,
    pub selected_cell: Option<(usize, usize)>,
    pub cell_editor: text_editor::Content,
    pub media_handles: BTreeMap<String, image::Handle>,
    pub zoom_pct: u16,
    pub find_open: bool,
    pub find_query: String,
    pub replace_text: String,
    pub find_case_sensitive: bool,
    pub find_active_index: usize,
    pub format_painter: Option<Run>,
    pub creating_new: bool,
    pub new_doc_name: String,
    pub new_doc_template: WordTemplate,
    pub undo_stack: Vec<(Document, WordSelection)>,
    pub redo_stack: Vec<(Document, WordSelection)>,
    pub notice: Option<String>,
    pub error: Option<String>,
    pub action_seq: u64,
    pub action_polling: bool,
    next_id_seq: u64,
}

impl Default for WordStudioState {
    fn default() -> Self {
        let mut s = Self {
            file_path: None,
            document: template_document(WordTemplate::Blank, "未命名文档"),
            dirty: false,
            saving: false,
            saving_document: None,
            loading: false,
            sidebar_open: true,
            sidebar_tab: WordSidebarTab::Files,
            inspector_open: false,
            files: Vec::new(),
            search: String::new(),
            outline: Vec::new(),
            selected_block: None,
            paper: WordSelection::default(),
            paper_epoch: 0,
            pending_run: None,
            input_group: None,
            selected_cell: None,
            cell_editor: text_editor::Content::new(),
            media_handles: BTreeMap::new(),
            zoom_pct: 100,
            find_open: false,
            find_query: String::new(),
            replace_text: String::new(),
            find_case_sensitive: false,
            find_active_index: 0,
            format_painter: None,
            creating_new: false,
            new_doc_name: String::new(),
            new_doc_template: WordTemplate::Blank,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            notice: None,
            error: None,
            action_seq: 0,
            action_polling: false,
            next_id_seq: 100,
        };
        s.normalize_paper();
        s.rebuild_derived();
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
        self.paper_epoch = self.paper_epoch.wrapping_add(1);
        self.document = doc;
        self.dirty = false;
        self.loading = false;
        self.saving = false;
        self.saving_document = None;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.selected_cell = None;
        self.format_painter = None;
        self.find_active_index = 0;
        self.error = None;
        self.rebuild_media_handles();
        self.normalize_paper();
        self.rebuild_derived();
    }

    pub fn push_undo(&mut self) {
        super::push_undo_snapshot(
            &mut self.undo_stack,
            &mut self.redo_stack,
            (self.document.clone(), self.paper),
            MAX_UNDO,
        );
    }

    pub fn undo(&mut self) -> bool {
        let Some((prev, selection)) = super::pop_undo_snapshot(
            &mut self.undo_stack,
            &mut self.redo_stack,
            (self.document.clone(), self.paper),
        ) else {
            return false;
        };
        self.document = prev;
        self.paper = selection;
        self.dirty = true;
        self.rebuild_derived();
        self.resync_selection();
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some((next, selection)) = super::pop_redo_snapshot(
            &mut self.undo_stack,
            &mut self.redo_stack,
            (self.document.clone(), self.paper),
        ) else {
            return false;
        };
        self.document = next;
        self.paper = selection;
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
        self.repair_paper_selection();
    }

    pub fn select_block_by_id(&mut self, block_id: &str) -> bool {
        let Some(idx) = self.document.blocks.iter().position(|b| b.id() == block_id) else {
            return false;
        };
        self.select_block(idx);
        true
    }

    pub fn apply_ai_synced_document(
        &mut self,
        path: String,
        doc: Document,
        focus_block_id: Option<&str>,
        tool: &str,
    ) {
        let same_file = self.file_path.as_deref().is_some_and(|cur| {
            let a = cur.replace('\\', "/");
            let b = path.replace('\\', "/");
            if cfg!(windows) {
                a.eq_ignore_ascii_case(&b)
            } else {
                a == b
            }
        });
        if same_file {
            self.push_undo();
            self.document = doc;
            self.dirty = false;
            self.loading = false;
            self.error = None;
            self.rebuild_media_handles();
            self.rebuild_derived();
            if let Some(bid) = focus_block_id {
                if !self.select_block_by_id(bid) {
                    self.resync_selection();
                }
            } else {
                self.resync_selection();
            }
            if !tool.is_empty() {
                self.notice = Some(format!("AI 已实时更新文档（{tool}）· 可 Ctrl+Z 撤销"));
            }
        } else {
            self.load_document(Some(path), doc);
            if let Some(bid) = focus_block_id {
                self.select_block_by_id(bid);
            }
            if !tool.is_empty() {
                self.notice = Some(format!("AI 已打开并更新文档（{tool}）"));
            }
        }
    }

    pub fn select_block(&mut self, index: usize) {
        let Some(block) = self.document.blocks.get(index) else { return; };
        match block {
            Block::Table { rows, .. } => {
                self.selected_block = Some(index);
                self.selected_cell = None;
                if rows.first().is_some_and(|r| !r.cells.is_empty()) {
                    self.select_table_cell(index, 0, 0);
                }
            }
            block if block.runs().is_some() => self.paper_action(PaperEdit::Place(WordCaret { block: index, byte: 0 }, false)),
            _ => {
                self.selected_block = Some(index);
                self.selected_cell = None;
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
            Block::Heading { .. } | Block::Paragraph { .. } | Block::ListItem { .. } => self.paper_primary_run(),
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

    pub fn char_count(&self) -> usize {
        let mut count = 0usize;
        for b in &self.document.blocks {
            if let Some(runs) = b.runs() {
                count += runs.iter().map(|r| r.text.chars().count()).sum::<usize>();
            } else if let Block::Table { rows, .. } = b {
                for row in rows {
                    for cell in &row.cells {
                        for cb in &cell.blocks {
                            if let Some(runs) = cb.runs() {
                                count += runs.iter().map(|r| r.text.chars().count()).sum::<usize>();
                            }
                        }
                    }
                }
            }
        }
        count
    }

    pub fn estimated_page_count(&self) -> usize {
        let explicit_breaks = self
            .document
            .blocks
            .iter()
            .filter(|b| matches!(b, Block::PageBreak { .. }))
            .count();
        let weight: usize = self
            .document
            .blocks
            .iter()
            .map(|b| match b {
                Block::Heading { .. } => 3,
                Block::Paragraph { runs, .. } | Block::ListItem { runs, .. } => {
                    let chars = runs.iter().map(|r| r.text.chars().count()).sum::<usize>();
                    1 + (chars / 38)
                }
                Block::Table { rows, .. } => rows.len() * 2 + 1,
                Block::Image { height_px, .. } => ((*height_px / 24.0).ceil() as usize).max(4),
                Block::PageBreak { .. } => 0,
            })
            .sum();
        let by_flow = (weight.saturating_sub(1) / 36) + 1;
        by_flow.max(explicit_breaks + 1)
    }

    pub fn current_page_index(&self) -> usize {
        let target = self.selected_block.unwrap_or(self.paper.caret.block);
        let breaks_before = self
            .document
            .blocks
            .iter()
            .take(target.min(self.document.blocks.len()))
            .filter(|b| matches!(b, Block::PageBreak { .. }))
            .count();
        (breaks_before + 1).min(self.estimated_page_count())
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

    #[allow(dead_code)]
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

    pub fn to_html(&self) -> String {
        fn esc(s: &str) -> String {
            s.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
                .replace('"', "&quot;")
        }
        fn render_runs(runs: &[Run]) -> String {
            let mut out = String::new();
            for r in runs {
                let mut css = String::new();
                if r.bold == Some(true) {
                    css.push_str("font-weight:700;");
                }
                if r.italic == Some(true) {
                    css.push_str("font-style:italic;");
                }
                let mut deco = Vec::new();
                if r.underline == Some(true) {
                    deco.push("underline");
                }
                if r.strike == Some(true) {
                    deco.push("line-through");
                }
                if !deco.is_empty() {
                    css.push_str(&format!("text-decoration:{};", deco.join(" ")));
                }
                if let Some(c) = &r.color {
                    css.push_str(&format!("color:{};", esc(c)));
                }
                if let Some(h) = &r.highlight {
                    css.push_str(&format!("background-color:{};padding:0 2px;border-radius:2px;", esc(h)));
                }
                if let Some(pt) = r.font_size_pt {
                    css.push_str(&format!("font-size:{pt}pt;"));
                }
                if let Some(fam) = &r.font_family {
                    css.push_str(&format!("font-family:'{}',sans-serif;", esc(fam)));
                }
                let text = esc(&r.text).replace('\n', "<br/>");
                if css.is_empty() {
                    out.push_str(&text);
                } else {
                    out.push_str(&format!(r#"<span style="{css}">{text}</span>"#));
                }
            }
            out
        }
        let block_css = |id: &str, align: Option<Align>| -> String {
            let mut css = String::new();
            if let Some(a) = align {
                let v = match a {
                    Align::Left => "left",
                    Align::Center => "center",
                    Align::Right => "right",
                    Align::Justify => "justify",
                };
                css.push_str(&format!("text-align:{v};"));
            }
            if let Some(st) = self.document.block_styles.get(id) {
                if let Some(ls) = st.line_spacing {
                    css.push_str(&format!("line-height:{ls};"));
                }
                if let Some(fl) = st.first_line_indent_chars {
                    css.push_str(&format!("text-indent:{fl}em;"));
                }
                if let Some(lvl) = st.indent_level.filter(|l| *l > 0) {
                    css.push_str(&format!("margin-left:{}em;", lvl * 2));
                }
            }
            css
        };

        let mut body = String::new();
        if let Some(hdr) = self.document.page.header_text.as_deref().filter(|s| !s.trim().is_empty()) {
            body.push_str(&format!(r#"<header class="doc-header">{}</header>"#, esc(hdr)));
        }
        for b in &self.document.blocks {
            match b {
                Block::Heading { id, level, align, runs } => {
                    let lv = (*level).clamp(1, 3);
                    let css = block_css(id, Some(*align));
                    body.push_str(&format!(r#"<h{lv} style="{css}">{}</h{lv}>"#, render_runs(runs)));
                }
                Block::Paragraph { id, align, runs } => {
                    let css = block_css(id, Some(*align));
                    body.push_str(&format!(r#"<p style="{css}">{}</p>"#, render_runs(runs)));
                }
                Block::ListItem { id, ordered, level, runs } => {
                    let mut css = block_css(id, None);
                    css.push_str(&format!("margin-left:{}em;", (*level as usize + 1) * 2));
                    let marker = if *ordered { "1. " } else { "• " };
                    body.push_str(&format!(r#"<p style="{css}">{marker}{}</p>"#, render_runs(runs)));
                }
                Block::Table { rows, .. } => {
                    body.push_str("<table>");
                    for (ri, r) in rows.iter().enumerate() {
                        body.push_str("<tr>");
                        let tag = if ri == 0 { "th" } else { "td" };
                        for c in &r.cells {
                            let content: String = c
                                .blocks
                                .iter()
                                .filter_map(|cb| cb.runs().map(render_runs))
                                .collect::<Vec<_>>()
                                .join("<br/>");
                            body.push_str(&format!("<{tag}>{content}</{tag}>"));
                        }
                        body.push_str("</tr>");
                    }
                    body.push_str("</table>");
                }
                Block::Image { media_id, width_px, alt, .. } => {
                    if let Some(m) = self.document.media.get(media_id) {
                        body.push_str(&format!(
                            r#"<figure><img src="data:{};base64,{}" style="max-width:100%;width:{width_px}px;" alt="{}"/></figure>"#,
                            esc(&m.mime),
                            m.data_base64.trim(),
                            esc(alt)
                        ));
                    }
                }
                Block::PageBreak { .. } => {
                    body.push_str(r#"<div class="page-break"></div>"#);
                }
            }
        }
        if let Some(ftr) = self.document.page.footer_text.as_deref().filter(|s| !s.trim().is_empty()) {
            body.push_str(&format!(r#"<footer class="doc-footer">{}</footer>"#, esc(ftr)));
        }
        let p = &self.document.page;
        format!(
            r#"<!DOCTYPE html>
<html lang="zh-CN">
<head>
<meta charset="utf-8"/>
<title>{}</title>
<style>
  @page {{ size: {}mm {}mm; margin: {}mm {}mm {}mm {}mm; }}
  body {{ font-family: "Microsoft YaHei", "PingFang SC", sans-serif; color: #1f2937; background: #f3f4f6; margin: 0; padding: 24px; }}
  .sheet {{ max-width: {}mm; min-height: {}mm; margin: 0 auto; background: #fff; padding: {}mm {}mm {}mm {}mm; box-shadow: 0 2px 12px rgba(0,0,0,.08); box-sizing: border-box; }}
  table {{ width: 100%; border-collapse: collapse; margin: 12px 0; }}
  th, td {{ border: 1px solid #d1d5db; padding: 6px 10px; text-align: left; }}
  th {{ background: #f9fafb; }}
  figure {{ text-align: center; margin: 12px 0; }}
  .doc-header {{ font-size: 10pt; color: #6b7280; border-bottom: 1px solid #e5e7eb; padding-bottom: 6px; margin-bottom: 16px; }}
  .doc-footer {{ font-size: 10pt; color: #6b7280; border-top: 1px solid #e5e7eb; padding-top: 6px; margin-top: 24px; text-align: center; }}
  .page-break {{ page-break-after: always; border-top: 1px dashed #d1d5db; margin: 20px 0; }}
  @media print {{ body {{ background: #fff; padding: 0; }} .sheet {{ box-shadow: none; max-width: none; padding: 0; }} .page-break {{ border: none; margin: 0; }} }}
</style>
</head>
<body><article class="sheet">{body}</article></body>
</html>"#,
            esc(&self.document.title),
            p.width_mm, p.height_mm,
            p.margins_mm.top, p.margins_mm.right, p.margins_mm.bottom, p.margins_mm.left,
            p.width_mm, p.height_mm,
            p.margins_mm.top, p.margins_mm.right, p.margins_mm.bottom, p.margins_mm.left,
        )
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
        WordTemplate::Blank => vec![Block::Paragraph {
            id: nid("p"),
            align: Align::Left,
            runs: Vec::new(),
        }],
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
        block_styles: BTreeMap::new(),
        preserved_package_base64: None,
    }
}

/// Cross-platform relative path normalizer for newly created `.docx` documents.
pub fn normalize_new_word_relpath(raw: &str) -> Result<String, String> {
    super::normalize_new_studio_relpath(
        raw,
        &[".docx"],
        ".docx",
        "请输入文档名称（例如 docs/方案.docx）",
        false,
    )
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
        st.load_document(None, template_document(WordTemplate::TechSpec, "技术方案"));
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
