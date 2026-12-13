//! A single native rich-text editing surface spanning all document sheets.
use crate::state::{Message, PaperEdit, WordCaret, WordMessage, WordStudioState, block_range};
use crate::theme::{Palette, rgba};
use crate::views::ui_font;
use iced::advanced::graphics::core::{
    input_method,
    mouse::{Click, click},
};
use iced::advanced::{
    Clipboard, Layout, Shell, Widget, clipboard, layout, renderer,
    renderer::Renderer as _,
    text::{self, Paragraph as _, Renderer as _},
    widget::{Operation, Tree, operation::Focusable, tree},
};
use iced::{
    Color, Element, Event, Font, Length, Pixels, Point, Rectangle, Renderer, Size, Theme, Vector,
};
use iced::{alignment, font, keyboard, mouse, window};
use rust_docx::ast::{Align, Block, BlockStyle, Run};
use std::{
    ops::Range,
    time::{Duration, Instant},
};
use unicode_segmentation::UnicodeSegmentation;

pub(super) fn surface_id() -> iced::widget::Id {
    iced::widget::Id::new("word-paper-editor")
}
pub(super) fn scroll_id() -> iced::widget::Id {
    iced::widget::Id::new("word-paper-scroll")
}

pub(super) fn view<'a>(
    wd: &'a WordStudioState,
    palette: Palette,
    objects: Vec<(usize, Element<'a, Message>)>,
) -> Element<'a, Message> {
    Element::new(Paper {
        wd,
        palette,
        objects,
    })
}

struct Paper<'a> {
    wd: &'a WordStudioState,
    palette: Palette,
    objects: Vec<(usize, Element<'a, Message>)>,
}

type Paragraph = <Renderer as text::Renderer>::Paragraph;

struct Shape {
    block: Block,
    block_style: BlockStyle,
    width: f32,
    scale: f32,
    ink: Color,
    paragraph: Paragraph,
    plain: String,
    starts: Vec<usize>,
}

fn resolve_run_font(run: &Run, level: u8) -> Font {
    let base = match run.font_family.as_deref().map(str::trim) {
        Some(f) if f.eq_ignore_ascii_case("Microsoft YaHei") || f.contains("雅黑") => {
            Font::with_name("Microsoft YaHei")
        }
        Some(f) if f.eq_ignore_ascii_case("SimSun") || f.contains("宋体") => {
            Font::with_name("SimSun")
        }
        Some(f) if f.eq_ignore_ascii_case("SimHei") || f.contains("黑体") => {
            Font::with_name("SimHei")
        }
        Some(f) if f.eq_ignore_ascii_case("KaiTi") || f.contains("楷体") => {
            Font::with_name("KaiTi")
        }
        Some(f) if f.eq_ignore_ascii_case("Times New Roman") => {
            Font::with_name("Times New Roman")
        }
        Some(f) if f.eq_ignore_ascii_case("Arial") => Font::with_name("Arial"),
        Some(f)
            if f.to_ascii_lowercase().contains("consolas")
                || f.to_ascii_lowercase().contains("mono")
                || f.to_ascii_lowercase().contains("courier") =>
        {
            crate::views::mono_font()
        }
        _ => ui_font(),
    };
    Font {
        weight: if run.bold.unwrap_or(level > 0) {
            font::Weight::Bold
        } else {
            font::Weight::Normal
        },
        style: if run.italic == Some(true) {
            font::Style::Italic
        } else {
            font::Style::Normal
        },
        ..base
    }
}

impl Shape {
    fn new(block: &Block, block_style: &BlockStyle, width: f32, scale: f32, ink: Color) -> Self {
        let level = if let Block::Heading { level, .. } = block {
            *level
        } else {
            0
        };
        let base = match level {
            1 => 28.,
            2 => 22.,
            3.. => 17.,
            _ => 15.,
        } * scale;
        let runs = block.runs().unwrap_or_default();
        let plain: String = runs.iter().map(|run| run.text.as_str()).collect();
        let mut spans = Vec::<text::Span<'_>>::new();
        for run in runs.iter().filter(|run| !run.text.is_empty()) {
            let font = resolve_run_font(run, level);
            let size = run
                .font_size_pt
                .filter(|pt| pt.is_finite() && *pt > 0.)
                .map_or(base, |pt| ((pt * 4. / 3.) as f32).clamp(7., 132.) * scale);
            spans.push(
                text::Span::new(run.text.as_str())
                    .font(font)
                    .size(Pixels(size))
                    .color(
                        run.color
                            .as_deref()
                            .and_then(super::parse_hex_color)
                            .unwrap_or(ink),
                    ),
            );
        }
        if spans.is_empty() {
            spans.push(text::Span::new("\u{200b}"));
        }
        let spacing = block_style.line_spacing.unwrap_or(1.15);
        let rel_line_height = (((spacing / 1.15) * 1.48) as f32).clamp(1.15, 2.8);
        let paragraph = Paragraph::with_spans(text::Text {
            content: &spans,
            bounds: Size::new(width, f32::INFINITY),
            size: Pixels(base),
            line_height: text::LineHeight::Relative(rel_line_height),
            font: ui_font(),
            align_x: text::Alignment::Left,
            align_y: alignment::Vertical::Top,
            shaping: text::Shaping::Advanced,
            wrapping: text::Wrapping::WordOrGlyph,
        });
        let mut at = 0;
        let starts = paragraph
            .buffer()
            .lines
            .iter()
            .map(|line| {
                let start = at;
                at += line.text().len() + line.ending().as_str().len();
                start
            })
            .collect();
        Self {
            block: block.clone(),
            block_style: block_style.clone(),
            width,
            scale,
            ink,
            paragraph,
            plain,
            starts,
        }
    }
}

#[derive(Clone)]
struct Glyph {
    bytes: Range<usize>,
    x: f32,
    width: f32,
    rtl: bool,
    run: usize,
    size: f32,
}

impl Glyph {
    fn x_at(&self, plain: &str, byte: usize) -> f32 {
        let fragment = &plain[self.bytes.clone()];
        let count = fragment.graphemes(true).count().max(1);
        let before = fragment
            .grapheme_indices(true)
            .take_while(|(at, _)| self.bytes.start + *at < byte)
            .count();
        let fraction = before as f32 / count as f32;
        self.x + self.width * if self.rtl { 1. - fraction } else { fraction }
    }
}

struct Line {
    block: usize,
    bytes: Range<usize>,
    x: f32,
    y: f32,
    top: f32,
    baseline: f32,
    height: f32,
    glyphs: Vec<Glyph>,
    marker: Option<String>,
}

impl Line {
    fn origin(&self, bounds: Rectangle) -> Point {
        Point::new(bounds.x + self.x, bounds.y + self.y)
    }

    fn caret_x(&self, plain: &str, byte: usize) -> f32 {
        self.glyphs
            .iter()
            .find(|g| g.bytes.contains(&byte))
            .or_else(|| self.glyphs.iter().find(|g| g.bytes.end == byte))
            .map_or(0., |g| g.x_at(plain, byte))
    }
}

#[derive(Default)]
struct SurfaceState {
    shapes: Vec<Option<Shape>>,
    lines: Vec<Line>,
    sheets: Vec<Rectangle>,
    margin_top: f32,
    margin_bottom: f32,
    margin_left: f32,
    margin_right: f32,
    last_scale: f32,
    focused: bool,
    window_blurred: bool,
    dragging: bool,
    modifiers: keyboard::Modifiers,
    click: Option<Click>,
    vertical_x: Option<f32>,
    preedit: Option<input_method::Preedit>,
    last_caret: Option<WordCaret>,
    blink_since: Option<Instant>,
    now: Option<Instant>,
    epoch: u64,
}

impl Focusable for SurfaceState {
    fn is_focused(&self) -> bool {
        self.focused
    }
    fn focus(&mut self) {
        self.focused = true;
        self.blink_since = None;
    }
    fn unfocus(&mut self) {
        self.focused = false;
        self.dragging = false;
        self.preedit = None;
    }
}

impl SurfaceState {
    fn line_index(&self, caret: WordCaret) -> Option<usize> {
        self.lines
            .iter()
            .position(|l| l.block == caret.block && l.bytes.contains(&caret.byte))
            .or_else(|| {
                self.lines
                    .iter()
                    .rposition(|l| l.block == caret.block && l.bytes.end == caret.byte)
            })
            .or_else(|| {
                self.lines
                    .iter()
                    .rposition(|l| l.block == caret.block && l.bytes.end < caret.byte)
            })
    }

    fn hit_line(&self, line: &Line, x: f32) -> WordCaret {
        let shape = self.shapes[line.block].as_ref().unwrap();
        let y = line.top + line.height / 2.;
        let byte = shape
            .paragraph
            .buffer()
            .hit(x - line.x, y)
            .map(|hit| shape.starts.get(hit.line).copied().unwrap_or_default() + hit.index)
            .unwrap_or(line.bytes.start)
            .clamp(line.bytes.start, line.bytes.end);
        WordCaret {
            block: line.block,
            byte,
        }
    }

    fn hit(&self, local: Point) -> Option<WordCaret> {
        let distance = |line: &Line| {
            (line.y - local.y)
                .max(local.y - line.y - line.height)
                .max(0.)
        };
        let l = self
            .lines
            .iter()
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))?;
        Some(self.hit_line(l, local.x))
    }

    fn cursor(&self, caret: WordCaret, bounds: Rectangle) -> Option<Rectangle> {
        let line = &self.lines[self.line_index(caret)?];
        let plain = &self.shapes[line.block].as_ref()?.plain;
        Some(Rectangle::new(
            line.origin(bounds) + Vector::new(line.caret_x(plain, caret.byte), 2.),
            Size::new(1.35, (line.height - 4.).max(8.)),
        ))
    }

    fn cursor_visible(&self) -> bool {
        self.focused
            && !self.window_blurred
            && self.now.zip(self.blink_since).is_none_or(|(now, since)| {
                now.saturating_duration_since(since).as_millis() % 1060 < 530
            })
    }
}

struct PageFlow {
    width: f32,
    height: f32,
    x: f32,
    top: f32,
    bottom: f32,
    y: f32,
    sheets: Vec<Rectangle>,
}

impl PageFlow {
    fn new(width: f32, height: f32, x: f32, top: f32, bottom: f32) -> Self {
        let mut this = Self {
            width,
            height,
            x,
            top,
            bottom,
            y: 0.,
            sheets: Vec::new(),
        };
        this.new_sheet();
        this
    }

    fn new_sheet(&mut self) {
        let y = self
            .sheets
            .last()
            .map_or(18., |prev| prev.y + prev.height + 23.);
        self.sheets.push(Rectangle {
            x: self.x,
            y,
            width: self.width,
            height: self.height,
        });
        self.y = y + self.top;
    }

    fn reserve(&mut self, height: f32) -> f32 {
        let paper = self.sheets.last_mut().unwrap();
        if self.y > paper.y + self.top + 0.5
            && self.y + height > paper.y + paper.height - self.bottom
        {
            self.new_sheet();
        }
        let paper = self.sheets.last_mut().unwrap();
        paper.height = paper.height.max(self.y - paper.y + height + self.bottom);
        let y = self.y;
        self.y += height;
        y
    }
}

fn msg(msg: WordMessage) -> Message {
    Message::Word(msg)
}
fn edit(paper: PaperEdit) -> Message {
    msg(WordMessage::Paper(paper))
}

impl Widget<Message, Theme, Renderer> for Paper<'_> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Shrink)
    }
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<SurfaceState>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(SurfaceState::default())
    }
    fn children(&self) -> Vec<Tree> {
        self.objects
            .iter()
            .map(|(_, e)| Tree::new(e.as_widget()))
            .collect()
    }
    fn diff(&self, tree: &mut Tree) {
        tree.diff_children_custom(
            &self.objects,
            |tree, (_, e)| tree.diff(e.as_widget()),
            |(_, e)| Tree::new(e.as_widget()),
        );
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let state = tree.state.downcast_mut::<SurfaceState>();
        if state.epoch != self.wd.paper_epoch {
            state.unfocus();
            state.epoch = self.wd.paper_epoch;
            state.last_caret = None;
        }
        let page = &self.wd.document.page;
        let available = limits.max().width;
        let zoom = self.wd.zoom_pct as f32 / 100.;
        let design = (page.width_mm as f32 * 3.35 * zoom).clamp(280., 1040.);
        let width = design.min((available - 28.).max(210.));
        let ratio = width / (page.width_mm as f32).max(1.);
        let height = (page.height_mm as f32 * ratio).clamp(280., 1600.);
        let scale = zoom;
        let margins = &page.margins_mm;
        let margin = |mm: f64, dimension: f32| (mm as f32 * ratio).clamp(9., dimension * 0.29);
        let left = margin(margins.left, width);
        let right = margin(margins.right, width);
        let margin_top = margin(margins.top, height);
        let margin_bottom = margin(margins.bottom, height);
        state.margin_top = margin_top;
        state.margin_bottom = margin_bottom;
        state.margin_left = left;
        state.margin_right = right;
        state.last_scale = scale;
        let x = ((available - width) / 2.).max(0.);
        let mut flow = PageFlow::new(width, height, x, margin_top, margin_bottom);
        let inner = (width - left - right).max(60.);
        let mut placements = Vec::with_capacity(self.objects.len());
        let mut objects = self.objects.iter_mut().zip(&mut tree.children).peekable();
        state.lines.clear();
        state
            .shapes
            .resize_with(self.wd.document.blocks.len(), || None);
        let ink = rgba(self.palette.ink_1);
        let mut ordered = 0;
        for (index, block) in self.wd.document.blocks.iter().enumerate() {
            let marker = match block {
                Block::ListItem { ordered: true, .. } => {
                    ordered += 1;
                    Some(format!("{ordered}."))
                }
                Block::ListItem { .. } => {
                    ordered = 0;
                    Some("•".into())
                }
                _ => {
                    ordered = 0;
                    None
                }
            };
            if matches!(block, Block::PageBreak { .. }) {
                flow.new_sheet();
            } else if block.runs().is_some() {
                let block_style = self
                    .wd
                    .document
                    .block_styles
                    .get(block.id())
                    .cloned()
                    .unwrap_or_default();
                let list_offset = if let Block::ListItem { level, .. } = block {
                    (22. + (*level as f32 * 18.).min(inner * 0.34)) * scale
                } else {
                    0.
                };
                let indent_offset =
                    (block_style.indent_level.unwrap_or(0).min(6) as f32 * 24. * scale)
                        .min(inner * 0.40);
                let offset = (list_offset + indent_offset).min(inner * 0.55);
                let first_line_indent = if matches!(block, Block::Paragraph { .. }) {
                    block_style
                        .first_line_indent_chars
                        .filter(|c| *c > 0.0)
                        .map_or(0., |c| (c as f32 * 15. * scale).min(inner * 0.30))
                } else {
                    0.
                };
                let wrap = (inner - offset - first_line_indent).max(48.);
                let slot = &mut state.shapes[index];
                if !slot.as_ref().is_some_and(|s| {
                    s.block == *block
                        && s.block_style == block_style
                        && s.width == wrap
                        && s.scale == scale
                        && s.ink == ink
                }) {
                    *slot = Some(Shape::new(block, &block_style, wrap, scale, ink));
                }
                let shape = slot.as_ref().unwrap();
                let align = match block {
                    Block::Paragraph { align, .. } | Block::Heading { align, .. } => *align,
                    _ => Align::Left,
                };
                for (visual, run) in shape.paragraph.buffer().layout_runs().enumerate() {
                    let start = shape.starts.get(run.line_i).copied().unwrap_or_default();
                    let actual = shape.plain.len();
                    let glyphs = run
                        .glyphs
                        .iter()
                        .filter_map(|g| {
                            let bytes = start + g.start..start + g.end;
                            (bytes.start < actual && bytes.end <= actual).then(|| Glyph {
                                bytes,
                                x: g.x,
                                width: g.w,
                                rtl: g.level.is_rtl(),
                                run: g.metadata,
                                size: g.font_size,
                            })
                        })
                        .collect::<Vec<_>>();
                    let lo = glyphs
                        .iter()
                        .map(|g| g.bytes.start)
                        .min()
                        .unwrap_or(start.min(actual));
                    let hi = glyphs.iter().map(|g| g.bytes.end).max().unwrap_or(lo);
                    let fl = if visual == 0 { first_line_indent } else { 0. };
                    let extra = (wrap - run.line_w).max(0.);
                    let align_x = match align {
                        Align::Center => extra / 2.,
                        Align::Right => extra,
                        _ => 0.,
                    };
                    let y = flow.reserve(run.line_height);
                    state.lines.push(Line {
                        block: index,
                        bytes: lo..hi,
                        x: x + left + offset + fl + align_x,
                        y,
                        top: run.line_top,
                        baseline: run.line_y - run.line_top,
                        height: run.line_height,
                        glyphs,
                        marker: if visual == 0 { marker.clone() } else { None },
                    });
                }
                flow.y += if matches!(block, Block::ListItem { .. }) {
                    2. * scale
                } else {
                    8. * scale
                };
            } else if objects.peek().is_some_and(|((i, _), _)| *i == index) {
                state.shapes[index] = None;
                let ((_, el), widget_tree) = objects.next().unwrap();
                let limits = layout::Limits::new(Size::new(inner, 0.), Size::new(inner, 1800.));
                let child = el.as_widget_mut().layout(widget_tree, renderer, &limits);
                let y = flow.reserve(child.size().height);
                placements.push(child.move_to(Point::new(x + left, y)));
                flow.y += 9. * scale;
            }
        }
        let last = flow.sheets.last().unwrap();
        let total = last.y + last.height + 21.;
        state.sheets = flow.sheets;
        layout::Node::with_children(Size::new(available, total), placements)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        op: &mut dyn Operation,
    ) {
        let state = tree.state.downcast_mut::<SurfaceState>();
        let bounds = layout.bounds();
        op.focusable(Some(&surface_id()), bounds, state);
        op.container(Some(&surface_id()), bounds);
        for line in &state.lines {
            let Some(text) = state.shapes[line.block]
                .as_ref()
                .and_then(|s| s.plain.get(line.bytes.clone()))
            else {
                continue;
            };
            let line_bounds = Rectangle::new(
                line.origin(bounds),
                Size::new(
                    line.glyphs.iter().map(|g| g.x + g.width).fold(1., f32::max),
                    line.height,
                ),
            );
            op.text(None, line_bounds, text);
        }
        op.traverse(&mut |operation| {
            for (((_, el), tree), child) in self
                .objects
                .iter_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
            {
                el.as_widget_mut().operate(tree, child, renderer, operation);
            }
        });
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let state = tree.state.downcast_mut::<SurfaceState>();
        let press = matches!(
            event,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left))
        );
        // Give table widgets the first click, but keep the body the sole keyboard owner when focused.
        if !state.focused || !matches!(event, Event::Keyboard(_) | Event::InputMethod(_)) {
            for (((_, el), tree), child) in self
                .objects
                .iter_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
            {
                if press && cursor.is_over(child.bounds()) {
                    state.unfocus();
                }
                el.as_widget_mut().update(
                    tree, event, child, cursor, renderer, clipboard, shell, viewport,
                );
                if shell.is_event_captured() {
                    return;
                }
            }
        }
        let hit = |state: &SurfaceState, position: Point| {
            state.hit(position - Vector::new(bounds.x, bounds.y))
        };
        let mut action = None;
        match event {
            Event::Window(window::Event::Focused) => state.window_blurred = false,
            Event::Window(window::Event::Unfocused) => {
                state.window_blurred = true;
                state.dragging = false;
                state.preedit = None;
            }
            Event::Keyboard(keyboard::Event::ModifiersChanged(mods)) => state.modifiers = *mods,
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(pos) = cursor.position().filter(|p| viewport.contains(*p))
                    && state
                        .sheets
                        .iter()
                        .any(|r| (*r + Vector::new(bounds.x, bounds.y)).contains(pos))
                    && let Some(caret) = hit(state, pos)
                {
                    let click = Click::new(pos, mouse::Button::Left, state.click);
                    state.focus();
                    state.click = Some(click);
                    state.dragging = matches!(click.kind(), click::Kind::Single);
                    action = Some(edit(if matches!(click.kind(), click::Kind::Double) {
                        PaperEdit::SelectWord(caret)
                    } else {
                        PaperEdit::Place(caret, state.modifiers.shift())
                    }));
                } else if state.focused {
                    state.unfocus();
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) if state.dragging => {
                if let Some(caret) = cursor.position().and_then(|position| hit(state, position)) {
                    action = Some(edit(PaperEdit::Place(caret, true)));
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                let was_dragging = state.dragging;
                state.dragging = false;
                if was_dragging && self.wd.format_painter.is_some() {
                    action = Some(msg(WordMessage::ApplyFormatPainter));
                }
            }
            Event::InputMethod(input_method::Event::Preedit(content, selection))
                if state.focused =>
            {
                state.preedit = Some(input_method::Preedit {
                    content: content.clone(),
                    selection: selection.clone(),
                    text_size: None,
                });
                shell.request_redraw();
                shell.capture_event();
            }
            Event::InputMethod(input_method::Event::Closed) => {
                state.preedit = None;
            }
            Event::InputMethod(input_method::Event::Commit(text)) if state.focused => {
                state.preedit = None;
                action = Some(edit(PaperEdit::Insert(text.clone())));
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                modifiers,
                text,
                ..
            }) if state.focused => {
                state.modifiers = *modifiers;
                action = self.key(state, key, *modifiers, text.as_deref(), clipboard);
            }
            Event::Window(window::Event::RedrawRequested(now))
                if state.focused && !state.window_blurred =>
            {
                state.now = Some(*now);
                let since = *state.blink_since.get_or_insert(*now);
                let phase = now.saturating_duration_since(since).as_millis() % 530;
                shell.request_redraw_at(*now + Duration::from_millis(530 - phase as u64));
                let caret = self.wd.paper.caret;
                if let Some(cursor) = state.cursor(caret, bounds) {
                    if state.last_caret != Some(caret) {
                        let dy = if cursor.y < viewport.y {
                            cursor.y - viewport.y - 22.
                        } else if cursor.y + cursor.height > viewport.y + viewport.height {
                            cursor.y + cursor.height - viewport.y - viewport.height + 22.
                        } else {
                            0.
                        };
                        if dy != 0. {
                            shell.publish(msg(WordMessage::ScrollPaper(dy)));
                        }
                        state.last_caret = Some(caret);
                    }
                    if cursor.intersects(viewport) {
                        shell.request_input_method(&input_method::InputMethod::Enabled {
                            cursor,
                            purpose: input_method::Purpose::Normal,
                            preedit: state.preedit.as_ref().map(input_method::Preedit::as_ref),
                        });
                    }
                }
            }
            _ => {}
        }
        if let Some(message) = action {
            if !matches!(event, Event::Keyboard(keyboard::Event::KeyPressed { key, .. }) if matches!(key.as_ref(), keyboard::Key::Named(keyboard::key::Named::ArrowUp | keyboard::key::Named::ArrowDown)))
            {
                state.vertical_x = None;
            }
            state.blink_since = None;
            shell.publish(message);
            shell.capture_event();
            shell.request_redraw();
        }
    }

    fn mouse_interaction(
        &self,
        _: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        _: &Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(*viewport) && cursor.is_over(layout.bounds()) {
            if self.wd.format_painter.is_some() {
                mouse::Interaction::Crosshair
            } else {
                mouse::Interaction::Text
            }
        } else {
            mouse::Interaction::None
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let state = tree.state.downcast_ref::<SurfaceState>();
        let bounds = layout.bounds();
        let origin = Vector::new(bounds.x, bounds.y);
        let ink = rgba(self.palette.ink_1);
        let ink3 = rgba(self.palette.ink_3);
        let rule_color = rgba(self.palette.ink_4).scale_alpha(0.32);
        let selection = self.wd.paper.range();
        let tint = rgba(self.palette.brand).scale_alpha(if state.focused { 0.28 } else { 0.16 });
        let find_matches = if self.wd.find_open && !self.wd.find_query.is_empty() {
            self.wd.find_matches()
        } else {
            Vec::new()
        };
        let total_sheets = state.sheets.len().max(1);
        let header_text = self
            .wd
            .document
            .page
            .header_text
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let footer_text = self
            .wd
            .document
            .page
            .footer_text
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let show_page_numbers = self.wd.document.page.show_page_numbers;
        let hf_scale = state.last_scale.max(0.6);

        for (sheet_idx, sheet) in state.sheets.iter().enumerate() {
            let rect = *sheet + origin;
            if rect.intersects(viewport) {
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: rect,
                        border: iced::Border {
                            color: rgba(self.palette.ink_4).scale_alpha(0.43),
                            width: 1.,
                            radius: 2.0.into(),
                        },
                        shadow: iced::Shadow {
                            color: Color::BLACK.scale_alpha(0.10),
                            offset: Vector::new(0., 2.),
                            blur_radius: 12.,
                        },
                        ..Default::default()
                    },
                    self.palette.bg_paper,
                );
                let inner_w = (rect.width - state.margin_left - state.margin_right).max(40.);
                let inner_x = rect.x + state.margin_left;
                if let Some(hdr) = header_text {
                    let hy = rect.y + (state.margin_top * 0.34).max(8.);
                    renderer.fill_text(
                        text::Text {
                            content: hdr.to_owned(),
                            bounds: Size::new(inner_w, 18. * hf_scale),
                            size: Pixels(10.5 * hf_scale),
                            line_height: text::LineHeight::Relative(1.2),
                            font: ui_font(),
                            align_x: text::Alignment::Right,
                            align_y: alignment::Vertical::Top,
                            shaping: text::Shaping::Advanced,
                            wrapping: text::Wrapping::None,
                        },
                        Point::new(inner_x + inner_w, hy),
                        ink3,
                        *viewport,
                    );
                    quad(
                        renderer,
                        Point::new(inner_x, rect.y + (state.margin_top * 0.78).max(20.)),
                        Size::new(inner_w, 0.75),
                        rule_color,
                    );
                }
                if footer_text.is_some() || show_page_numbers {
                    let rule_y =
                        rect.y + rect.height - (state.margin_bottom * 0.76).max(22.);
                    let fy = rect.y + rect.height - (state.margin_bottom * 0.56).max(16.);
                    quad(
                        renderer,
                        Point::new(inner_x, rule_y),
                        Size::new(inner_w, 0.75),
                        rule_color,
                    );
                    if let Some(ftr) = footer_text {
                        renderer.fill_text(
                            text::Text {
                                content: ftr.to_owned(),
                                bounds: Size::new(inner_w * 0.65, 18. * hf_scale),
                                size: Pixels(10.5 * hf_scale),
                                line_height: text::LineHeight::Relative(1.2),
                                font: ui_font(),
                                align_x: text::Alignment::Left,
                                align_y: alignment::Vertical::Top,
                                shaping: text::Shaping::Advanced,
                                wrapping: text::Wrapping::None,
                            },
                            Point::new(inner_x, fy),
                            ink3,
                            *viewport,
                        );
                    }
                    if show_page_numbers {
                        let page_label = format!("第 {} 页 / 共 {} 页", sheet_idx + 1, total_sheets);
                        let align_x = if footer_text.is_some() {
                            text::Alignment::Right
                        } else {
                            text::Alignment::Center
                        };
                        let px = if footer_text.is_some() {
                            inner_x + inner_w
                        } else {
                            inner_x + inner_w / 2.
                        };
                        renderer.fill_text(
                            text::Text {
                                content: page_label,
                                bounds: Size::new(inner_w, 18. * hf_scale),
                                size: Pixels(10.5 * hf_scale),
                                line_height: text::LineHeight::Relative(1.2),
                                font: ui_font(),
                                align_x,
                                align_y: alignment::Vertical::Top,
                                shaping: text::Shaping::Advanced,
                                wrapping: text::Wrapping::None,
                            },
                            Point::new(px, fy),
                            ink3,
                            *viewport,
                        );
                    }
                }
            }
        }
        for line in &state.lines {
            let point = line.origin(bounds);
            let shape = state.shapes[line.block].as_ref().unwrap();
            let rect = Rectangle::new(
                Point::new(point.x - 2., point.y),
                Size::new(shape.width + 4., line.height),
            );
            let Some(clip) = rect.intersection(viewport) else {
                continue;
            };
            let selected = block_range(selection.clone(), line.block, shape.plain.len());
            let runs = shape.block.runs().unwrap_or_default();
            let styled: Vec<_> = runs.iter().filter(|r| !r.text.is_empty()).collect();
            renderer.with_layer(clip, |renderer| {
                for glyph in &line.glyphs {
                    if let Some(run) = styled.get(glyph.run)
                        && let Some(hl) = run
                            .highlight
                            .as_deref()
                            .and_then(super::parse_hex_color)
                    {
                        quad(
                            renderer,
                            point + Vector::new(glyph.x, 1.5),
                            Size::new(glyph.width, (line.height - 3.).max(4.)),
                            hl,
                        );
                    }
                }
                if !find_matches.is_empty() {
                    let match_soft = Color::from_rgba8(251, 191, 36, 0.42);
                    let match_active = Color::from_rgba8(249, 115, 22, 0.62);
                    for (mi, (m_block, m_range)) in find_matches.iter().enumerate() {
                        if *m_block != line.block {
                            continue;
                        }
                        let color = if mi == self.wd.find_active_index {
                            match_active
                        } else {
                            match_soft
                        };
                        for glyph in &line.glyphs {
                            let lo = glyph.bytes.start.max(m_range.start);
                            let hi = glyph.bytes.end.min(m_range.end);
                            if lo < hi {
                                let a = glyph.x_at(&shape.plain, lo);
                                let b = glyph.x_at(&shape.plain, hi);
                                quad(
                                    renderer,
                                    point + Vector::new(a.min(b), 1.),
                                    Size::new((b - a).abs(), (line.height - 2.).max(4.)),
                                    color,
                                );
                            }
                        }
                    }
                }
                for glyph in &line.glyphs {
                    let lo = glyph.bytes.start.max(selected.start);
                    let hi = glyph.bytes.end.min(selected.end);
                    if lo < hi {
                        let a = glyph.x_at(&shape.plain, lo);
                        let b = glyph.x_at(&shape.plain, hi);
                        quad(
                            renderer,
                            point + Vector::new(a.min(b), 1.),
                            Size::new((b - a).abs(), line.height - 2.),
                            tint,
                        );
                    }
                }
                if !selection.is_empty()
                    && line.block >= selection.start.block
                    && line.block < selection.end.block
                    && line.bytes.end == shape.plain.len()
                {
                    let x = line.caret_x(&shape.plain, line.bytes.end);
                    quad(
                        renderer,
                        point + Vector::new(x, 1.),
                        Size::new(5., line.height - 2.),
                        tint,
                    );
                }
                renderer.fill_paragraph(
                    &shape.paragraph,
                    point - Vector::new(0., line.top),
                    ink,
                    clip,
                );
                for glyph in &line.glyphs {
                    let Some(run) = styled.get(glyph.run) else {
                        continue;
                    };
                    let color = run
                        .color
                        .as_deref()
                        .and_then(super::parse_hex_color)
                        .unwrap_or(ink);
                    for y in [
                        run.underline.filter(|x| *x).map(|_| 2.),
                        run.strike.filter(|x| *x).map(|_| -glyph.size * 0.29),
                    ]
                    .into_iter()
                    .flatten()
                    {
                        quad(
                            renderer,
                            point + Vector::new(glyph.x, line.baseline + y),
                            Size::new(glyph.width, 1.),
                            color,
                        );
                    }
                }
            });
            if let Some(marker) = &line.marker {
                renderer.fill_text(
                    text::Text {
                        content: marker.clone(),
                        bounds: Size::new(24., line.height),
                        size: Pixels(14. * shape.scale),
                        line_height: text::LineHeight::Absolute(Pixels(line.height)),
                        font: ui_font(),
                        align_x: text::Alignment::Left,
                        align_y: alignment::Vertical::Top,
                        shaping: text::Shaping::Advanced,
                        wrapping: text::Wrapping::None,
                    },
                    point - Vector::new(21. * shape.scale, 0.),
                    ink,
                    *viewport,
                );
            }
        }
        for (((_, el), child), node) in self
            .objects
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
        {
            if node.bounds().intersects(viewport) {
                el.as_widget()
                    .draw(child, renderer, theme, style, node, cursor, viewport);
            }
        }
        if self.wd.paper.collapsed()
            && state.cursor_visible()
            && let Some(rect) = state.cursor(self.wd.paper.caret, bounds)
            && let Some(clip) = rect.intersection(viewport)
        {
            quad(renderer, clip.position(), clip.size(), ink);
        }
    }
}

fn quad(renderer: &mut Renderer, at: Point, size: Size, color: Color) {
    renderer.fill_quad(
        renderer::Quad {
            bounds: Rectangle::new(at, size),
            ..Default::default()
        },
        color,
    );
}

impl Paper<'_> {
    fn key(
        &self,
        state: &mut SurfaceState,
        key: &keyboard::Key,
        mods: keyboard::Modifiers,
        input: Option<&str>,
        clipboard: &mut dyn Clipboard,
    ) -> Option<Message> {
        use WordMessage::*;
        use keyboard::{Key, key::Named};
        let e = |action| Some(edit(action));
        let m = |action| Some(msg(action));
        let key = key.as_ref();
        if mods.command()
            && let Key::Character(c) = key
        {
            return match c.to_ascii_lowercase().as_str() {
                "a" => e(PaperEdit::SelectAll),
                "b" => m(ToggleBold),
                "i" => m(ToggleItalic),
                "u" => m(ToggleUnderline),
                "x" if mods.shift() => m(ToggleStrike),
                "f" => m(ToggleFindBar),
                "l" => m(SetAlign(Align::Left)),
                "e" => m(SetAlign(Align::Center)),
                "r" => m(SetAlign(Align::Right)),
                "j" => m(SetAlign(Align::Justify)),
                "s" => m(Save),
                "z" if mods.shift() => m(Redo),
                "z" => m(Undo),
                "y" => m(Redo),
                "c" | "x" => {
                    let selected = self.wd.paper_selected_text();
                    if !selected.is_empty() {
                        clipboard.write(clipboard::Kind::Standard, selected);
                        if c.eq_ignore_ascii_case("x") {
                            return e(PaperEdit::Erase {
                                forward: true,
                                word: false,
                            });
                        }
                    }
                    e(PaperEdit::Place(self.wd.paper.caret, true))
                }
                "v" => clipboard
                    .read(clipboard::Kind::Standard)
                    .map(|txt| edit(PaperEdit::Insert(txt))),
                _ => None,
            };
        }
        let extend = mods.shift();
        let word = mods.control() || mods.alt();
        let current = self.wd.paper.caret;
        match key {
            Key::Named(Named::Enter) => e(PaperEdit::Insert("\n".into())),
            Key::Named(Named::Tab) => m(AdjustIndent(if mods.shift() { -1 } else { 1 })),
            Key::Named(Named::Backspace | Named::Delete) => e(PaperEdit::Erase {
                forward: key == Key::Named(Named::Delete),
                word,
            }),
            Key::Named(Named::ArrowLeft | Named::ArrowRight) => e(PaperEdit::Horizontal {
                forward: key == Key::Named(Named::ArrowRight),
                extend,
                word,
            }),
            Key::Named(Named::ArrowUp | Named::ArrowDown) => {
                let index = state.line_index(current)?;
                let line = &state.lines[index];
                let plain = &state.shapes[line.block].as_ref()?.plain;
                let x = *state
                    .vertical_x
                    .get_or_insert(line.x + line.caret_x(plain, current.byte));
                let next = if key == Key::Named(Named::ArrowDown) {
                    index + 1
                } else {
                    index.checked_sub(1)?
                };
                e(PaperEdit::Place(
                    state.hit_line(state.lines.get(next)?, x),
                    extend,
                ))
            }
            Key::Named(Named::Home | Named::End) => {
                let end = key == Key::Named(Named::End);
                let dst = if mods.control() || mods.command() {
                    self.wd.paper_edge(end)?
                } else {
                    let l = &state.lines[state.line_index(current)?];
                    WordCaret {
                        block: l.block,
                        byte: if end { l.bytes.end } else { l.bytes.start },
                    }
                };
                e(PaperEdit::Place(dst, extend))
            }
            Key::Named(Named::Escape) => e(PaperEdit::Place(current, false)),
            _ if !mods.command()
                && input.is_some_and(|text| {
                    !text.is_empty() && !text.chars().any(char::is_control)
                })
                && state.preedit.as_ref().is_none_or(|p| p.content.is_empty()) =>
            {
                e(PaperEdit::Insert(input.unwrap().to_owned()))
            }
            _ => None,
        }
    }
}
