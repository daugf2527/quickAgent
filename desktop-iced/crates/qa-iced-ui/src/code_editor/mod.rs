//! Custom Iced 0.14 GPU-accelerated VS Code-grade `CodeEditor` widget powered by `qa-editor-core`.
//! Supports virtualized viewport rendering (60fps on 100k+ line files), multi-cursor,
//! code folding gutter chevrons & badges, find match highlights, bracket matching,
//! indent guides, exact-column LSP squiggles, Git gutter diff bars, and Over-the-spot IME.

mod draw;
mod input;

use crate::preview_syntax;
use crate::theme::Palette;
use crate::views::mono_font;
use iced::advanced::layout::{Layout, Limits, Node};
use iced::advanced::text::{self as adv_text, Paragraph as _};
use iced::advanced::widget::{Operation, Tree, Widget, tree};
use iced::advanced::{Clipboard, Shell, renderer};
use iced::{Color, Element, Event, Font, Length, Pixels, Point, Rectangle, Renderer, Size, Theme, mouse};
use iced_highlighter::Highlighter;
pub use qa_editor_core::CodeEditorAction;
use qa_editor_core::{CodeDocument, SearchMatch};
use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::time::Instant;

pub type NativeParagraph = <Renderer as adv_text::Renderer>::Paragraph;

pub const LINE_HEIGHT: f32 = 19.5;
pub const TOP_INSET: f32 = 6.0;
pub const CODE_LEFT_PAD: f32 = 10.0;
pub const FOLD_COL_W: f32 = 16.0;
pub const GIT_BAR_W: f32 = 3.0;
pub const SCROLLBAR_W: f32 = 10.0;

pub fn gutter_width(total_lines: usize) -> f32 {
    let digits = (total_lines.max(99).ilog10() + 1) as f32;
    GIT_BAR_W + 14.0 + digits * 7.5 + FOLD_COL_W + 4.0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitLineKind {
    Added,
    Modified,
    Deleted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditorDiagSpan {
    /// 1-based line number.
    pub line: usize,
    /// 0-based inclusive start char column.
    pub start_col: usize,
    /// 0-based exclusive end char column.
    pub end_col: usize,
    /// 1 = Error, 2 = Warning, 3 = Info, 4 = Hint.
    pub severity: u8,
}

pub struct CodeEditor<'a, M> {
    pub doc: &'a CodeDocument,
    pub path: &'a str,
    pub font_size: f32,
    pub editable: bool,
    pub focused: bool,
    pub is_dark: bool,
    pub palette: Palette,
    pub marked_lines: Option<(usize, usize)>,
    pub find_matches: &'a [SearchMatch],
    pub find_current: usize,
    pub diagnostics: Vec<EditorDiagSpan>,
    pub git_marks: Vec<(usize, GitLineKind)>,
    pub on_action: Box<dyn Fn(CodeEditorAction) -> M + 'a>,
}

impl<'a, M: 'a> CodeEditor<'a, M> {
    pub fn new(
        doc: &'a CodeDocument,
        path: &'a str,
        palette: Palette,
        is_dark: bool,
        on_action: impl Fn(CodeEditorAction) -> M + 'a,
    ) -> Self {
        Self {
            doc,
            path,
            font_size: 13.0,
            editable: true,
            focused: false,
            is_dark,
            palette,
            marked_lines: None,
            find_matches: &[],
            find_current: 0,
            diagnostics: Vec::new(),
            git_marks: Vec::new(),
            on_action: Box::new(on_action),
        }
    }

    pub fn font_size(mut self, sz: f32) -> Self {
        self.font_size = sz.clamp(10.0, 22.0);
        self
    }

    pub fn editable(mut self, editable: bool) -> Self {
        self.editable = editable;
        self
    }

    pub fn focused(mut self, focused: bool) -> Self {
        self.focused = focused;
        self
    }

    pub fn marked_lines(mut self, marked: Option<(usize, usize)>) -> Self {
        self.marked_lines = marked;
        self
    }

    pub fn find_matches(mut self, matches: &'a [SearchMatch], current: usize) -> Self {
        self.find_matches = matches;
        self.find_current = current;
        self
    }

    pub fn diagnostics_owned(mut self, diags: Vec<EditorDiagSpan>) -> Self {
        self.diagnostics = diags;
        self
    }

    pub fn git_marks_owned(mut self, marks: Vec<(usize, GitLineKind)>) -> Self {
        self.git_marks = marks;
        self
    }

    pub fn into_element(self) -> Element<'a, M> {
        Element::new(self)
    }
}

pub(super) struct CachedSyntax {
    pub path: String,
    pub dark: bool,
    pub doc_version: u64,
    pub highlighter: Option<Highlighter>,
    pub highlighted_lines: Vec<Vec<(Range<usize>, Color)>>,
}

impl Default for CachedSyntax {
    fn default() -> Self {
        Self {
            path: String::new(),
            dark: false,
            doc_version: u64::MAX,
            highlighter: None,
            highlighted_lines: Vec::new(),
        }
    }
}

impl CachedSyntax {
    pub fn ensure_up_to(&mut self, doc: &CodeDocument, path: &str, dark: bool, target_line_excl: usize) {
        let ver = doc.version();
        if self.doc_version != ver || self.path != path || self.dark != dark {
            self.path = path.to_owned();
            self.dark = dark;
            self.doc_version = ver;
            self.highlighted_lines.clear();
            let settings = preview_syntax::settings(path, dark);
            self.highlighter = Some(Highlighter::new(&settings));
        }
        let target = target_line_excl.min(doc.line_count());
        let Some(hl) = self.highlighter.as_mut() else {
            return;
        };
        use iced::advanced::text::highlighter::Highlighter as _;
        while self.highlighted_lines.len() < target {
            let line_idx = self.highlighted_lines.len();
            let line_str = doc.line(line_idx).unwrap_or("");
            let spans: Vec<(Range<usize>, Color)> = hl
                .highlight_line(line_str)
                .filter_map(|(r, h)| Some((r, h.color()?)))
                .collect();
            self.highlighted_lines.push(spans);
        }
    }
}

#[derive(Default)]
pub(super) struct EditorRenderCache {
    pub syntax: CachedSyntax,
    pub font_size_key: u32,
    pub char_w: f32,
    pub cjk_w: f32,
    pub line_paragraphs: HashMap<(usize, u64, u32, bool, usize), NativeParagraph>,
}

impl EditorRenderCache {
    pub fn ensure_metrics(&mut self, font_size: f32) -> (f32, f32) {
        let key = (font_size * 100.0).round() as u32;
        if self.font_size_key != key || self.char_w <= 0.1 {
            let ascii_p = NativeParagraph::with_text(adv_text::Text {
                content: "MMMMMMMMMM",
                bounds: Size::new(f32::INFINITY, LINE_HEIGHT),
                size: Pixels(font_size),
                line_height: adv_text::LineHeight::Absolute(Pixels(LINE_HEIGHT)),
                font: mono_font(),
                align_x: adv_text::Alignment::Left,
                align_y: iced::alignment::Vertical::Top,
                shaping: adv_text::Shaping::Basic,
                wrapping: adv_text::Wrapping::None,
            });
            let cjk_p = NativeParagraph::with_text(adv_text::Text {
                content: "中中中中中",
                bounds: Size::new(f32::INFINITY, LINE_HEIGHT),
                size: Pixels(font_size),
                line_height: adv_text::LineHeight::Absolute(Pixels(LINE_HEIGHT)),
                font: mono_font(),
                align_x: adv_text::Alignment::Left,
                align_y: iced::alignment::Vertical::Top,
                shaping: adv_text::Shaping::Advanced,
                wrapping: adv_text::Wrapping::None,
            });
            let cw = (ascii_p.min_width() / 10.0).max(font_size * 0.55);
            let cjw = (cjk_p.min_width() / 5.0).max(cw * 1.8);
            self.char_w = cw;
            self.cjk_w = cjw;
            self.font_size_key = key;
            self.line_paragraphs.clear();
        }
        (self.char_w, self.cjk_w)
    }
}

pub(super) struct WidgetState {
    pub is_focused: bool,
    pub dragging: bool,
    pub dragging_vscroll: bool,
    pub vscroll_grab_offset: f32,
    pub modifiers: iced::keyboard::Modifiers,
    pub last_click_at: Option<Instant>,
    pub last_click_pos: Option<Point>,
    pub click_streak: u8,
    pub preedit: Option<iced::advanced::input_method::Preedit>,
    pub hovered_gutter_line: Option<usize>,
    pub last_bounds: Rectangle,
    pub cache: RefCell<EditorRenderCache>,
}

impl Default for WidgetState {
    fn default() -> Self {
        Self {
            is_focused: false,
            dragging: false,
            dragging_vscroll: false,
            vscroll_grab_offset: 0.0,
            modifiers: iced::keyboard::Modifiers::default(),
            last_click_at: None,
            last_click_pos: None,
            click_streak: 0,
            preedit: None,
            hovered_gutter_line: None,
            last_bounds: Rectangle::default(),
            cache: RefCell::new(EditorRenderCache::default()),
        }
    }
}

/// Compute horizontal pixel x-offset for `char_col` within `line` using exact measured glyph widths.
pub(super) fn char_col_to_x(line: &str, char_col: usize, tab_size: usize, char_w: f32, cjk_w: f32) -> f32 {
    let tab = tab_size.max(1);
    let mut vis_cells = 0usize;
    let mut x = 0.0f32;
    for (i, ch) in line.chars().enumerate() {
        if i >= char_col {
            break;
        }
        if ch == '\t' {
            let advance = tab - (vis_cells % tab);
            vis_cells += advance;
            x += advance as f32 * char_w;
        } else if !ch.is_ascii() {
            vis_cells += 2;
            x += cjk_w;
        } else {
            vis_cells += 1;
            x += char_w;
        }
    }
    x
}

/// Inverse of `char_col_to_x`: maps pixel x-offset relative to text origin to nearest char column.
pub(super) fn x_to_char_col(line: &str, target_x: f32, tab_size: usize, char_w: f32, cjk_w: f32) -> usize {
    if target_x <= 0.0 {
        return 0;
    }
    let tab = tab_size.max(1);
    let mut vis_cells = 0usize;
    let mut x = 0.0f32;
    for (i, ch) in line.chars().enumerate() {
        let w = if ch == '\t' {
            let advance = tab - (vis_cells % tab);
            vis_cells += advance;
            advance as f32 * char_w
        } else if !ch.is_ascii() {
            vis_cells += 2;
            cjk_w
        } else {
            vis_cells += 1;
            char_w
        };
        if target_x < x + w * 0.5 {
            return i;
        }
        x += w;
    }
    line.chars().count()
}

/// Expand tabs to spaces while keeping a 1:1 mapping for syntax highlight byte ranges.
pub(super) fn expand_tabs_with_spans<'a>(
    line: &'a str,
    raw_spans: &[(Range<usize>, Color)],
    tab_size: usize,
    default_fg: Color,
    font: Font,
) -> (String, Vec<(Range<usize>, Color)>) {
    let _ = (default_fg, font);
    if !line.contains('\t') {
        return (line.to_owned(), raw_spans.to_vec());
    }
    let tab = tab_size.max(1);
    let mut expanded = String::with_capacity(line.len() + 16);
    let mut byte_map = vec![0usize; line.len() + 1];
    let mut vis = 0usize;
    for (orig_b, ch) in line.char_indices() {
        byte_map[orig_b] = expanded.len();
        if ch == '\t' {
            let spaces = tab - (vis % tab);
            for _ in 0..spaces {
                expanded.push(' ');
            }
            vis += spaces;
        } else {
            expanded.push(ch);
            vis += if ch.is_ascii() { 1 } else { 2 };
        }
    }
    byte_map[line.len()] = expanded.len();

    let mut mapped = Vec::with_capacity(raw_spans.len());
    for (r, color) in raw_spans {
        let s = byte_map.get(r.start).copied().unwrap_or(expanded.len());
        let e = byte_map.get(r.end).copied().unwrap_or(expanded.len());
        if s < e && e <= expanded.len() {
            mapped.push((s..e, *color));
        }
    }
    (expanded, mapped)
}

impl<M> Widget<M, Theme, Renderer> for CodeEditor<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<WidgetState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(WidgetState::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, tree: &mut Tree, _renderer: &Renderer, limits: &Limits) -> Node {
        let state = tree.state.downcast_mut::<WidgetState>();
        let _ = state.cache.borrow_mut().ensure_metrics(self.font_size);
        let size = limits.resolve(Length::Fill, Length::Fill, Size::new(400.0, 300.0));
        Node::new(size)
    }

    fn operate(
        &mut self,
        _tree: &mut Tree,
        _layout: Layout<'_>,
        _renderer: &Renderer,
        _op: &mut dyn Operation,
    ) {
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        _viewport: &Rectangle,
    ) {
        input::handle_update(self, tree, event, layout, cursor, clipboard, shell);
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        let bounds = layout.bounds();
        let Some(pos) = cursor.position_in(bounds) else {
            return mouse::Interaction::None;
        };
        let state = tree.state.downcast_ref::<WidgetState>();
        if state.dragging_vscroll || pos.x >= bounds.width - SCROLLBAR_W - 2.0 {
            return mouse::Interaction::Pointer;
        }
        let gutter = gutter_width(self.doc.line_count());
        if pos.x < gutter {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::Text
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        draw::render(self, tree, renderer, layout, cursor, viewport);
    }
}
