//! Floating action pill (`复制` / `已复制`) shown right after a user finishes
//! drag-selecting or double/triple-clicking text in `SelectableRichText`.

use crate::views::ui_font;
use crate::widgets::{copy_active_selection, record_internal_clipboard_copy};
use iced::advanced::clipboard::Kind as ClipboardKind;
use iced::advanced::layout::{Layout, Node};
use iced::advanced::overlay;
use iced::advanced::renderer::{self, Renderer as _};
use iced::advanced::text::{self as adv_text, Renderer as _};
use iced::advanced::{Clipboard, Shell};
use iced::{
    Border, Color, Event, Pixels, Point, Rectangle, Renderer, Shadow, Size, Theme, Vector, mouse,
};

pub(crate) struct SelectionCopyOverlay {
    /// Selection release / focus point in content coordinates.
    pub focus_pt: Point,
    /// Scrollable / parent translation converting content coordinates -> window coordinates.
    pub translation: Vector,
    /// Visible clipping viewport in window coordinates.
    pub viewport: Rectangle,
    /// True when the underlying text surface is a dark theme.
    pub dark: bool,
    /// True if the user already clicked Copy (or pressed Ctrl/Cmd+C) for the current selection.
    pub copied: bool,
    /// Base font (used for consistent CJK shaping).
    pub is_hovered: bool,
}

impl SelectionCopyOverlay {
    fn pill_size(&self) -> Size {
        if self.copied {
            Size::new(78.0, 30.0)
        } else {
            Size::new(64.0, 30.0)
        }
    }

    fn compute_rect(&self, window_bounds: Size) -> Option<Rectangle> {
        let win_rect = Rectangle::with_size(window_bounds);
        let clip = self.viewport.intersection(&win_rect).unwrap_or(win_rect);
        let screen_pt = Point::new(
            self.focus_pt.x + self.translation.x,
            self.focus_pt.y + self.translation.y,
        );
        // Hide if the selection release point has scrolled well outside the visible viewport.
        if screen_pt.y < clip.y - 44.0 || screen_pt.y > clip.y + clip.height + 44.0 {
            return None;
        }
        let sz = self.pill_size();
        let pad = 8.0;
        let max_x = (clip.x + clip.width - sz.width - pad).max(clip.x + pad);
        let x = (screen_pt.x - sz.width * 0.35).clamp(clip.x + pad, max_x);

        let below_y = screen_pt.y + 10.0;
        let above_y = screen_pt.y - sz.height - 10.0;
        let y = if below_y + sz.height <= clip.y + clip.height - pad {
            below_y
        } else if above_y >= clip.y + pad {
            above_y
        } else {
            let max_y = (clip.y + clip.height - sz.height - pad).max(clip.y + pad);
            below_y.clamp(clip.y + pad, max_y)
        };
        Some(Rectangle::new(Point::new(x, y), sz))
    }
}

impl<Message> overlay::Overlay<Message, Theme, Renderer> for SelectionCopyOverlay {
    fn layout(&mut self, _renderer: &Renderer, bounds: Size) -> Node {
        match self.compute_rect(bounds) {
            Some(rect) => Node::new(rect.size()).move_to(rect.position()),
            None => Node::new(Size::ZERO),
        }
    }

    fn operate(
        &mut self,
        layout: Layout<'_>,
        _renderer: &Renderer,
        operation: &mut dyn iced::advanced::widget::Operation,
    ) {
        let b = layout.bounds();
        if b.width >= 1.0 && b.height >= 1.0 {
            let label = if self.copied { "✓ 已复制" } else { "复制" };
            operation.text(None, b, label);
        }
    }

    fn draw(
        &self,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
    ) {
        let b = layout.bounds();
        if b.width < 1.0 || b.height < 1.0 {
            return;
        }
        let hovered = cursor.is_over(b);
        let brand = Color::from_rgb8(0x1D, 0x9E, 0x75);
        let (bg, border_c, fg) = if self.copied {
            (brand, brand, Color::WHITE)
        } else if self.dark {
            (
                if hovered {
                    Color::from_rgb8(0x23, 0x38, 0x30)
                } else {
                    Color::from_rgb8(0x19, 0x24, 0x20)
                },
                if hovered {
                    Color::from_rgba8(0x3D, 0xC4, 0x98, 0.55)
                } else {
                    Color::from_rgba8(0x9C, 0xB5, 0xAA, 0.24)
                },
                Color::from_rgb8(0xEA, 0xF5, 0xF0),
            )
        } else {
            (
                if hovered {
                    Color::from_rgb8(0xEA, 0xF8, 0xF2)
                } else {
                    Color::WHITE
                },
                if hovered {
                    Color::from_rgba8(0x1D, 0x9E, 0x75, 0.45)
                } else {
                    Color::from_rgba8(0x14, 0x26, 0x1F, 0.14)
                },
                if hovered {
                    Color::from_rgb8(0x0F, 0x6E, 0x52)
                } else {
                    Color::from_rgb8(0x18, 0x2B, 0x23)
                },
            )
        };

        renderer.fill_quad(
            renderer::Quad {
                bounds: b,
                border: Border {
                    color: border_c,
                    width: 1.0,
                    radius: 9.0.into(),
                },
                shadow: Shadow {
                    color: Color::from_rgba(0.0, 0.0, 0.0, if self.dark { 0.40 } else { 0.14 }),
                    offset: Vector::new(0.0, 4.0),
                    blur_radius: 14.0,
                },
                ..renderer::Quad::default()
            },
            bg,
        );

        // Minimal geometric two-sheet copy icon (or checkmark indicator when copied).
        let ix = b.x + 11.0;
        let iy = b.y + (b.height - 12.0) * 0.5;
        if !self.copied {
            // Back sheet outline
            renderer.fill_quad(
                renderer::Quad {
                    bounds: Rectangle::new(Point::new(ix + 3.0, iy), Size::new(8.0, 9.0)),
                    border: Border {
                        color: fg,
                        width: 1.25,
                        radius: 2.0.into(),
                    },
                    ..renderer::Quad::default()
                },
                Color::TRANSPARENT,
            );
            // Front sheet filled with pill bg + crisp fg border
            renderer.fill_quad(
                renderer::Quad {
                    bounds: Rectangle::new(Point::new(ix, iy + 3.0), Size::new(8.0, 9.0)),
                    border: Border {
                        color: fg,
                        width: 1.25,
                        radius: 2.0.into(),
                    },
                    ..renderer::Quad::default()
                },
                bg,
            );
        }

        let label = if self.copied { "✓ 已复制" } else { "复制" };
        let text_x = if self.copied { b.x + b.width * 0.5 } else { ix + 17.0 };
        let align_x = if self.copied {
            adv_text::Alignment::Center
        } else {
            adv_text::Alignment::Left
        };
        renderer.fill_text(
            adv_text::Text {
                content: label.to_owned(),
                bounds: Size::new(b.width, b.height),
                size: Pixels(12.2),
                line_height: adv_text::LineHeight::Absolute(Pixels(16.0)),
                font: ui_font(),
                align_x,
                align_y: iced::alignment::Vertical::Center,
                shaping: adv_text::Shaping::Advanced,
                wrapping: adv_text::Wrapping::None,
            },
            Point::new(text_x, b.y + b.height * 0.5),
            fg,
            b,
        );
    }

    fn update(
        &mut self,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
    ) {
        let b = layout.bounds();
        if b.width < 1.0 || b.height < 1.0 {
            return;
        }
        let over = cursor.is_over(b);
        match event {
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                if self.is_hovered != over {
                    self.is_hovered = over;
                    shell.request_redraw();
                }
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) if over => {
                if let Some(selected) = copy_active_selection() {
                    record_internal_clipboard_copy(&selected);
                    clipboard.write(ClipboardKind::Standard, selected);
                    self.copied = true;
                }
                shell.capture_event();
                shell.request_redraw();
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if over => {
                shell.capture_event();
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        let b = layout.bounds();
        if b.width >= 1.0 && b.height >= 1.0 && cursor.is_over(b) {
            mouse::Interaction::Pointer
        } else {
            mouse::Interaction::None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_overlay(focus_pt: Point, translation: Vector, viewport: Rectangle) -> SelectionCopyOverlay {
        SelectionCopyOverlay {
            focus_pt,
            translation,
            viewport,
            dark: false,
            copied: false,
            is_hovered: false,
        }
    }

    #[test]
    fn floating_copy_pill_places_below_flips_near_bottom_and_hides_offscreen() {
        let vp = Rectangle::new(Point::new(260.0, 48.0), Size::new(900.0, 700.0));
        let win = Size::new(1400.0, 860.0);

        // Normal middle position -> placed cleanly below focus_pt.
        let r_mid = mk_overlay(Point::new(500.0, 300.0), Vector::ZERO, vp)
            .compute_rect(win)
            .expect("pill visible");
        assert!(r_mid.y >= 308.0 && r_mid.y + r_mid.height <= vp.y + vp.height);

        // Near bottom edge of viewport -> flips cleanly above focus_pt.
        let r_bot = mk_overlay(Point::new(500.0, 735.0), Vector::ZERO, vp)
            .compute_rect(win)
            .expect("pill flips above");
        assert!(r_bot.y + r_bot.height < 735.0);
        assert!(r_bot.y >= vp.y);

        // Scrolled far outside viewport -> hidden cleanly.
        let r_off = mk_overlay(Point::new(500.0, 900.0), Vector::new(0.0, -980.0), vp)
            .compute_rect(win);
        assert!(r_off.is_none());
    }
}
