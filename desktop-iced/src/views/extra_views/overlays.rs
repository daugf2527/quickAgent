//! SSH Workbench, Office Studio Hub, Skills & Plugins Workbench,
//! plus all Modal overlays (`Settings`, `ChatHistory`, `Workspace`, `Memory`,
//! `ProjectNotes`, `ConfirmDialog`, and floating `Toasts`) in Pure-Paper Flat Poster style.

use crate::icons::{
    UiIcon, ui_icon,
};
use crate::state::*;
use crate::theme::*;
use crate::views::typography::{self as typo, TitleLevel};
use crate::views::{
    bold_font, mono_font, semibold_font,
};
use crate::widgets::leaf_dot;
use iced::widget::{button, column, container, image as iced_image, row, space, text};
use iced::{Alignment, Color, ContentFit, Element, Length, Padding};


pub fn view_confirm_overlay<'a>(app: &'a AppRuntime, p: Palette) -> Option<Element<'a, Message>> {
    let dlg = app.confirm_dialog.as_ref()?;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let coral = rgba(p.coral);

    let card = container(
        column![
            row![
                typo::title(dlg.title.clone(), TitleLevel::H3, p),
                space::horizontal(),
                button(ui_icon(UiIcon::Close, 15.0, ink3))
                    .padding(4)
                    .style(ghost_button(ink3, ink1))
                    .on_press(Message::CancelConfirm),
            ]
            .align_y(Alignment::Center),
            typo::body(dlg.body.clone(), p),
            row![
                space::horizontal(),
                button(
                    text("取消")
                        .size(12.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                )
                .padding([8, 16])
                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, capsule_cut_radius()))
                .on_press(Message::CancelConfirm),
                button(
                    text(dlg.confirm_label.clone())
                        .size(12.5)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(Color::WHITE),
                )
                .padding([8, 18])
                .style(flat_button(coral, ink1, Color::WHITE, leaf_dual_radius()))
                .on_press(Message::ExecuteConfirm),
            ]
            .spacing(10),
        ]
        .spacing(14),
    )
    .width(Length::Fixed(420.0))
    .padding(Padding::from([20, 24]))
    .style(move |_| flat_surface(p.bg_paper, 22.0.into()));

    Some(
        container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(|_| flat_surface(Color::from_rgba8(14, 24, 21, 0.36), 0.0.into()))
            .into(),
    )
}

pub fn view_toasts<'a>(app: &'a AppRuntime, p: Palette) -> Option<Element<'a, Message>> {
    if app.toasts.is_empty() {
        return None;
    }
    let mut col = column![].spacing(8).align_x(Alignment::End);
    for t in &app.toasts {
        let bg = if t.is_error { p.coral_soft } else { p.brand_soft };
        let fg = if t.is_error {
            rgba(p.coral)
        } else {
            rgba(p.brand_deep)
        };
        let main_btn = button(
            row![
                leaf_dot(6.0, fg),
                text(t.text.clone())
                    .size(12.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(fg),
            ]
            .spacing(7)
            .align_y(Alignment::Center),
        )
        .padding([9, 14])
        .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, fg, leaf_dual_radius()))
        .on_press(Message::DismissToast(t.id));

        let mut toast_row = row![main_btn].spacing(4).align_y(Alignment::Center);
        if let Some(dir) = &t.open_dir {
            toast_row = toast_row.push(
                button(
                    row![
                        ui_icon(UiIcon::Folder, 12.5, fg),
                        text("打开目录")
                            .size(11.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(fg),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                )
                .padding([6, 10])
                .style(flat_button(p.bg_paper, p.bg_tint_hover, fg, 999.0.into()))
                .on_press(Message::OpenDirInOs(dir.clone())),
            );
        }
        col = col.push(
            container(toast_row)
                .padding(Padding {
                    top: 0.0,
                    right: if t.open_dir.is_some() { 6.0 } else { 0.0 },
                    bottom: 0.0,
                    left: 0.0,
                })
                .style(move |_| flat_surface(bg, leaf_dual_radius())),
        );
    }

    Some(
        container(col)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(Padding {
                bottom: 24.0,
                right: 24.0,
                ..Padding::ZERO
            })
            .align_x(Alignment::End)
            .align_y(Alignment::End)
            .into(),
    )
}

/// G06 · Full-screen shared `ImageLightbox` overlay (zoom / prev / next / jump-to-task / Esc close).
pub fn view_image_lightbox_overlay<'a>(
    app: &'a AppRuntime,
    p: Palette,
) -> Option<Element<'a, Message>> {
    let lb = app.lightbox.as_ref()?;
    let item = lb.items.get(lb.index)?;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);

    let total = lb.items.len();
    let zoom_pct = (lb.zoom * 100.0).round() as i32;
    let img_w = (760.0 * lb.zoom).clamp(320.0, (app.window_width - 140.0).max(360.0));
    let img_h = (520.0 * lb.zoom).clamp(240.0, (app.window_height - 170.0).max(280.0));

    // Keep long artifact URLs and titles away from the controls and close button.
    let header_width = (app.window_width - 32.0).clamp(300.0, 780.0);
    let text_limit = ((header_width - 50.0) / 12.0).max(12.0) as usize;
    let shorten = |value: &str| {
        let mut chars = value.chars();
        let mut result: String = chars.by_ref().take(text_limit).collect();
        if chars.next().is_some() { result.push('…'); }
        result
    };
    let subtitle = if item.subtitle.is_empty() {
        format!("第 {} / {} 张", lb.index + 1, total)
    } else {
        format!("第 {} / {} 张 · {}", lb.index + 1, total, item.subtitle)
    };
    let title_row = row![
        column![
            typo::title(shorten(&item.title), TitleLevel::H4, p).wrapping(text::Wrapping::None),
            typo::caption(shorten(&subtitle), p).wrapping(text::Wrapping::None),
        ].spacing(2).width(Length::Fill).clip(true),
        button(container(ui_icon(UiIcon::Close, 15.0, ink2))
            .width(Length::Fill).height(Length::Fill)
            .align_x(Alignment::Center).align_y(Alignment::Center))
            .width(Length::Fixed(30.0)).height(Length::Fixed(30.0)).padding(0)
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 999.0.into()))
            .on_press(Message::CloseLightbox),
    ].spacing(8).align_y(Alignment::Center);

    let mut controls = row![
        button(text("−").size(14.0).font(bold_font()).color(ink2))
            .padding([4, 10])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 999.0.into()))
            .on_press(Message::LightboxZoom((lb.zoom - 0.25).clamp(0.5, 2.5))),
        button(text(format!("{zoom_pct}%")).size(11.5).font(mono_font()).color(ink1))
            .padding([4, 10])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 999.0.into()))
            .on_press(Message::LightboxZoom(1.0)),
        button(text("+").size(14.0).font(bold_font()).color(ink2))
            .padding([4, 10])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 999.0.into()))
            .on_press(Message::LightboxZoom((lb.zoom + 0.25).clamp(0.5, 2.5))),
    ].spacing(8).align_y(Alignment::Center);
    if item.path.exists() {
        controls = controls.push(
            button(
                row![
                    ui_icon(UiIcon::Download, 13.0, p.brand_ink),
                    text("下载图片")
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(p.brand_ink),
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            )
            .padding([5, 12])
            .style(flat_button(
                rgba(p.brand),
                brand_deep,
                p.brand_ink,
                999.0.into(),
            ))
            .on_press(Message::DownloadAsset(
                crate::kernel::DownloadAssetSource::LocalFile {
                    path: item.path.clone(),
                    suggested_name: Some(item.title.clone()),
                },
            )),
        );
    }
    if let Some(tid) = &item.task_id {
        controls = controls.push(button(text("跳转会话 ↗").size(11.5).font(semibold_font())
            .shaping(text::Shaping::Advanced).color(brand_deep))
            .padding([5, 11])
            .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 999.0.into()))
            .on_press(Message::JumpToHistoryTask(tid.clone())));
    }
    let header = container(column![title_row, controls].spacing(8))
        .width(Length::Fixed(header_width))
        .padding(Padding::from([10, 16]))
        .style(move |_| flat_surface(p.bg_paper, 16.0.into()));

    let stage_img: Element<'a, Message> = if item.path.exists() {
        let is_svg = item
            .path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("svg"));
        let visual: Element<'a, Message> = if is_svg {
            iced::widget::svg(iced::widget::svg::Handle::from_path(&item.path))
                .content_fit(ContentFit::Contain)
                .width(Length::Fixed(img_w))
                .height(Length::Fixed(img_h))
                .into()
        } else {
            iced_image(iced_image::Handle::from_path(&item.path))
                .content_fit(ContentFit::Contain)
                .width(Length::Fixed(img_w))
                .height(Length::Fixed(img_h))
                .into()
        };
        container(visual)
            .padding(12)
            .style(move |_| flat_surface(p.bg_paper, 18.0.into()))
            .into()
    } else {
        container(
            text("本地图片文件不可用")
                .size(13.0)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        )
        .width(Length::Fixed(420.0))
        .height(Length::Fixed(260.0))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |_| flat_surface(p.bg_paper, 18.0.into()))
        .into()
    };

    let mut stage_row = row![].spacing(18).align_y(Alignment::Center);
    if total > 1 {
        stage_row = stage_row.push(
            button(
                container(text("‹").size(22.0).font(bold_font()).color(ink1))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
            )
            .width(Length::Fixed(40.0))
            .height(Length::Fixed(40.0))
            .padding(0)
            .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 999.0.into()))
            .on_press(Message::LightboxStep(-1)),
        );
    }
    stage_row = stage_row.push(stage_img);
    if total > 1 {
        stage_row = stage_row.push(
            button(
                container(text("›").size(22.0).font(bold_font()).color(ink1))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
            )
            .width(Length::Fixed(40.0))
            .height(Length::Fixed(40.0))
            .padding(0)
            .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 999.0.into()))
            .on_press(Message::LightboxStep(1)),
        );
    }

    let backdrop = iced::widget::mouse_area(
        container(space())
            .width(Length::Fill)
            .height(Length::Fill)
            .style(|_| flat_surface(Color::from_rgba8(10, 18, 16, 0.80), 0.0.into())),
    ).on_press(Message::CloseLightbox);
    // Only the centered content captures clicks: the rest belongs to the backdrop.
    let content = iced::widget::opaque(column![header, stage_row]
        .spacing(16)
        .align_x(Alignment::Center));
    let positioned = container(content)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center);

    Some(iced::widget::stack![backdrop, positioned].into())
}
