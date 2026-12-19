//! Full-width weather: light behind the text, falling rain above the transcript.
mod paper;
mod sky;
pub fn is_active(app: &AppRuntime) -> bool {
    sky::active_scene(app).is_some()
}
pub fn view(app: &AppRuntime) -> Element<'static, Message> {
    sky::view(app)
}
use crate::state::{AppRuntime, Message};
use crate::weather::Scene;
use iced::widget::{
    canvas::{self, Canvas, Frame, Geometry, Path, Stroke},
    space,
};
use iced::{Color, Element, Length, Point, Rectangle, Renderer, Theme};

// Fractions of the pane, shared with the stretched software texture. Give the
// sidebar and composer a longer transition than the top and outer edge.
const SIDEBAR_FADE: f32 = 0.23;
const OUTER_FADE: f32 = 0.16;
const COMPOSER_FADE: f32 = 0.32;

fn smooth_fade(distance: f32, width: f32) -> f32 {
    let t = (distance / width).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

// Rain belongs to the transcript viewport, not the scrollable content. Its
// bounds follow the actual composer height and it never handles input events.
struct Rain {
    phase: f32,
    dark: bool,
}

fn streak(index: usize, phase: f32, w: f32, h: f32) -> (Point, Point, f32) {
    // A deterministic, staggered field. Integer speeds keep every trajectory
    // continuous when the shared weather clock wraps from 1 back to 0.
    let seed = (index + 1) as f32;
    let depth = (seed * 0.414_214).fract();
    let progress = (seed * 0.569_84 + phase * if depth > 0.72 { 2. } else { 1. }).fract();
    let len = 12. + depth * 16.;
    let y = progress * (h - len);
    let x = (seed * 0.754_878 - y * 0.12 / w).rem_euclid(1.0);
    let fade = (progress.min(1. - progress) * 12.).min(1.);
    // Let individual streaks reach further into the margins than the wash.
    let sides = smooth_fade(x, SIDEBAR_FADE * 0.5) * smooth_fade(1. - x, OUTER_FADE * 0.5);
    let alpha = (0.16 + 0.115 * depth) * fade * sides;
    let start = Point::new(x * w, y);
    let end = Point::new(start.x - len * 0.12, y + len);
    (start, end, alpha)
}

impl canvas::Program<Message> for Rain {
    type State = ();
    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        b: Rectangle,
        _: iced::mouse::Cursor,
    ) -> Vec<Geometry> {
        if b.height < 40. || b.width < 32. {
            return vec![];
        }
        let mut frame = Frame::new(renderer, b.size());
        let count = (b.width * b.height / 6400.).clamp(16., 152.) as usize;
        for i in 0..count {
            let (start, end, alpha) = streak(i, self.phase, b.width, b.height);
            let color = if self.dark {
                Color::from_rgba(0.50, 0.70, 0.86, alpha * 0.64)
            } else {
                Color::from_rgba(0.18, 0.44, 0.68, alpha)
            };
            frame.stroke(
                &Path::line(start, end),
                Stroke::default().with_color(color).with_width(1.),
            );
        }
        vec![frame.into_geometry()]
    }
}

pub fn rainfall(app: &AppRuntime) -> Element<'static, Message> {
    if app.snow.enabled || app.weather.effect() != Scene::Rain {
        return space().width(0).height(0).into();
    }
    Canvas::new(Rain {
        phase: app.weather.ui.phase,
        dark: app.tone.is_dark(),
    })
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rain_crosses_the_reading_area_without_a_dead_zone() {
        for phase in [0., 0.25, 0.5, 0.975] {
            let mut center = 0;
            for i in 0..72 {
                let (start, end, alpha) = streak(i, phase, 960., 640.);
                assert!(start.y >= 0. && end.y <= 640.);
                if (192.0..768.0).contains(&start.x) {
                    assert!(alpha <= 0.275);
                    if alpha > 0.15 {
                        center += 1;
                    }
                }
            }
            assert!(center > 20);
        }
    }
}
