//! Native GPU Iced 0.14 `TerminalWidget` backed by `qa-terminal::TerminalGrid`
//! and `qa-iced-core::ansi::TerminalPalette` (with Over-the-spot IME and auto-resize).

use qa_iced_core::ansi::{AnsiColor, TerminalPalette};
use crate::views::mono_font;
use iced::advanced::clipboard::Kind as ClipboardKind;
use iced::advanced::input_method::{self, InputMethod};
use iced::advanced::layout::{Layout, Limits, Node};
use iced::advanced::renderer::{self, Renderer as _};
use iced::advanced::text::{self as adv_text, Paragraph as _, Renderer as _};
use iced::advanced::widget::{Operation, Tree, Widget, tree};
use iced::advanced::{Clipboard, Shell};
use iced::keyboard::{self, Key, key::Named};
use iced::{
    Color, Element, Event, Font, Length, Pixels, Point, Rectangle, Renderer, Size, Theme, alignment,
    mouse,
};
use qa_terminal::{TermColor, TerminalGrid};
use std::cell::RefCell;
use std::sync::{Arc, Mutex};

type NativeParagraph = <Renderer as adv_text::Renderer>::Paragraph;

const PAD_X: f32 = 8.0;
const PAD_Y: f32 = 6.0;
const FONT_SIZE: f32 = 12.0;
const LINE_H: f32 = 17.0;

#[derive(Debug, Clone)]
pub enum TerminalWidgetEvent {
    Focus,
    Blur,
    Input(Vec<u8>),
    Scroll(i32),
    Resize { rows: u16, cols: u16 },
}

pub struct TerminalWidget<'a, M> {
    grid: Arc<Mutex<TerminalGrid>>,
    focused: bool,
    is_dark: bool,
    on_event: Box<dyn Fn(TerminalWidgetEvent) -> M + 'a>,
}

impl<'a, M: 'a> TerminalWidget<'a, M> {
    pub fn new(
        grid: Arc<Mutex<TerminalGrid>>,
        focused: bool,
        is_dark: bool,
        on_event: impl Fn(TerminalWidgetEvent) -> M + 'a,
    ) -> Self {
        Self {
            grid,
            focused,
            is_dark,
            on_event: Box::new(on_event),
        }
    }

    pub fn into_element(self) -> Element<'a, M> {
        Element::new(self)
    }
}

#[derive(Default)]
struct TermWidgetState {
    is_focused: bool,
    cell_w: RefCell<f32>,
    last_dims: RefCell<(u16, u16)>,
    preedit: Option<input_method::Preedit>,
}

impl TermWidgetState {
    fn char_width(&self) -> f32 {
        let mut cw = self.cell_w.borrow_mut();
        if *cw <= 0.1 {
            let p = NativeParagraph::with_text(adv_text::Text {
                content: "MMMMMMMMMM",
                bounds: Size::new(f32::INFINITY, LINE_H),
                size: Pixels(FONT_SIZE),
                line_height: adv_text::LineHeight::Absolute(Pixels(LINE_H)),
                font: mono_font(),
                align_x: adv_text::Alignment::Left,
                align_y: alignment::Vertical::Top,
                shaping: adv_text::Shaping::Basic,
                wrapping: adv_text::Wrapping::None,
            });
            *cw = (p.min_width() / 10.0).max(FONT_SIZE * 0.58);
        }
        *cw
    }
}

fn to_ansi_color(c: TermColor) -> AnsiColor {
    match c {
        TermColor::Indexed(i) => AnsiColor::Indexed(i),
        TermColor::Rgb(r, g, b) => AnsiColor::Rgb(r, g, b),
    }
}

fn key_to_pty_bytes(
    key: &Key,
    modifiers: keyboard::Modifiers,
    text: Option<&str>,
) -> Option<Vec<u8>> {
    let ctrl = modifiers.control();
    let alt = modifiers.alt();

    if ctrl && !alt {
        if let Key::Character(c) = key.as_ref() {
            let ch = c.chars().next()?;
            if ch.is_ascii_alphabetic() {
                let code = (ch.to_ascii_lowercase() as u8) - b'a' + 1;
                return Some(vec![code]);
            }
            match ch {
                '[' => return Some(vec![0x1b]),
                '\\' => return Some(vec![0x1c]),
                ']' => return Some(vec![0x1d]),
                _ => {}
            }
        }
    }

    match key.as_ref() {
        Key::Named(Named::Enter) => Some(b"\r".to_vec()),
        Key::Named(Named::Backspace) => Some(vec![0x7f]),
        Key::Named(Named::Tab) => Some(if modifiers.shift() {
            b"\x1b[Z".to_vec()
        } else {
            b"\t".to_vec()
        }),
        Key::Named(Named::Escape) => Some(vec![0x1b]),
        Key::Named(Named::ArrowUp) => Some(b"\x1b[A".to_vec()),
        Key::Named(Named::ArrowDown) => Some(b"\x1b[B".to_vec()),
        Key::Named(Named::ArrowRight) => Some(b"\x1b[C".to_vec()),
        Key::Named(Named::ArrowLeft) => Some(b"\x1b[D".to_vec()),
        Key::Named(Named::Home) => Some(b"\x1b[H".to_vec()),
        Key::Named(Named::End) => Some(b"\x1b[F".to_vec()),
        Key::Named(Named::Insert) => Some(b"\x1b[2~".to_vec()),
        Key::Named(Named::Delete) => Some(b"\x1b[3~".to_vec()),
        Key::Named(Named::PageUp) => Some(b"\x1b[5~".to_vec()),
        Key::Named(Named::PageDown) => Some(b"\x1b[6~".to_vec()),
        Key::Named(Named::Space) if !ctrl && !alt => Some(b" ".to_vec()),
        _ if !ctrl && !modifiers.logo() => {
            let s = text?;
            if s.is_empty() || s.chars().all(|c| c.is_control()) {
                return None;
            }
            if alt {
                let mut out = vec![0x1b];
                out.extend_from_slice(s.as_bytes());
                Some(out)
            } else {
                Some(s.as_bytes().to_vec())
            }
        }
        _ => None,
    }
}

impl<M> Widget<M, Theme, Renderer> for TerminalWidget<'_, M> {
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<TermWidgetState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(TermWidgetState::default())
    }

    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, tree: &mut Tree, _renderer: &Renderer, limits: &Limits) -> Node {
        let state = tree.state.downcast_mut::<TermWidgetState>();
        let _ = state.char_width();
        Node::new(limits.resolve(Length::Fill, Length::Fill, Size::new(500.0, 180.0)))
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
        let bounds = layout.bounds();
        let state = tree.state.downcast_mut::<TermWidgetState>();
        let cell_w = state.char_width();
        let focused = self.focused || state.is_focused;

        // Auto-sync PTY grid dimensions to live container size
        let cols = (((bounds.width - PAD_X * 2.0) / cell_w).floor() as i32).clamp(24, 300) as u16;
        let rows = (((bounds.height - PAD_Y * 2.0) / LINE_H).floor() as i32).clamp(4, 100) as u16;
        if *state.last_dims.borrow() != (rows, cols) {
            *state.last_dims.borrow_mut() = (rows, cols);
            shell.publish((self.on_event)(TerminalWidgetEvent::Resize { rows, cols }));
        }

        if focused {
            let (cur_r, cur_c) = self
                .grid
                .lock()
                .map(|g| (g.cursor_row, g.cursor_col))
                .unwrap_or((0, 0));
            let caret = Rectangle::new(
                Point::new(
                    bounds.x + PAD_X + cur_c as f32 * cell_w,
                    bounds.y + PAD_Y + cur_r as f32 * LINE_H,
                ),
                Size::new(cell_w, LINE_H),
            );
            shell.request_input_method(&InputMethod::Enabled {
                cursor: caret,
                purpose: input_method::Purpose::Terminal,
                preedit: state.preedit.as_ref().map(|p| p.as_ref()),
            });
        }

        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if cursor.is_over(bounds) {
                    state.is_focused = true;
                    shell.publish((self.on_event)(TerminalWidgetEvent::Focus));
                    shell.capture_event();
                } else if focused {
                    state.is_focused = false;
                    state.preedit = None;
                    shell.publish((self.on_event)(TerminalWidgetEvent::Blur));
                }
            }
            Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                if cursor.is_over(bounds) {
                    let dy = match delta {
                        mouse::ScrollDelta::Lines { y, .. } => (*y * 3.0).round() as i32,
                        mouse::ScrollDelta::Pixels { y, .. } => (*y / LINE_H).round() as i32,
                    };
                    if dy != 0 {
                        shell.publish((self.on_event)(TerminalWidgetEvent::Scroll(dy)));
                    }
                    shell.capture_event();
                }
            }
            Event::InputMethod(ime_ev) if focused => {
                match ime_ev {
                    input_method::Event::Opened => {}
                    input_method::Event::Preedit(content, selection) => {
                        state.preedit = if content.is_empty() {
                            None
                        } else {
                            Some(input_method::Preedit {
                                content: content.clone(),
                                selection: selection.clone(),
                                text_size: Some(Pixels(FONT_SIZE)),
                            })
                        };
                        shell.request_redraw();
                    }
                    input_method::Event::Commit(committed) => {
                        state.preedit = None;
                        if !committed.is_empty() {
                            shell.publish((self.on_event)(TerminalWidgetEvent::Input(
                                committed.as_bytes().to_vec(),
                            )));
                        }
                    }
                    input_method::Event::Closed => {
                        state.preedit = None;
                        shell.request_redraw();
                    }
                }
                shell.capture_event();
            }
            Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                modifiers,
                text,
                ..
            }) if focused => {
                if state.preedit.is_some() {
                    return;
                }
                // Let Ctrl+` / Ctrl+J / Ctrl+Shift+P bubble to workbench shortcuts
                if modifiers.command() {
                    if let Key::Character(c) = key.as_ref() {
                        if c == "`"
                            || (modifiers.shift() && c.eq_ignore_ascii_case("p"))
                            || (!modifiers.shift() && c.eq_ignore_ascii_case("j"))
                        {
                            return;
                        }
                        if c.eq_ignore_ascii_case("v") && !modifiers.alt() {
                            if let Some(pasted) = clipboard.read(ClipboardKind::Standard)
                                && !pasted.is_empty()
                            {
                                let normalized = pasted.replace("\r\n", "\r").replace('\n', "\r");
                                shell.publish((self.on_event)(TerminalWidgetEvent::Input(
                                    normalized.into_bytes(),
                                )));
                            }
                            shell.capture_event();
                            return;
                        }
                        if modifiers.shift() && c.eq_ignore_ascii_case("c") {
                            if let Ok(g) = self.grid.lock() {
                                let txt = g.visible_text();
                                if !txt.is_empty() {
                                    clipboard.write(ClipboardKind::Standard, txt);
                                }
                            }
                            shell.capture_event();
                            return;
                        }
                    }
                }
                if let Some(bytes) = key_to_pty_bytes(key, *modifiers, text.as_deref()) {
                    shell.publish((self.on_event)(TerminalWidgetEvent::Input(bytes)));
                    shell.capture_event();
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        _tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        _viewport: &Rectangle,
        _renderer: &Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(layout.bounds()) {
            mouse::Interaction::Text
        } else {
            mouse::Interaction::None
        }
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let Some(clip) = bounds.intersection(viewport) else {
            return;
        };
        let state = tree.state.downcast_ref::<TermWidgetState>();
        let cell_w = state.char_width();
        let tp = TerminalPalette::for_theme(self.is_dark);

        renderer.fill_quad(
            renderer::Quad {
                bounds,
                ..renderer::Quad::default()
            },
            tp.background,
        );

        let Ok(grid) = self.grid.lock() else {
            return;
        };

        let base_font = mono_font();
        let bold_font = Font {
            weight: iced::font::Weight::Bold,
            ..base_font
        };

        renderer.with_layer(clip, |renderer| {
            for r in 0..grid.rows {
                let y = bounds.y + PAD_Y + r as f32 * LINE_H;
                if y > bounds.y + bounds.height {
                    break;
                }
                let Some(row) = grid.visible_row(r) else {
                    continue;
                };

                // 1) Draw non-default cell backgrounds
                for (c, cell) in row.iter().enumerate() {
                    if cell.wide_cont {
                        continue;
                    }
                    let bg_opt = if cell.style.inverse {
                        Some(
                            cell.style
                                .fg
                                .map(|tc| tp.resolve(to_ansi_color(tc), self.is_dark, cell.style.dim))
                                .unwrap_or(tp.foreground),
                        )
                    } else {
                        cell.style
                            .bg
                            .map(|tc| tp.resolve(to_ansi_color(tc), self.is_dark, false))
                    };
                    if let Some(bg) = bg_opt {
                        let span_cols = if c + 1 < row.len() && row[c + 1].wide_cont { 2.0 } else { 1.0 };
                        renderer.fill_quad(
                            renderer::Quad {
                                bounds: Rectangle {
                                    x: bounds.x + PAD_X + c as f32 * cell_w,
                                    y,
                                    width: span_cols * cell_w,
                                    height: LINE_H,
                                },
                                ..renderer::Quad::default()
                            },
                            bg,
                        );
                    }
                }

                // 2) Batch contiguous runs with identical (fg, bold) for fast GPU rendering
                let mut c = 0usize;
                while c < row.len() {
                    let cell = row[c];
                    if cell.wide_cont || cell.ch == ' ' {
                        c += 1;
                        continue;
                    }
                    let start_c = c;
                    let fg = if cell.style.inverse {
                        tp.background
                    } else {
                        cell.style
                            .fg
                            .map(|tc| tp.resolve(to_ansi_color(tc), self.is_dark, cell.style.dim))
                            .unwrap_or(if cell.style.dim { tp.muted } else { tp.foreground })
                    };
                    let bold = cell.style.bold;
                    let mut run = String::new();
                    while c < row.len() {
                        let cur = row[c];
                        if cur.wide_cont {
                            c += 1;
                            continue;
                        }
                        let cur_fg = if cur.style.inverse {
                            tp.background
                        } else {
                            cur.style
                                .fg
                                .map(|tc| tp.resolve(to_ansi_color(tc), self.is_dark, cur.style.dim))
                                .unwrap_or(if cur.style.dim { tp.muted } else { tp.foreground })
                        };
                        if cur_fg != fg || cur.style.bold != bold {
                            break;
                        }
                        run.push(cur.ch);
                        c += 1;
                    }
                    let trimmed = run.trim_end();
                    if !trimmed.is_empty() {
                        let x = bounds.x + PAD_X + start_c as f32 * cell_w;
                        renderer.fill_text(
                            adv_text::Text {
                                content: trimmed.to_owned(),
                                bounds: Size::new(bounds.width, LINE_H),
                                size: Pixels(FONT_SIZE),
                                line_height: adv_text::LineHeight::Absolute(Pixels(LINE_H)),
                                font: if bold { bold_font } else { base_font },
                                align_x: adv_text::Alignment::Left,
                                align_y: alignment::Vertical::Top,
                                shaping: adv_text::Shaping::Advanced,
                                wrapping: adv_text::Wrapping::None,
                            },
                            Point::new(x, y),
                            fg,
                            clip,
                        );
                    }
                }
            }

            // 3) Draw terminal cursor when at live bottom (scroll_offset == 0)
            if grid.cursor_visible && grid.scroll_offset == 0 {
                let cx = bounds.x + PAD_X + grid.cursor_col as f32 * cell_w;
                let cy = bounds.y + PAD_Y + grid.cursor_row as f32 * LINE_H;
                let focused = self.focused || state.is_focused;
                let cur_color = if focused {
                    tp.cursor.scale_alpha(0.75)
                } else {
                    tp.cursor.scale_alpha(0.30)
                };
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle {
                            x: cx,
                            y: cy + 1.0,
                            width: if focused { 2.0 } else { cell_w },
                            height: LINE_H - 2.0,
                        },
                        ..renderer::Quad::default()
                    },
                    cur_color,
                );
            }
        });

        let _ = Color::TRANSPARENT;
    }
}
