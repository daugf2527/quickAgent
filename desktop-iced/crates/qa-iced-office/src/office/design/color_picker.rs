//! Interactive Krita-style 2D HSV Saturation-Value Square + Rainbow Hue Strip.

use crate::state::{DesignMessage, Message, hsv_to_rgb};
use crate::theme::Palette;
use iced::widget::canvas;
use iced::{Color, Element, Length, Point, Rectangle, Renderer, Size, Theme, mouse};

#[derive(Debug, Default)]
pub struct ColorPickerInteraction {
    dragging_sv: bool,
    dragging_hue: bool,
}

struct HsvPickerProgram {
    hsv: [f32; 3],
    dark: bool,
}

impl HsvPickerProgram {
    fn sv_rect(bounds: Rectangle) -> Rectangle {
        let hue_h = 16.0;
        let gap = 8.0;
        Rectangle {
            x: 0.0,
            y: 0.0,
            width: bounds.width.max(20.0),
            height: (bounds.height - hue_h - gap).max(40.0),
        }
    }

    fn hue_rect(bounds: Rectangle) -> Rectangle {
        let sv = Self::sv_rect(bounds);
        Rectangle {
            x: 0.0,
            y: sv.height + 8.0,
            width: bounds.width.max(20.0),
            height: 16.0,
        }
    }

    fn pick_sv(&self, pos: Point, sv: Rectangle) -> Message {
        let s = ((pos.x - sv.x) / sv.width).clamp(0.0, 1.0);
        let v = (1.0 - (pos.y - sv.y) / sv.height).clamp(0.0, 1.0);
        Message::Design(DesignMessage::SetHsv {
            h: self.hsv[0],
            s,
            v,
        })
    }

    fn pick_hue(&self, pos: Point, hr: Rectangle) -> Message {
        let h = (((pos.x - hr.x) / hr.width).clamp(0.0, 0.999) * 360.0).clamp(0.0, 359.5);
        Message::Design(DesignMessage::SetHsv {
            h,
            s: self.hsv[1],
            v: self.hsv[2],
        })
    }
}

impl canvas::Program<Message> for HsvPickerProgram {
    type State = ColorPickerInteraction;

    fn update(
        &self,
        state: &mut Self::State,
        event: &canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        let sv = Self::sv_rect(bounds);
        let hr = Self::hue_rect(bounds);
        match event {
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                let pos = cursor.position_in(bounds)?;
                if sv.contains(pos) {
                    state.dragging_sv = true;
                    state.dragging_hue = false;
                    return Some(canvas::Action::publish(self.pick_sv(pos, sv)).and_capture());
                }
                if hr.contains(pos) {
                    state.dragging_hue = true;
                    state.dragging_sv = false;
                    return Some(canvas::Action::publish(self.pick_hue(pos, hr)).and_capture());
                }
                None
            }
            canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) => {
                let pos = cursor.position_in(bounds)?;
                if state.dragging_sv {
                    return Some(canvas::Action::publish(self.pick_sv(pos, sv)).and_capture());
                }
                if state.dragging_hue {
                    return Some(canvas::Action::publish(self.pick_hue(pos, hr)).and_capture());
                }
                None
            }
            canvas::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                if state.dragging_sv || state.dragging_hue {
                    state.dragging_sv = false;
                    state.dragging_hue = false;
                    return Some(canvas::Action::capture());
                }
                None
            }
            _ => None,
        }
    }

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let sv = Self::sv_rect(bounds);
        let hr = Self::hue_rect(bounds);

        // 1. 2D Saturation-Value smooth tile grid
        let cols = 22usize;
        let rows = 16usize;
        let cw = sv.width / cols as f32;
        let ch = sv.height / rows as f32;
        for row in 0..rows {
            let v = 1.0 - (row as f32 + 0.5) / rows as f32;
            for col in 0..cols {
                let s = (col as f32 + 0.5) / cols as f32;
                let c = hsv_to_rgb(self.hsv[0], s, v);
                frame.fill_rectangle(
                    Point::new(sv.x + col as f32 * cw, sv.y + row as f32 * ch),
                    Size::new(cw + 0.75, ch + 0.75),
                    Color::from_rgb8(c.r, c.g, c.b),
                );
            }
        }
        let border_c = if self.dark {
            Color::from_rgba8(255, 255, 255, 0.16)
        } else {
            Color::from_rgba8(15, 23, 42, 0.16)
        };
        frame.stroke(
            &canvas::Path::rectangle(sv.position(), sv.size()),
            canvas::Stroke::default().with_color(border_c).with_width(1.0),
        );

        // Active S-V picker reticle
        let rx = sv.x + self.hsv[1].clamp(0.0, 1.0) * sv.width;
        let ry = sv.y + (1.0 - self.hsv[2].clamp(0.0, 1.0)) * sv.height;
        frame.stroke(
            &canvas::Path::circle(Point::new(rx, ry), 6.0),
            canvas::Stroke::default()
                .with_color(Color::from_rgba8(0, 0, 0, 0.65))
                .with_width(2.2),
        );
        frame.stroke(
            &canvas::Path::circle(Point::new(rx, ry), 5.0),
            canvas::Stroke::default()
                .with_color(Color::WHITE)
                .with_width(1.8),
        );

        // 2. Full-spectrum Rainbow Hue strip
        let h_steps = 36usize;
        let hw = hr.width / h_steps as f32;
        for i in 0..h_steps {
            let hue = (i as f32 / h_steps as f32) * 360.0;
            let c = hsv_to_rgb(hue, 1.0, 1.0);
            frame.fill_rectangle(
                Point::new(hr.x + i as f32 * hw, hr.y),
                Size::new(hw + 0.75, hr.height),
                Color::from_rgb8(c.r, c.g, c.b),
            );
        }
        frame.stroke(
            &canvas::Path::rectangle(hr.position(), hr.size()),
            canvas::Stroke::default().with_color(border_c).with_width(1.0),
        );

        // Active Hue thumb
        let hx = hr.x + (self.hsv[0].rem_euclid(360.0) / 360.0) * hr.width;
        let thumb = Rectangle::new(Point::new(hx - 3.0, hr.y - 1.5), Size::new(6.0, hr.height + 3.0));
        frame.fill_rectangle(thumb.position(), thumb.size(), Color::WHITE);
        frame.stroke(
            &canvas::Path::rectangle(thumb.position(), thumb.size()),
            canvas::Stroke::default()
                .with_color(Color::from_rgba8(15, 23, 42, 0.75))
                .with_width(1.4),
        );

        vec![frame.into_geometry()]
    }

    fn mouse_interaction(
        &self,
        _state: &Self::State,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> mouse::Interaction {
        if cursor.position_in(bounds).is_some() {
            mouse::Interaction::Crosshair
        } else {
            mouse::Interaction::default()
        }
    }
}

pub fn view_hsv_color_picker<'a>(hsv: [f32; 3], p: Palette, height: f32) -> Element<'a, Message> {
    canvas::Canvas::new(HsvPickerProgram {
        hsv,
        dark: p.bg_paper.r < 0.5,
    })
    .width(Length::Fill)
    .height(Length::Fixed(height))
    .into()
}
