use crate::font_engine::RasterizedText;
use crate::theme::{leaf_dual_radius, flat_surface};
use iced::mouse;
use iced::widget::canvas::{self, Canvas, Geometry, Path, Stroke};
use iced::widget::image::{FilterMethod, Handle as ImageHandle};
use iced::widget::{container, image, stack, text};
use iced::{Alignment, Color, Element, Length, Point, Rectangle, Renderer, Theme};

/// Cached Mac-2x rasterized text bitmap ready for zero-cost frame rendering.
#[derive(Debug, Clone)]
pub struct CachedMacText {
    pub handle: ImageHandle,
    pub logical_width: f32,
    pub logical_height: f32,
}

impl From<RasterizedText> for CachedMacText {
    fn from(r: RasterizedText) -> Self {
        Self {
            handle: ImageHandle::from_rgba(r.pixel_width, r.pixel_height, r.pixels),
            logical_width: r.logical_width,
            logical_height: r.logical_height,
        }
    }
}

impl CachedMacText {
    pub fn view<'a, M: 'a>(&self) -> Element<'a, M> {
        image(self.handle.clone())
            .width(Length::Fixed(self.logical_width))
            .height(Length::Fixed(self.logical_height))
            .content_fit(iced::ContentFit::Contain)
            .filter_method(FilterMethod::Nearest)
            .into()
    }
}

/// Tiny brand dual-leaf dot (`8x8` or `9x9`) replacing generic round bullets.
pub fn leaf_dot<'a, M: 'a>(size: f32, color: Color) -> Element<'a, M> {
    container(iced::widget::space())
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .style(move |_| flat_surface(color, leaf_dual_radius()))
        .into()
}

/// Minimalist context-window circular progress ring drawn natively via `canvas`.
struct ContextArcProgram {
    ratio: f32,
    track: Color,
    accent: Color,
}

impl<M> canvas::Program<M> for ContextArcProgram {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let center = Point::new(bounds.width * 0.5, bounds.height * 0.5);
        let radius = (bounds.width.min(bounds.height) * 0.5 - 2.0).max(2.0);

        let full = Path::circle(center, radius);
        frame.stroke(
            &full,
            Stroke::default().with_width(2.2).with_color(self.track),
        );

        let sweep = (self.ratio.clamp(0.02, 1.0)) * std::f32::consts::TAU;
        let start = -std::f32::consts::FRAC_PI_2;
        let arc = Path::new(|b| {
            b.arc(canvas::path::Arc {
                center,
                radius,
                start_angle: iced::Radians(start),
                end_angle: iced::Radians(start + sweep),
            });
        });
        frame.stroke(
            &arc,
            Stroke::default()
                .with_width(2.2)
                .with_color(self.accent)
                .with_line_cap(canvas::LineCap::Round),
        );

        vec![frame.into_geometry()]
    }
}

pub fn context_ring<'a, M: 'a>(ratio: f32, track: Color, accent: Color) -> Element<'a, M> {
    Canvas::new(ContextArcProgram {
        ratio,
        track,
        accent,
    })
    .width(Length::Fixed(18.0))
    .height(Length::Fixed(18.0))
    .into()
}

/// Editorial 24x24 circular progress ring for the bottom-docked Task Plan panel,
/// showing either a crisp checkmark at 100% completion or centered tabular percent.
pub fn plan_progress_ring<'a, M: 'a>(
    ratio: f32,
    all_done: bool,
    blocked: bool,
    track: Color,
    accent: Color,
    check_hex: &str,
    pct_color: Color,
) -> Element<'a, M> {
    let ring: Element<'a, M> = Canvas::new(ContextArcProgram {
        ratio: if all_done { 1.0 } else { ratio.clamp(0.03, 1.0) },
        track,
        accent,
    })
    .width(Length::Fixed(24.0))
    .height(Length::Fixed(24.0))
    .into();

    let center: Element<'a, M> = if all_done && !blocked {
        container(crate::icons::plan_check_icon(11.0, check_hex))
            .width(Length::Fixed(24.0))
            .height(Length::Fixed(24.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into()
    } else {
        let pct = (ratio.clamp(0.0, 1.0) * 100.0).round() as u32;
        container(text(format!("{pct}")).size(8.5).color(pct_color))
            .width(Length::Fixed(24.0))
            .height(Length::Fixed(24.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into()
    };

    stack![ring, center].into()
}
