//! Shared viewport-virtualized numbered gutter & editor styling for QuickAgent's native Iced code editor.
//! Reused across the main Workspace Code Editor and Design Studio's Source tab.

use crate::{
    state::Message,
    theme::{Palette, rgba},
    views::mono_font,
};
use iced::advanced::{
    Clipboard, Layout, Shell, Widget, layout, overlay, renderer,
    text::{self, Renderer as _},
    widget::{Operation, Tree},
};
use iced::widget::text_editor;
use iced::{
    Background, Border, Color, Element, Event, Length, Pixels, Point, Rectangle, Renderer, Size,
    Theme, Vector, alignment, mouse,
};
use std::cell::Cell;

pub const LINE_HEIGHT: f32 = 19.0;
pub const INSET: f32 = 8.0;

pub fn gutter_width(lines: usize) -> f32 {
    20.0 + (lines.max(99).ilog10() + 1) as f32 * 7.0
}

pub fn columns(line: &str) -> usize {
    line.chars()
        .map(|c| match c {
            '\t' => 8,
            c if !c.is_ascii() => 2,
            _ => 1,
        })
        .sum()
}

/// Clean frameless code-editor style shared across QuickAgent's native code editors.
pub fn code_editor_style(
    p: Palette,
) -> impl Fn(&Theme, text_editor::Status) -> text_editor::Style {
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    move |_theme, _status| text_editor::Style {
        background: Background::Color(Color::TRANSPARENT),
        border: Border {
            color: Color::TRANSPARENT,
            width: 0.0,
            radius: 10.0.into(),
        },
        placeholder: ink3,
        value: ink1,
        selection: p.brand_soft,
    }
}

pub struct NumberedEditor<'a> {
    pub editor: Element<'a, Message>,
    pub count: usize,
    pub marked: Option<(usize, usize)>,
    pub active_line: Option<usize>,
    /// Optional per-line LSP diagnostic markers `(line_1based, severity_code: 1=error, 2=warn)`.
    pub diagnostics: Vec<(usize, u8)>,
    pub viewport: &'a Cell<Option<Rectangle>>,
    pub palette: Palette,
}

impl<'a> NumberedEditor<'a> {
    pub fn into_element(self) -> Element<'a, Message> {
        Element::new(self)
    }
}

impl Widget<Message, Theme, Renderer> for NumberedEditor<'_> {
    fn size(&self) -> Size<Length> {
        self.editor.as_widget().size()
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(self.editor.as_widget())]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.editor));
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.editor
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        op: &mut dyn Operation,
    ) {
        self.editor
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, op);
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
        // Let the outer scrollable handle the wheel, so the gutter and text cannot drift.
        if !matches!(event, Event::Mouse(mouse::Event::WheelScrolled { .. })) {
            self.editor.as_widget_mut().update(
                &mut tree.children[0],
                event,
                layout,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.editor.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn overlay<'a>(
        &'a mut self,
        tree: &'a mut Tree,
        layout: Layout<'a>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'a, Message, Theme, Renderer>> {
        self.editor.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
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
        use iced::advanced::Renderer as _;
        let bounds = layout.bounds();
        let Some(visible) = bounds.intersection(viewport) else {
            return;
        };
        self.viewport.set(Some(Rectangle {
            x: visible.x - bounds.x,
            y: visible.y - bounds.y,
            width: viewport.width,
            height: viewport.height,
        }));
        let p = self.palette;
        let gutter = gutter_width(self.count);
        let top = bounds.y + INSET;
        let start = (((visible.y - top) / LINE_HEIGHT).floor().max(0.0)) as usize;
        let end = (((visible.y + visible.height - top) / LINE_HEIGHT)
            .ceil()
            .max(0.0)) as usize;
        let visible_lines = start..end.min(self.count);
        let marked = |i| {
            self.marked
                .is_some_and(|(first, last)| (first..=last).contains(&(i + 1)))
        };
        let line_top = |i| top + i as f32 * LINE_HEIGHT;
        let fill = |renderer: &mut Renderer, x, y, width, height, color: Color| {
            renderer.fill_quad(
                renderer::Quad {
                    bounds: Rectangle {
                        x,
                        y,
                        width,
                        height,
                    },
                    ..renderer::Quad::default()
                },
                color,
            );
        };
        let diag_sev = |line_1: usize| -> Option<u8> {
            self.diagnostics
                .iter()
                .filter(|&&(ln, _)| ln == line_1)
                .map(|&(_, sev)| sev)
                .min()
        };
        for i in visible_lines.clone() {
            let line_1 = i + 1;
            if marked(i) {
                fill(renderer, visible.x, line_top(i), visible.width, LINE_HEIGHT, p.brand_soft);
            } else if let Some(sev) = diag_sev(line_1) {
                let wash = if sev == 1 {
                    rgba(p.coral).scale_alpha(0.09)
                } else {
                    rgba(p.ochre).scale_alpha(0.08)
                };
                fill(renderer, visible.x, line_top(i), visible.width, LINE_HEIGHT, wash);
            } else if self.active_line == Some(line_1) {
                fill(
                    renderer,
                    visible.x,
                    line_top(i),
                    visible.width,
                    LINE_HEIGHT,
                    p.bg_tint_solid.scale_alpha(0.65),
                );
            }
        }
        self.editor.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
        // Compensate for horizontal translation so line numbers always stay on screen.
        fill(
            renderer,
            visible.x,
            visible.y,
            gutter,
            visible.height,
            p.bg_tint_solid,
        );
        fill(
            renderer,
            visible.x + gutter - 1.0,
            visible.y,
            1.0,
            visible.height,
            p.bg_tint_hover,
        );
        for i in visible_lines {
            let line_1 = i + 1;
            let y = line_top(i);
            let sev = diag_sev(line_1);
            if marked(i) {
                fill(renderer, visible.x, y, gutter, LINE_HEIGHT, p.brand_soft);
                fill(renderer, visible.x, y, 2.0, LINE_HEIGHT, rgba(p.brand));
            } else if self.active_line == Some(line_1) {
                fill(renderer, visible.x, y, 2.0, LINE_HEIGHT, rgba(p.brand).scale_alpha(0.65));
            }
            if let Some(s) = sev {
                let dot_c = if s == 1 { rgba(p.coral) } else { rgba(p.ochre) };
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle {
                            x: visible.x + 4.0,
                            y: y + (LINE_HEIGHT - 6.0) * 0.5,
                            width: 6.0,
                            height: 6.0,
                        },
                        border: Border {
                            radius: 3.0.into(),
                            ..Border::default()
                        },
                        ..renderer::Quad::default()
                    },
                    dot_c,
                );
            }
            renderer.fill_text(
                text::Text {
                    content: line_1.to_string(),
                    bounds: Size::new(gutter - 8.0, LINE_HEIGHT),
                    size: Pixels(11.0),
                    line_height: text::LineHeight::Absolute(Pixels(LINE_HEIGHT)),
                    font: mono_font(),
                    align_x: text::Alignment::Right,
                    align_y: alignment::Vertical::Top,
                    shaping: text::Shaping::Basic,
                    wrapping: text::Wrapping::None,
                },
                Point::new(visible.x + gutter - 8.0, y),
                if sev == Some(1) {
                    rgba(p.coral)
                } else if sev == Some(2) {
                    rgba(p.ochre)
                } else if marked(i) || self.active_line == Some(line_1) {
                    rgba(p.brand_deep)
                } else {
                    rgba(p.ink_3)
                },
                visible,
            );
        }
    }
}
