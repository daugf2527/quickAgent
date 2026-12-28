use iced::widget::text_editor;

pub use rust_pptx::{
    AlignOnSlide, PptAlign, PptDeck, PptLayout, PptShape, PptSlide, PptTheme, PptVAlign, PptVisual,
    ZOrderOp, normalize_new_ppt_relpath, ops, strip_verbatim_path,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PptRibbonTab {
    #[default]
    Home,
    Insert,
    Design,
    SlideShow,
}

impl PptRibbonTab {
    pub const ALL: [Self; 4] = [Self::Home, Self::Insert, Self::Design, Self::SlideShow];

    pub fn label(self) -> &'static str {
        match self {
            Self::Home => "开始",
            Self::Insert => "插入",
            Self::Design => "设计",
            Self::SlideShow => "放映",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PptContextMenu {
    pub shape_index: Option<usize>,
    pub x: f32,
    pub y: f32,
    pub stage_w: f32,
    pub stage_h: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PptLeftTab {
    #[default]
    Slides,
    Files,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PptInspectorTab {
    #[default]
    Element,
    Slide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PptViewMode {
    #[default]
    Stage,
    Grid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PptTemplate {
    Blank,
    QuarterlyReview,
    ProductLaunch,
}

impl PptTemplate {
    pub fn label(self) -> &'static str {
        match self {
            Self::Blank => "空白模板",
            Self::QuarterlyReview => "季度复盘",
            Self::ProductLaunch => "产品发布",
        }
    }
}

#[derive(Debug, Clone)]
pub struct PptFileEntry {
    pub name: String,
    pub rel_path: String,
    pub abs_path: String,
}

#[derive(Debug, Clone)]
pub struct LoadedPptPayload {
    pub path: Option<String>,
    pub deck: PptDeck,
}

#[derive(Debug, Clone)]
pub enum PptMessage {
    Enter(Option<String>),
    BackToHub,
    RefreshFiles,
    FilesScanned(Vec<PptFileEntry>),
    FilterChanged(String),
    SelectLeftTab(PptLeftTab),
    ToggleLeftPanel,
    ToggleInspector,
    SelectInspectorTab(PptInspectorTab),
    ToggleNotesDrawer,
    SetViewMode(PptViewMode),
    OpenFile(String),
    Loaded(Result<LoadedPptPayload, String>),
    LoadDemo,
    NewPathChanged(String),
    CreateNew(PptTemplate),
    Save,
    Saved(Result<String, String>),
    ExportMarkdown,
    ExportHtml,
    RevealInFolder,
    SelectSlide(usize),
    PrevSlide,
    NextSlide,
    AddSlide,
    AddSlideWithLayout(PptLayout),
    DuplicateSlide,
    MoveSlideUp,
    MoveSlideDown,
    DeleteSlide,
    CanvasSelection(Option<usize>),
    TransformShape {
        index: usize,
        xywh: [f32; 4],
        begin: bool,
    },
    StartEditText(Option<usize>),
    FinishEditText,
    ShapeTextAction(text_editor::Action),
    AddTextBox,
    AddCardBlock,
    AddRoundCard,
    AddOvalBadge,
    AddArrowBadge,
    AddDividerLine,
    AddTable,
    PickInsertImage,
    ImagesPicked(Vec<String>),
    DuplicateSelectedShape,
    DeleteSelectedShape,
    ToggleBold,
    ToggleItalic,
    ToggleUnderline,
    ToggleBullets,
    SetAlign(PptAlign),
    SetVAlign(PptVAlign),
    SetFontSize(f32),
    SetTextColor(u32),
    SetFillColor(Option<u32>),
    SetStrokeColor(Option<u32>),
    ReorderShape(ZOrderOp),
    AlignShape(AlignOnSlide),
    SelectTableCell(usize, usize),
    TableCellDraftChanged(String),
    TableAddRow,
    TableAddCol,
    TableDeleteRow,
    TableHeaderFill(u32),
    SetSlideBackground(u32),
    ApplyTheme(PptTheme),
    FooterTextChanged(String),
    ToggleSlideNumbers,
    ApplyFooterNumbers,
    ToggleFindBar,
    FindQueryChanged(String),
    ReplaceQueryChanged(String),
    RunFind,
    FindStep(isize),
    ReplaceAll,
    NudgeShape { dx: f32, dy: f32 },
    ResizeShape { dw: f32, dh: f32 },
    NotesAction(text_editor::Action),
    SetZoom(u16),
    AdjustZoomDelta(i16),
    ToggleGuides,
    ToggleFormatPainter,
    DistributeShapesH,
    DistributeShapesV,
    StartPresentFromFirst,
    TogglePresent,
    TogglePresentNotes,
    SetRibbonTab(PptRibbonTab),
    OpenContextMenu(PptContextMenu),
    HideContextMenu,
    StepFontSize(i8),
    TriggerAiPolish(&'static str),
    DismissNotice,
    Undo,
    Redo,
    ActionPoll(Result<serde_json::Value, String>),
    AiSyncedReload {
        payload: LoadedPptPayload,
        slide: Option<usize>,
        shape_index: Option<usize>,
        view_mode: Option<PptViewMode>,
        show_notes: Option<bool>,
        presenting: Option<bool>,
        tool: String,
        message: Option<String>,
    },
}

#[derive(Debug, Clone)]
pub struct PptFormatStyle {
    pub size: f32,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub bullets: bool,
    pub align: PptAlign,
    pub valign: PptVAlign,
    pub color: u32,
    pub fill: Option<u32>,
    pub stroke: Option<u32>,
}

#[derive(Debug, Clone)]
struct PptSnapshot {
    slides: Vec<PptSlide>,
    current_slide: usize,
    selected_shape: Option<usize>,
    footer_text: String,
    show_slide_numbers: bool,
}

#[derive(Debug)]
pub struct PptStudioState {
    pub files: Vec<PptFileEntry>,
    pub filter: String,
    pub left_tab: PptLeftTab,
    pub show_left_panel: bool,
    pub show_inspector: bool,
    pub inspector_tab: PptInspectorTab,
    pub view_mode: PptViewMode,
    pub show_notes: bool,
    pub presenting: bool,
    pub present_show_notes: bool,
    pub zoom_pct: u16,
    pub show_guides: bool,
    pub format_painter: Option<PptFormatStyle>,
    pub current_path: Option<String>,
    pub new_file_path: String,
    pub deck: PptDeck,
    pub current_slide: usize,
    pub selected_shape: Option<usize>,
    pub editing_shape: Option<usize>,
    pub selected_table_cell: Option<(usize, usize)>,
    pub table_cell_draft: String,
    pub shape_editor: text_editor::Content,
    pub notes_editor: text_editor::Content,
    pub footer_draft: String,
    pub find_open: bool,
    pub find_query: String,
    pub replace_query: String,
    pub find_hits: Vec<ops::PptSearchHit>,
    pub find_active_index: usize,
    pub dirty: bool,
    pub loading: bool,
    pub saving: bool,
    pub notice: Option<String>,
    pub error: Option<String>,
    pub action_seq: u64,
    pub action_polling: bool,
    pub ribbon_tab: PptRibbonTab,
    pub context_menu: Option<PptContextMenu>,
    undo_stack: Vec<PptSnapshot>,
    redo_stack: Vec<PptSnapshot>,
}

impl Default for PptStudioState {
    fn default() -> Self {
        let deck = PptDeck::demo();
        let footer_draft = deck.footer_text.clone();
        let notes_editor = text_editor::Content::with_text(
            deck.slides
                .first()
                .map(|s| s.notes.as_str())
                .unwrap_or_default(),
        );
        let shape_editor = text_editor::Content::with_text(
            deck.slides
                .first()
                .and_then(|s| s.shapes.get(1))
                .map(|s| s.text.as_str())
                .unwrap_or_default(),
        );
        Self {
            files: Vec::new(),
            filter: String::new(),
            left_tab: PptLeftTab::Slides,
            show_left_panel: true,
            show_inspector: true,
            inspector_tab: PptInspectorTab::Element,
            view_mode: PptViewMode::Stage,
            show_notes: false,
            presenting: false,
            present_show_notes: false,
            zoom_pct: 100,
            show_guides: false,
            format_painter: None,
            current_path: None,
            new_file_path: "decks/untitled.pptx".to_string(),
            deck,
            current_slide: 0,
            selected_shape: Some(1),
            editing_shape: None,
            selected_table_cell: None,
            table_cell_draft: String::new(),
            shape_editor,
            notes_editor,
            footer_draft,
            find_open: false,
            find_query: String::new(),
            replace_query: String::new(),
            find_hits: Vec::new(),
            find_active_index: 0,
            dirty: false,
            loading: false,
            saving: false,
            notice: None,
            error: None,
            action_seq: 0,
            action_polling: false,
            ribbon_tab: PptRibbonTab::Home,
            context_menu: None,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }
}

pub const PPT_FONT_SIZES: &[u16] = &[12, 14, 16, 18, 20, 24, 28, 32, 40, 48, 56];

pub const PPT_INK_SWATCHES: &[(&str, u32)] = &[
    ("墨蓝", 0x172f47),
    ("翠绿", 0x087164),
    ("灰蓝", 0x415967),
    ("琥珀", 0xb45309),
    ("纯白", 0xffffff),
];

pub const PPT_FILL_SWATCHES: &[(&str, Option<u32>)] = &[
    ("无", None),
    ("薄荷", Some(0xe0f2ec)),
    ("晴蓝", Some(0xe6eef8)),
    ("暖沙", Some(0xf5ede0)),
    ("深翠", Some(0x0d7a66)),
    ("深墨", Some(0x102520)),
];

pub const PPT_STROKE_SWATCHES: &[(&str, Option<u32>)] = &[
    ("无", None),
    ("浅灰", Some(0xcbd5e1)),
    ("青绿", Some(0x087164)),
    ("钴蓝", Some(0x2563eb)),
    ("琥珀", Some(0xd97706)),
    ("墨黑", Some(0x172f47)),
];

pub const PPT_BG_SWATCHES: &[(&str, u32)] = &[
    ("宣白", 0xffffff),
    ("青纸", 0xf8fcfa),
    ("暖纸", 0xfbf8f1),
    ("云灰", 0xf1f5f9),
    ("深林", 0x102520),
    ("夜墨", 0x0f172a),
];

impl PptStudioState {
    pub fn display_title(&self) -> String {
        if let Some(path) = self.current_path.as_deref() {
            std::path::Path::new(path)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(path)
                .to_string()
        } else {
            self.active_slide()
                .map(|s| s.title().to_string())
                .unwrap_or_else(|| "示例演示文稿".to_string())
        }
    }

    pub fn active_slide(&self) -> Option<&PptSlide> {
        self.deck.slides.get(self.current_slide)
    }

    pub fn active_slide_mut(&mut self) -> Option<&mut PptSlide> {
        self.deck.slides.get_mut(self.current_slide)
    }

    pub fn selected_shape(&self) -> Option<&PptShape> {
        let idx = self.selected_shape?;
        self.active_slide()?.shapes.get(idx)
    }

    pub fn selected_shape_mut(&mut self) -> Option<&mut PptShape> {
        let idx = self.selected_shape?;
        self.deck.slides.get_mut(self.current_slide)?.shapes.get_mut(idx)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn push_undo(&mut self) {
        self.undo_stack.push(PptSnapshot {
            slides: self.deck.slides.clone(),
            current_slide: self.current_slide,
            selected_shape: self.selected_shape,
            footer_text: self.deck.footer_text.clone(),
            show_slide_numbers: self.deck.show_slide_numbers,
        });
        if self.undo_stack.len() > 30 {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    pub fn undo(&mut self) -> bool {
        let Some(prev) = self.undo_stack.pop() else {
            return false;
        };
        self.redo_stack.push(PptSnapshot {
            slides: self.deck.slides.clone(),
            current_slide: self.current_slide,
            selected_shape: self.selected_shape,
            footer_text: self.deck.footer_text.clone(),
            show_slide_numbers: self.deck.show_slide_numbers,
        });
        self.deck.slides = prev.slides;
        self.deck.footer_text = prev.footer_text;
        self.deck.show_slide_numbers = prev.show_slide_numbers;
        self.footer_draft = self.deck.footer_text.clone();
        self.current_slide = prev.current_slide.min(self.deck.slides.len().saturating_sub(1));
        self.selected_shape = prev.selected_shape;
        self.editing_shape = None;
        self.sync_editors_from_selection();
        self.dirty = true;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo_stack.pop() else {
            return false;
        };
        self.undo_stack.push(PptSnapshot {
            slides: self.deck.slides.clone(),
            current_slide: self.current_slide,
            selected_shape: self.selected_shape,
            footer_text: self.deck.footer_text.clone(),
            show_slide_numbers: self.deck.show_slide_numbers,
        });
        self.deck.slides = next.slides;
        self.deck.footer_text = next.footer_text;
        self.deck.show_slide_numbers = next.show_slide_numbers;
        self.footer_draft = self.deck.footer_text.clone();
        self.current_slide = next.current_slide.min(self.deck.slides.len().saturating_sub(1));
        self.selected_shape = next.selected_shape;
        self.editing_shape = None;
        self.sync_editors_from_selection();
        self.dirty = true;
        true
    }

    pub fn apply_loaded(&mut self, payload: LoadedPptPayload, dirty: bool) {
        self.current_path = payload.path;
        self.deck = payload.deck;
        self.footer_draft = self.deck.footer_text.clone();
        self.current_slide = 0;
        self.selected_shape = self
            .deck
            .slides
            .first()
            .and_then(|s| s.title_index().or_else(|| (!s.shapes.is_empty()).then_some(0)));
        self.editing_shape = None;
        self.dirty = dirty;
        self.loading = false;
        self.saving = false;
        self.error = None;
        self.find_hits.clear();
        self.find_active_index = 0;
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.sync_editors_from_selection();
    }

    pub fn apply_ai_synced_deck(&mut self, payload: LoadedPptPayload, tool: &str) {
        let same_file = self.current_path.as_deref().is_some_and(|cur| {
            payload.path.as_deref().is_some_and(|next| {
                let a = cur.replace('\\', "/");
                let b = next.replace('\\', "/");
                if cfg!(windows) {
                    a.eq_ignore_ascii_case(&b)
                } else {
                    a == b
                }
            })
        });
        if same_file {
            let had_local_dirty = self.dirty;
            self.push_undo();
            let prev_slide = self.current_slide;
            self.current_path = payload.path;
            self.deck = payload.deck;
            self.footer_draft = self.deck.footer_text.clone();
            self.current_slide = prev_slide.min(self.deck.slides.len().saturating_sub(1));
            self.selected_shape = self.selected_shape.filter(|&i| {
                self.deck
                    .slides
                    .get(self.current_slide)
                    .is_some_and(|s| i < s.shapes.len())
            });
            self.editing_shape = None;
            self.dirty = had_local_dirty;
            self.loading = false;
            self.error = None;
            self.sync_editors_from_selection();
            if had_local_dirty {
                self.notice = Some(format!(
                    "⚠ 检测到本地有未保存修改：AI 已更新演示文稿（{tool}），原草稿已备份至撤销栈（按 Ctrl+Z 可立即恢复）"
                ));
            } else if !tool.is_empty() {
                self.notice = Some(format!("AI 已实时更新演示文稿（{tool}）· 可 Ctrl+Z 撤销"));
            }
        } else {
            self.apply_loaded(payload, false);
            if !tool.is_empty() {
                self.notice = Some(format!("AI 已打开并更新演示文稿（{tool}）"));
            }
        }
    }

    pub fn sync_editors_from_selection(&mut self) {
        let notes = self
            .active_slide()
            .map(|s| s.notes.as_str())
            .unwrap_or_default()
            .to_string();
        self.notes_editor = text_editor::Content::with_text(&notes);
        self.sync_shape_editor_only();
    }

    pub fn sync_shape_editor_only(&mut self) {
        let shape_text = self
            .selected_shape()
            .map(|s| s.text.as_str())
            .unwrap_or_default()
            .to_string();
        self.shape_editor = text_editor::Content::with_text(&shape_text);
        let table_info = if let Some(PptVisual::Table { rows, .. }) =
            self.selected_shape().map(|s| &s.visual)
        {
            let (r, c) = self.selected_table_cell.unwrap_or((0, 0));
            let nr = r.min(rows.len().saturating_sub(1));
            let nc = c.min(rows.get(nr).map_or(0, |row| row.len().saturating_sub(1)));
            let draft = rows
                .get(nr)
                .and_then(|row| row.get(nc))
                .cloned()
                .unwrap_or_default();
            Some((nr, nc, draft))
        } else {
            None
        };
        if let Some((nr, nc, draft)) = table_info {
            self.selected_table_cell = Some((nr, nc));
            self.table_cell_draft = draft;
        } else {
            self.selected_table_cell = None;
            self.table_cell_draft.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ppt_state_undo_redo_and_template_loading() {
        let mut st = PptStudioState::default();
        assert_eq!(st.deck.slides.len(), 4);
        let orig_title = st.deck.slides[0].title().to_string();
        st.push_undo();
        if let Some(s) = st.selected_shape_mut() {
            s.text = "修改后的标题".into();
        }
        assert_eq!(st.deck.slides[0].title(), "修改后的标题");
        assert!(st.undo());
        assert_eq!(st.deck.slides[0].title(), orig_title);
        assert!(st.redo());
        assert_eq!(st.deck.slides[0].title(), "修改后的标题");

        // AI live sync pushes undo snapshot when updating same open file
        st.current_path = Some("decks/q3.pptx".into());
        let mut next_deck = st.deck.clone();
        ops::apply_theme(&mut next_deck, PptTheme::MidnightTech, None);
        st.apply_ai_synced_deck(
            LoadedPptPayload {
                path: Some("decks/q3.pptx".into()),
                deck: next_deck,
            },
            "ppt__apply_theme",
        );
        assert_eq!(st.deck.slides[0].background, 0x0f172a);
        assert!(st.can_undo());
        assert!(st.undo());
        assert_eq!(st.deck.slides[0].background, 0xf8fcfa);

        st.apply_loaded(
            LoadedPptPayload {
                path: None,
                deck: PptDeck::product_launch(),
            },
            true,
        );
        assert_eq!(st.deck.slides.len(), 3);
        assert!(!st.can_undo());
    }
}
