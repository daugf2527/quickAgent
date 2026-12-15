//! Full-width fine rain and quiet margin lighting for the other weather scenes.
use crate::state::{AppRuntime, Message};
use crate::weather::Scene;
use iced::widget::{
    canvas::{self, Canvas, Frame, Geometry, Path, Stroke},
    row, space,
};
use iced::{Color, Element, Length, Point, Rectangle, Renderer, Theme};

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
    let len = 9. + depth * 12.;
    let y = progress * (h - len);
    let x = (seed * 0.754_878 - y * 0.12 / w).rem_euclid(1.0);
    let edge = (1. - x.min(1. - x) * 5.).max(0.);
    let fade = (progress.min(1. - progress) * 12.).min(1.);
    let alpha = (0.11 + 0.055 * depth + 0.10 * edge * edge) * fade;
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
        let count = (b.width * b.height / 8500.).clamp(12., 104.) as usize;
        for i in 0..count {
            let (start, end, alpha) = streak(i, self.phase, b.width, b.height);
            let color = if self.dark {
                Color::from_rgba(0.46, 0.65, 0.78, alpha * 0.55)
            } else {
                Color::from_rgba(0.23, 0.53, 0.74, alpha)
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
    fn rain_crosses_the_reading_area_at_reduced_contrast() {
        for phase in [0., 0.25, 0.5, 0.975] {
            let mut center = 0;
            for i in 0..72 {
                let (start, end, alpha) = streak(i, phase, 960., 640.);
                assert!(start.y >= 0. && end.y <= 640.);
                if (192.0..768.0).contains(&start.x) {
                    assert!(alpha <= 0.165);
                    if alpha > 0.08 {
                        center += 1;
                    }
                }
            }
            assert!(center > 20);
        }
    }
}

struct Margin {
    scene: Scene,
    dark: bool,
    right: bool,
    top: f32,
}
impl canvas::Program<Message> for Margin {
    type State = ();
    fn draw(
        &self,
        _: &(),
        renderer: &Renderer,
        _: &Theme,
        b: Rectangle,
        _: iced::mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut f = Frame::new(renderer, b.size());
        let h = b.height - self.top - 92.;
        let w = b.width;
        if h <= 40. || w < 8. {
            return vec![];
        }
        let x = |n: f32| if self.right { w - n } else { n };
        let tint = |a| match self.scene {
            Scene::Clear => Color::from_rgba(1., 0.69, 0.29, a),
            _ if self.dark => Color::from_rgba(0.69, 0.83, 0.96, a),
            _ => Color::from_rgba(0.23, 0.53, 0.74, a),
        };
        // A few translucent washes, no moving clouds over text or flashes in dark mode.
        let glow = self.scene == Scene::Clear;
        for i in 0..16 {
            let k = i as f32 / 16.;
            let y = self.top
                + h * if glow {
                    0.13
                } else if self.right {
                    0.33
                } else {
                    0.62
                };
            let pt = Point::new(x(-10.), y);
            let r = (w + 9.) * (1. - k * 0.85);
            f.fill(&Path::circle(pt, r), tint(if glow { 0.015 } else { 0.009 }));
        }
        if !glow {
            let shift = if self.right { 0.33 } else { 0.62 };
            for i in 0..4 {
                let y = self.top + shift * h + i as f32 * 7. - 11.;
                let len = w * (0.54 + 0.13 * (i % 3) as f32);
                let path = Path::new(|p| {
                    p.move_to(Point::new(x(3.), y));
                    if self.scene == Scene::Cloud {
                        p.quadratic_curve_to(
                            Point::new(x(len * 0.52), y - 9.),
                            Point::new(x(len), y),
                        );
                    } else {
                        p.line_to(Point::new(x(len), y));
                    }
                });
                f.stroke(
                    &path,
                    Stroke::default().with_color(tint(0.16)).with_width(1.4),
                );
            }
        }
        vec![f.into_geometry()]
    }
}

pub fn view(app: &AppRuntime, hero: bool) -> Element<'static, Message> {
    let scene = app.weather.effect();
    if matches!(scene, Scene::Off | Scene::Snow | Scene::Auto | Scene::Rain) {
        return space().width(0).height(0).into();
    }
    let edge = |right| {
        Canvas::new(Margin {
            scene,
            right,
            dark: app.tone.is_dark(),
            top: if hero { 12. } else { 54. },
        })
        .width(Length::FillPortion(1))
        .height(Length::Fill)
    };
    row![
        edge(false),
        space::horizontal().width(Length::FillPortion(18)),
        edge(true)
    ]
    .height(Length::Fill)
    .width(Length::Fill)
    .into()
}
