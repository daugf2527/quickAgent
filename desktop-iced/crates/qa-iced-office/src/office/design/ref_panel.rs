//! Floating Reference Photo Card overlaid on Design Studio's canvas stage:
//! supports one-click Grayscale value view, 3x3 / portrait proportion grid,
//! opacity slider, resize +/-, and quick swap/close without cluttering layers.

use crate::state::{DesignMessage, DesignStudioState, Message};
use crate::theme::{Palette, flat_button, flat_surface, rgba};
use crate::views::{mono_font, semibold_font, ui_font};
use iced::widget::{button, canvas, column, container, image, row, slider, space, stack, text};
use iced::{Alignment, Border, Color, Element, Length, Padding, Point, Rectangle, Renderer, Theme, mouse};

struct RefGridOverlay;

impl canvas::Program<Message> for RefGridOverlay {
    type State = ();

    fn draw(
        &self,
        _state: &Self::State,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let mut frame = canvas::Frame::new(renderer, bounds.size());
        let w = bounds.width;
        let h = bounds.height;
        // Center vertical + horizontal axes (amber)
        let center_c = Color::from_rgba8(245, 158, 11, 0.72);
        let third_c = Color::from_rgba8(14, 165, 233, 0.56);
        let mut dashed_center = canvas::Stroke::default().with_color(center_c).with_width(1.1);
        dashed_center.line_dash = canvas::LineDash {
            segments: &[5.0, 4.0],
            offset: 0,
        };
        frame.stroke(
            &canvas::Path::line(Point::new(w * 0.5, 0.0), Point::new(w * 0.5, h)),
            dashed_center,
        );
        frame.stroke(
            &canvas::Path::line(Point::new(0.0, h * 0.5), Point::new(w, h * 0.5)),
            dashed_center,
        );
        // Rule-of-thirds / 三庭 horizontal & vertical guides (cyan)
        for k in [1.0 / 3.0, 2.0 / 3.0] {
            frame.stroke(
                &canvas::Path::line(Point::new(w * k, 0.0), Point::new(w * k, h)),
                canvas::Stroke::default().with_color(third_c).with_width(0.9),
            );
            frame.stroke(
                &canvas::Path::line(Point::new(0.0, h * k), Point::new(w, h * k)),
                canvas::Stroke::default().with_color(third_c).with_width(0.9),
            );
        }
        vec![frame.into_geometry()]
    }
}

fn mini_btn<'a>(
    label: &'static str,
    active: bool,
    p: Palette,
    msg: Message,
) -> Element<'a, Message> {
    let fg = if active { rgba(p.brand_deep) } else { rgba(p.ink_2) };
    let bg = if active { p.brand_soft } else { p.bg_tint_solid };
    button(
        text(label)
            .size(10.0)
            .font(if active { semibold_font() } else { ui_font() })
            .shaping(text::Shaping::Advanced)
            .color(fg),
    )
    .padding([2, 6])
    .style(flat_button(bg, p.bg_tint_hover, rgba(p.ink_1), 5.0.into()))
    .on_press(msg)
    .into()
}

pub(super) fn view_reference_overlay<'a>(
    st: &'a DesignStudioState,
    p: Palette,
) -> Option<Element<'a, Message>> {
    let rf = &st.ref_image;
    if !rf.open {
        return None;
    }
    let handle = if rf.grayscale {
        rf.gray_handle.as_ref().or(rf.color_handle.as_ref())
    } else {
        rf.color_handle.as_ref()
    }?;

    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let border_c = rgba(p.ink_4).scale_alpha(0.35);

    let panel_w = rf.panel_width.clamp(140.0, 440.0);
    let aspect = if rf.width > 0 && rf.height > 0 {
        (rf.height as f32 / rf.width as f32).clamp(0.4, 2.2)
    } else {
        1.0
    };
    let img_h = (panel_w * aspect).clamp(90.0, 420.0);

    let title = if rf.label.is_empty() {
        "参考图".to_owned()
    } else {
        rf.label.clone()
    };

    let header = row![
        text(title)
            .size(10.5)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(ink1)
            .width(Length::Fill),
        mini_btn(
            "灰度",
            rf.grayscale,
            p,
            Message::Design(DesignMessage::ToggleReferenceGrayscale),
        ),
        mini_btn(
            "网格",
            rf.show_grid,
            p,
            Message::Design(DesignMessage::ToggleReferenceGrid),
        ),
        mini_btn(
            "-",
            false,
            p,
            Message::Design(DesignMessage::AdjustReferenceWidth(-36.0)),
        ),
        mini_btn(
            "+",
            false,
            p,
            Message::Design(DesignMessage::AdjustReferenceWidth(36.0)),
        ),
        mini_btn(
            "换图",
            false,
            p,
            Message::Design(DesignMessage::PickReferenceImage),
        ),
        mini_btn(
            "×",
            false,
            p,
            Message::Design(DesignMessage::ToggleReferencePanel),
        ),
    ]
    .spacing(3)
    .align_y(Alignment::Center);

    let img_widget: Element<'a, Message> = image(handle.clone())
        .width(Length::Fixed(panel_w))
        .height(Length::Fixed(img_h))
        .opacity(rf.opacity)
        .into();

    let preview: Element<'a, Message> = if rf.show_grid {
        stack![
            img_widget,
            canvas(RefGridOverlay)
                .width(Length::Fixed(panel_w))
                .height(Length::Fixed(img_h)),
        ]
        .into()
    } else {
        img_widget
    };

    let footer = row![
        text(format!("透明 {:.0}%", rf.opacity * 100.0))
            .size(9.8)
            .font(mono_font())
            .color(ink2),
        slider(0.25..=1.0, rf.opacity, |v| {
            Message::Design(DesignMessage::SetReferenceOpacity(v))
        })
        .step(0.05_f32)
        .width(Length::Fill),
        mini_btn(
            "清空",
            false,
            p,
            Message::Design(DesignMessage::ClearReferenceImage),
        ),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    let card = container(column![header, preview, footer].spacing(5))
        .width(Length::Fixed(panel_w + 14.0))
        .padding(Padding::from([6, 7]))
        .style(move |_| {
            flat_surface(p.bg_paper, 10.0.into()).border(Border {
                color: border_c,
                width: 1.0,
                radius: 10.0.into(),
            })
        });

    Some(
        container(
            row![space::horizontal(), card]
                .width(Length::Fill)
                .align_y(Alignment::Start),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding::from([28, 14]))
        .into(),
    )
}
