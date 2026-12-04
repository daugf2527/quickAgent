use super::Msg;
use crate::package::{Align, Shape, Slide, Visual};
use iced::advanced::mouse::{Click, click};
use iced::widget::canvas;
use iced::{Color, Event, Pixels, Point, Rectangle, Renderer, Size, Theme, alignment, mouse};
use quickagent_iced_sdk::theme;

pub(super) fn rgb(c: u32) -> Color {
    Color::from_rgb8((c >> 16) as u8, (c >> 8) as u8, c as u8)
}
pub(super) fn rect(s: &Shape, sz: Size) -> Rectangle {
    Rectangle {
        x: s.xywh[0] * sz.width,
        y: s.xywh[1] * sz.height,
        width: s.xywh[2] * sz.width,
        height: s.xywh[3] * sz.height,
    }
}

fn ellipse(r: Rectangle) -> canvas::Path {
    canvas::Path::new(|p| {
        let center = Point::new(r.center_x(), r.center_y());
        for i in 0..48 {
            let angle = i as f32 * std::f32::consts::TAU / 48.;
            let point = Point::new(
                center.x + angle.cos() * r.width / 2.,
                center.y + angle.sin() * r.height / 2.,
            );
            if i == 0 {
                p.move_to(point);
            } else {
                p.line_to(point);
            }
        }
        p.close();
    })
}
pub(super) struct Paint<'a> {
    pub slide: &'a Slide,
    pub selected: Option<usize>,
    pub editing: Option<usize>,
    pub base_width: f32,
    pub interactive: bool,
}

impl Paint<'_> {
    fn resize_handle(&self, size: Size) -> Option<(usize, Rectangle)> {
        let index = self.selected.filter(|&i| self.editing != Some(i))?;
        let shape = self.slide.shapes.get(index).filter(|s| s.text_box)?;
        let clip = rect(shape, size).intersection(&Rectangle::with_size(size))?;
        Some((
            index,
            Rectangle::new(
                Point::new(clip.x + clip.width - 9., clip.y + clip.height - 9.),
                Size::new(9., 9.),
            ),
        ))
    }
}

pub(super) fn font_px(shape: &Shape, width: f32, base_width: f32) -> f32 {
    (shape.size * 12_700. / base_width * width).clamp(1., 320.)
}

#[derive(Default)]
pub(super) struct Pointer {
    click: Option<Click>,
    drag: Option<Drag>,
}

struct Drag {
    index: usize,
    start: Point,
    original: [f32; 4],
    resize: bool,
    changed: bool,
}

impl canvas::Program<Msg> for Paint<'_> {
    type State = Pointer;

    fn update(
        &self,
        state: &mut Pointer,
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Msg>> {
        if !self.interactive {
            return None;
        }
        let local = cursor.position_from(bounds.position());
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let p = cursor.position_in(bounds)?;
                state.drag = None;
                let corner = self
                    .resize_handle(bounds.size())
                    .filter(|(_, h)| h.contains(p));
                let index = corner.map(|(i, _)| i).or_else(|| {
                    self.slide
                        .shapes
                        .iter()
                        .rposition(|s| rect(s, bounds.size()).contains(p))
                });
                let Some(index) = index else {
                    state.click = None;
                    return Some(canvas::Action::publish(Msg::CanvasSelection(None)).and_capture());
                };
                let shape = &self.slide.shapes[index];
                let click = Click::new(p, mouse::Button::Left, state.click);
                if corner.is_none()
                    && self.selected == Some(index)
                    && shape.text_box
                    && click.kind() == click::Kind::Double
                {
                    state.click = None;
                    return Some(canvas::Action::publish(Msg::EditText).and_capture());
                }
                state.click = Some(click);
                if shape.text_box && self.editing != Some(index) {
                    state.drag = Some(Drag {
                        index,
                        start: p,
                        original: shape.xywh,
                        resize: corner.is_some(),
                        changed: false,
                    });
                }
                Some(canvas::Action::publish(Msg::CanvasSelection(Some(index))).and_capture())
            }
            Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let drag = state.drag.as_mut()?;
                let p = local?;
                if !drag.changed && p.distance(drag.start) < 4. {
                    return None;
                }
                state.click = None;
                let begin = !drag.changed;
                drag.changed = true;
                let dx = (p.x - drag.start.x) / bounds.width;
                let dy = (p.y - drag.start.y) / bounds.height;
                let mut xywh = drag.original;
                if drag.resize {
                    xywh[2] = (xywh[2] + dx).clamp(0.03, (1. - xywh[0]).max(0.03));
                    xywh[3] = (xywh[3] + dy).clamp(0.03, (1. - xywh[1]).max(0.03));
                } else {
                    xywh[0] = (xywh[0] + dx).clamp((0.03 - xywh[2]).min(0.), 0.97);
                    xywh[1] = (xywh[1] + dy).clamp((0.03 - xywh[3]).min(0.), 0.97);
                }
                Some(canvas::Action::publish(Msg::Transform(drag.index, xywh, begin)).and_capture())
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                state.drag.take();
                None
            }
            Event::Window(iced::window::Event::Unfocused) => {
                *state = Pointer::default();
                None
            }
            _ => None,
        }
    }

    fn mouse_interaction(
        &self,
        state: &Pointer,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if !self.interactive {
            return mouse::Interaction::None;
        }
        if let Some(drag) = &state.drag {
            return if drag.resize {
                mouse::Interaction::ResizingDiagonallyDown
            } else {
                mouse::Interaction::Grabbing
            };
        }
        let Some(p) = cursor.position_in(bounds) else {
            return mouse::Interaction::None;
        };
        if self
            .resize_handle(bounds.size())
            .is_some_and(|(_, handle)| handle.contains(p))
        {
            return mouse::Interaction::ResizingDiagonallyDown;
        }
        if self
            .slide
            .shapes
            .iter()
            .rev()
            .find(|s| rect(s, bounds.size()).contains(p))
            .is_some_and(|s| s.text_box)
        {
            return mouse::Interaction::Grab;
        }
        mouse::Interaction::None
    }

    fn draw(
        &self,
        _: &Pointer,
        renderer: &Renderer,
        _: &Theme,
        bounds: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let sz = bounds.size();
        let mut f = canvas::Frame::new(renderer, sz);
        f.fill_rectangle(Point::ORIGIN, sz, rgb(self.slide.background));
        for (i, s) in self.slide.shapes.iter().enumerate() {
            let r = rect(s, sz);
            let Some(clip) = r.intersection(&Rectangle::with_size(sz)) else {
                continue;
            };
            if clip.width < 1. || clip.height < 1. {
                continue;
            }
            let pos = Point::new(r.x, r.y);
            match &s.visual {
                Visual::Rect => {
                    if let Some(c) = s.fill {
                        f.fill_rectangle(pos, r.size(), rgb(c));
                    }
                }
                Visual::Oval => {
                    if let Some(c) = s.fill {
                        f.fill(&ellipse(r), rgb(c));
                    }
                }
                Visual::Image(h) => f.draw_image(r, h),
                Visual::Unsupported => {
                    f.fill_rectangle(clip.position(), clip.size(), rgb(0xe5e9ed));
                    f.stroke_rectangle(
                        clip.position(),
                        clip.size(),
                        canvas::Stroke::default().with_color(rgb(0x6f8396)),
                    );
                    if clip.width > 89. && clip.height > 18. {
                        f.fill_text(canvas::Text {
                            content: "Web preview".into(),
                            position: Point::new(clip.x + 5., clip.y + 3.),
                            size: Pixels(11.),
                            color: rgb(0x2a4359),
                            ..Default::default()
                        });
                    }
                }
            }
            if !s.text.is_empty() && s.text_box && self.editing != Some(i) {
                let px = font_px(s, sz.width, self.base_width);
                let (ax, x) = match s.align {
                    Align::Left => (iced::widget::text::Alignment::Left, 0.),
                    Align::Center => (iced::widget::text::Alignment::Center, r.width / 2.),
                    Align::Right => (iced::widget::text::Alignment::Right, r.width),
                };
                let content = if s.bullets {
                    s.text
                        .lines()
                        .map(|l| format!("•  {l}"))
                        .collect::<Vec<_>>()
                        .join("\n")
                } else {
                    s.text.clone()
                };
                f.with_clip(clip, |f| {
                    f.fill_text(canvas::Text {
                        content,
                        position: Point::new(r.x + x, r.y),
                        max_width: r.width,
                        size: Pixels(px),
                        color: rgb(s.fg),
                        align_x: ax,
                        align_y: alignment::Vertical::Top,
                        font: if s.bold {
                            theme::bold_font()
                        } else {
                            theme::ui_font()
                        },
                        shaping: iced::widget::text::Shaping::Advanced,
                        ..Default::default()
                    });
                });
            }
            if self.selected == Some(i) {
                f.stroke_rectangle(
                    clip.position(),
                    clip.size(),
                    canvas::Stroke::default()
                        .with_width(1.)
                        .with_color(rgb(0x15836e)),
                );
            }
        }
        if let Some((_, handle)) = self.resize_handle(sz) {
            f.fill_rectangle(handle.position(), handle.size(), rgb(0x15836e));
        }
        vec![f.into_geometry()]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::widget::canvas::Program;

    #[test]
    fn canvas_pointer_selects_moves_and_resizes_a_text_box() {
        let mut deck = crate::package::Deck::new();
        deck.slides[0].shapes.push(Shape::text_box());
        let paint = Paint {
            slide: &deck.slides[0],
            selected: Some(0),
            editing: None,
            base_width: deck.width,
            interactive: true,
        };
        let bounds = Rectangle::new(Point::new(70., 90.), Size::new(800., 450.));
        let r = rect(&paint.slide.shapes[0], bounds.size());
        let mut state = Pointer::default();
        let to_cursor =
            |p: Point| mouse::Cursor::Available(Point::new(p.x + bounds.x, p.y + bounds.y));
        let press = Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left));
        let release = Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left));
        for resize in [false, true] {
            let p = if resize {
                paint.resize_handle(bounds.size()).unwrap().1.center()
            } else {
                r.center()
            };
            let (message, _, _) = paint
                .update(&mut state, &press, bounds, to_cursor(p))
                .unwrap()
                .into_inner();
            assert!(matches!(message, Some(Msg::CanvasSelection(Some(0)))));
            let q = Point::new(p.x + 40., p.y + 45.);
            let c = to_cursor(q);
            let movement = Event::Mouse(mouse::Event::CursorMoved {
                position: c.position().unwrap(),
            });
            let (message, _, _) = paint
                .update(&mut state, &movement, bounds, c)
                .unwrap()
                .into_inner();
            let Some(Msg::Transform(0, edited, true)) = message else {
                panic!("missing drag edit")
            };
            let original = paint.slide.shapes[0].xywh;
            let i = if resize { 2 } else { 0 };
            assert!((edited[i] - original[i] - 0.05).abs() < 0.001);
            assert!((edited[i + 1] - original[i + 1] - 0.10).abs() < 0.001);
            assert!(paint.update(&mut state, &release, bounds, c).is_none());
            assert!(state.drag.is_none());
        }
    }
}
