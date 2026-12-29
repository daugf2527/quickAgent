//! Shared image context menu for inline media, file previews and the lightbox.
use crate::icons::{UiIcon, ui_icon};
use crate::kernel::DownloadAssetSource;
use crate::state::{AppRuntime, Message};
use crate::state::{ImageMenuAction, LightboxItem};
use crate::theme::{Palette, flat_button, rgba};
use iced::widget::{button, column, container, row, text};
use iced::widget::{canvas, mouse_area, pin};
use iced::{Alignment, Border, Color, Element, Length, Shadow, Vector};

use iced::{Event, Point, Rectangle, Renderer, Theme, mouse};

pub fn target<'a>(
    content: impl Into<Element<'a, Message>>,
    source: DownloadAssetSource,
) -> Element<'a, Message> {
    mouse_area(content)
        .on_right_press(Message::ImageMenu(Some(source)))
        .into()
}

pub fn local<'a>(
    content: impl Into<Element<'a, Message>>,
    item: &LightboxItem,
) -> Element<'a, Message> {
    target(
        content,
        DownloadAssetSource::LocalFile {
            path: item.path.clone(),
            suggested_name: Some(item.title.clone()),
        },
    )
}

// MouseArea only supplies a message, not the pointer position. Observe presses once
// above the scrollable layers, without capturing them or publishing every move.
struct Anchor;

impl canvas::Program<Message> for Anchor {
    type State = ();

    fn update(
        &self,
        _: &mut (),
        event: &Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Option<canvas::Action<Message>> {
        match event {
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                return Some(canvas::Action::publish(Message::ImageMenuAnchor(
                    cursor.position_in(bounds)?,
                )));
            }
            Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                return Some(canvas::Action::publish(Message::PointerPressAnchor(
                    cursor.position_in(bounds)?,
                )));
            }
            _ => {}
        }
        None
    }

    fn draw(
        &self,
        _: &(),
        _: &Renderer,
        _: &Theme,
        _: Rectangle,
        _: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        vec![]
    }
}

pub fn anchor_layer<'a>() -> Element<'a, Message> {
    canvas(Anchor)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

const WIDTH: f32 = 138.0;
const ROW: f32 = 32.0;
const PAD: f32 = 5.0;

fn position(anchor: Point, width: f32, height: f32) -> Point {
    let fit = |at: f32, size: f32, limit: f32| {
        let pos = if at + size + 10.0 <= limit {
            at + 4.0
        } else {
            at - size - 4.0
        };
        pos.clamp(6.0, (limit - size - 6.0).max(6.0))
    };
    Point::new(
        fit(anchor.x, WIDTH, width),
        fit(anchor.y, ROW * 3.0 + PAD * 2.0, height),
    )
}

pub fn popup<'a>(app: &AppRuntime, p: Palette) -> Element<'a, Message> {
    let at = position(app.image_menu_anchor, app.window_width, app.window_height);
    let fg = rgba(p.ink_1);
    let entry = |label: &'static str, icon, action| {
        button(
            row![
                ui_icon(icon, 14.0, rgba(p.ink_2)),
                text(label)
                    .size(12.5)
                    .shaping(text::Shaping::Advanced)
                    .color(fg)
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .height(ROW)
        .padding([7, 11])
        .style(flat_button(
            Color::TRANSPARENT,
            p.bg_tint_hover,
            fg,
            6.0.into(),
        ))
        .on_press(Message::ImageMenuAction(action))
    };
    let menu = container(column![
        entry("复制", UiIcon::Copy, ImageMenuAction::Copy),
        entry("下载", UiIcon::Download, ImageMenuAction::Download),
        entry("复制地址", UiIcon::Paperclip, ImageMenuAction::Address),
    ])
    .padding(PAD)
    .width(WIDTH)
    .style(move |_| container::Style {
        background: Some(p.bg_paper.into()),
        border: Border {
            color: rgba(p.ink_4).scale_alpha(0.3),
            width: 1.0,
            radius: 10.0.into(),
        },
        shadow: Shadow {
            color: Color::BLACK.scale_alpha(0.16),
            offset: Vector::new(0.0, 5.0),
            blur_radius: 16.0,
        },
        ..Default::default()
    });
    mouse_area(pin(menu).x(at.x).y(at.y))
        .on_press(Message::ImageMenu(None))
        .on_right_press(Message::ImageMenu(None))
        .on_scroll(|_| Message::ImageMenu(None))
        .interaction(mouse::Interaction::Idle)
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn image_menu_stays_in_window() {
        assert_eq!(
            position(Point::new(30.0, 40.0), 640.0, 480.0),
            Point::new(34.0, 44.0)
        );
        let at = position(Point::new(639.0, 477.0), 640.0, 480.0);
        assert!(at.x + WIDTH < 639.0 && at.y + ROW * 3.0 + PAD * 2.0 < 477.0);
    }
}
