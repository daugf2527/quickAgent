use iced::widget::text_editor;

pub mod package;

pub use package::{
    PptAlign, PptDeck, PptShape, PptSlide, PptVisual, normalize_new_ppt_relpath,
    strip_verbatim_path,
};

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
    OpenFile(String),
    Loaded(Result<LoadedPptPayload, String>),
    LoadDemo,
    NewPathChanged(String),
    CreateNew(PptTemplate),
    Save,
    Saved(Result<String, String>),
    RevealInFolder,
    SelectSlide(usize),
    PrevSlide,
    NextSlide,
    AddSlide,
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
    AddOvalBadge,
    DeleteSelectedShape,
    ToggleBold,
    ToggleBullets,
    SetAlign(PptAlign),
    SetFontSize(f32),
    SetTextColor(u32),
    SetFillColor(Option<u32>),
    SetSlideBackground(u32),
    NudgeShape { dx: f32, dy: f32 },
    ResizeShape { dw: f32, dh: f32 },
    NotesAction(text_editor::Action),
    SetZoom(u16),
    TogglePresent,
    Undo,
    Redo,
}

#[derive(Debug, Clone)]
struct PptSnapshot {
    slides: Vec<PptSlide>,
    current_slide: usize,
    selected_shape: Option<usize>,
}

#[derive(Debug)]
pub struct PptStudioState {
    pub files: Vec<PptFileEntry>,
    pub filter: String,
    pub left_tab: PptLeftTab,
    pub show_left_panel: bool,
    pub show_inspector: bool,
    pub inspector_tab: PptInspectorTab,
    pub show_notes: bool,
    pub presenting: bool,
    pub zoom_pct: u16,
    pub current_path: Option<String>,
    pub new_file_path: String,
    pub deck: PptDeck,
    pub current_slide: usize,
    pub selected_shape: Option<usize>,
    pub editing_shape: Option<usize>,
    pub shape_editor: text_editor::Content,
    pub notes_editor: text_editor::Content,
    pub dirty: bool,
    pub loading: bool,
    pub saving: bool,
    pub notice: Option<String>,
    pub error: Option<String>,
    undo_stack: Vec<PptSnapshot>,
    redo_stack: Vec<PptSnapshot>,
}

impl Default for PptStudioState {
    fn default() -> Self {
        let deck = PptDeck::demo();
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
            show_notes: false,
            presenting: false,
            zoom_pct: 100,
            current_path: None,
            new_file_path: "decks/untitled.pptx".to_string(),
            deck,
            current_slide: 0,
            selected_shape: Some(1),
            editing_shape: None,
            shape_editor,
            notes_editor,
            dirty: false,
            loading: false,
            saving: false,
            notice: None,
            error: None,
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
        });
        self.deck.slides = prev.slides;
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
        });
        self.deck.slides = next.slides;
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
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.sync_editors_from_selection();
    }

    pub fn sync_editors_from_selection(&mut self) {
        let notes = self
            .active_slide()
            .map(|s| s.notes.as_str())
            .unwrap_or_default()
            .to_string();
        self.notes_editor = text_editor::Content::with_text(&notes);
        let shape_text = self
            .selected_shape()
            .map(|s| s.text.as_str())
            .unwrap_or_default()
            .to_string();
        self.shape_editor = text_editor::Content::with_text(&shape_text);
    }

    pub fn sync_shape_editor_only(&mut self) {
        let shape_text = self
            .selected_shape()
            .map(|s| s.text.as_str())
            .unwrap_or_default()
            .to_string();
        self.shape_editor = text_editor::Content::with_text(&shape_text);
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
