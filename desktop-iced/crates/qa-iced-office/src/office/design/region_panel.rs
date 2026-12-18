//! Human-usable Block-Shading / Tonal Region Fill panel (`铺调` tab):
//! Exposes the same `rust_design::paint_region` physical shading engine that powers
//! Dynamic Art Textbook demos directly to the user in the desktop Design Studio.

use crate::state::{
    DesignMessage, DesignStudioState, Message, RegionFillShadingKind, RegionFillStyleKind,
    RegionFillTarget, RegionLightPreset,
};
use crate::theme::{Palette, flat_button, flat_surface, paper_scroll, rgba};
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, row, slider, space, text};
use iced::{Alignment, Border, Color, Element, Length, Padding};
use rust_design::{NodeKind, Rgba8};

fn pill_btn<'a>(
    label: &'static str,
    active: bool,
    p: Palette,
    msg: Message,
) -> Element<'a, Message> {
    let brand_deep = rgba(p.brand_deep);
    let ink2 = rgba(p.ink_2);
    let ink1 = rgba(p.ink_1);
    button(
        container(
            text(label)
                .size(10.5)
                .font(if active { semibold_font() } else { ui_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if active { brand_deep } else { ink2 }),
        )
        .width(Length::Fill)
        .align_x(Alignment::Center),
    )
    .width(Length::FillPortion(1))
    .padding([5, 4])
    .style(flat_button(
        if active { p.brand_soft } else { p.bg_paper },
        p.bg_tint_hover,
        ink1,
        7.0.into(),
    ))
    .on_press(msg)
    .into()
}

fn region_card<'a>(content: impl Into<Element<'a, Message>>, p: Palette) -> Element<'a, Message> {
    container(content)
        .width(Length::Fill)
        .padding([10, 10])
        .style(move |_| flat_surface(p.bg_tint_panel, 10.0.into()))
        .into()
}

fn slider_row<'a>(
    label: &'static str,
    val_text: String,
    range: std::ops::RangeInclusive<f32>,
    value: f32,
    step: f32,
    p: Palette,
    on_change: impl Fn(f32) -> Message + 'a,
) -> Element<'a, Message> {
    let ink2 = rgba(p.ink_2);
    let ink1 = rgba(p.ink_1);
    let brand = rgba(p.brand);
    let rail_bg = rgba(p.ink_4).scale_alpha(0.35);
    column![
        row![
            text(label)
                .size(10.8)
                .font(ui_font())
                .shaping(text::Shaping::Advanced)
                .color(ink2),
            space::horizontal(),
            text(val_text).size(10.5).font(mono_font()).color(ink1),
        ]
        .align_y(Alignment::Center),
        slider(range, value, on_change)
            .step(step)
            .width(Length::Fill)
            .height(15.0)
            .style(move |_, _| slider::Style {
                rail: slider::Rail {
                    backgrounds: (brand.into(), rail_bg.into()),
                    width: 3.5,
                    border: Border {
                        radius: 2.0.into(),
                        ..Border::default()
                    },
                },
                handle: slider::Handle {
                    shape: slider::HandleShape::Circle { radius: 5.5 },
                    background: Color::WHITE.into(),
                    border_width: 1.6,
                    border_color: brand,
                },
            }),
    ]
    .spacing(2)
    .into()
}

pub(super) fn view_region_fill_panel<'a>(
    st: &'a DesignStudioState,
    p: Palette,
) -> Element<'a, Message> {
    let cfg = st.region_fill;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let target_desc = match st.selected_node() {
        Some(node) => {
            let [x, y, w, h] = node.bounds();
            match &node.kind {
                NodeKind::Rect { .. } => format!("选中矩形「{}」({:.0}×{:.0})", node.name, w, h),
                NodeKind::Ellipse { .. } => format!("选中椭圆「{}」({:.0}×{:.0})", node.name, w, h),
                NodeKind::Path { .. } => format!("选中路径「{}」({:.0}×{:.0})", node.name, w, h),
                NodeKind::Raster { .. } => {
                    if cfg.alpha_lock {
                        format!("锁定像素叠加到「{}」({:.0},{:.0})", node.name, x, y)
                    } else {
                        format!("选中位图「{}」({:.0}×{:.0})", node.name, w, h)
                    }
                }
                _ => format!("选中「{}」边界 ({:.0}×{:.0})", node.name, w, h),
            }
        }
        None => "未选中形状：可先画矩形/椭圆/钢笔，或直接铺满画布/生成石膏球".to_owned(),
    };

    // 1. Material medium (5 physical media)
    let mut style_row_1 = row![].spacing(5);
    for kind in &RegionFillStyleKind::ALL[..3] {
        style_row_1 = style_row_1.push(pill_btn(
            kind.label(),
            cfg.style == *kind,
            p,
            Message::Design(DesignMessage::SetRegionFillStyle(*kind)),
        ));
    }
    let mut style_row_2 = row![].spacing(5);
    for kind in &RegionFillStyleKind::ALL[3..] {
        style_row_2 = style_row_2.push(pill_btn(
            kind.label(),
            cfg.style == *kind,
            p,
            Message::Design(DesignMessage::SetRegionFillStyle(*kind)),
        ));
    }

    // 2. Shading / Lighting field
    let mut shading_row_1 = row![].spacing(5);
    for kind in &RegionFillShadingKind::ALL[..2] {
        shading_row_1 = shading_row_1.push(pill_btn(
            kind.label(),
            cfg.shading == *kind,
            p,
            Message::Design(DesignMessage::SetRegionFillShading(*kind)),
        ));
    }
    let mut shading_row_2 = row![].spacing(5);
    for kind in &RegionFillShadingKind::ALL[2..] {
        shading_row_2 = shading_row_2.push(pill_btn(
            kind.label(),
            cfg.shading == *kind,
            p,
            Message::Design(DesignMessage::SetRegionFillShading(*kind)),
        ));
    }

    // 3. Light direction presets
    let mut light_row = row![].spacing(4);
    for lp in RegionLightPreset::ALL {
        light_row = light_row.push(pill_btn(
            lp.label(),
            cfg.light == lp,
            p,
            Message::Design(DesignMessage::SetRegionFillLight(lp)),
        ));
    }

    // 4. Fine-arts tonal & color swatches
    let swatches: [(&str, Rgba8); 6] = [
        ("炭黑", Rgba8::rgb(0x1E, 0x1C, 0x1A)),
        ("重灰", Rgba8::rgb(0x3E, 0x3B, 0x37)),
        ("中灰", Rgba8::rgb(0x7D, 0x78, 0x70)),
        ("暖白", Rgba8::rgb(0xF8, 0xF5, 0xEE)),
        ("金秋", Rgba8::rgb(0xD9, 0x8A, 0x2B)),
        ("奥日青", Rgba8::rgb(0x4E, 0xE8, 0xEE)),
    ];
    let mut swatch_row = row![].spacing(5).align_y(Alignment::Center);
    for (_name, col) in swatches {
        let active = cfg.color == col;
        let c = Color::from_rgb8(col.r, col.g, col.b);
        swatch_row = swatch_row.push(
            button(space().width(Length::Fixed(18.0)).height(Length::Fixed(18.0)))
                .padding(0)
                .style(move |_, _| button::Style {
                    background: Some(c.into()),
                    border: Border {
                        color: if active { brand } else { rgba(p.ink_4) },
                        width: if active { 2.0 } else { 1.0 },
                        radius: 5.0.into(),
                    },
                    ..button::Style::default()
                })
                .on_press(Message::Design(DesignMessage::SetRegionFillColor(col))),
        );
    }
    swatch_row = swatch_row.push(space::horizontal()).push(
        text(cfg.color.to_hex())
            .size(10.0)
            .font(mono_font())
            .color(ink2),
    );

    let mut sliders = column![
        slider_row(
            "铺调不透明度",
            format!("{:.0}%", cfg.opacity * 100.0),
            0.05..=1.0,
            cfg.opacity,
            0.01,
            p,
            |v| Message::Design(DesignMessage::SetRegionFillOpacity(v)),
        ),
        slider_row(
            "边界羽化",
            format!("{:.0} px", cfg.feather_px),
            0.0..=48.0,
            cfg.feather_px,
            1.0,
            p,
            |v| Message::Design(DesignMessage::SetRegionFillFeather(v)),
        ),
    ]
    .spacing(7);

    if cfg.style == RegionFillStyleKind::CharcoalHatch {
        sliders = sliders
            .push(slider_row(
                "排线角度",
                format!("{:.0}°", cfg.hatch_angle_deg),
                -90.0..=90.0,
                cfg.hatch_angle_deg,
                1.0,
                p,
                |v| Message::Design(DesignMessage::SetRegionFillAngle(v)),
            ))
            .push(
                row![
                    pill_btn(
                        "-45°",
                        (cfg.hatch_angle_deg + 45.0).abs() < 2.0,
                        p,
                        Message::Design(DesignMessage::SetRegionFillAngle(-45.0)),
                    ),
                    pill_btn(
                        "+45°",
                        (cfg.hatch_angle_deg - 45.0).abs() < 2.0,
                        p,
                        Message::Design(DesignMessage::SetRegionFillAngle(45.0)),
                    ),
                    pill_btn(
                        "0°",
                        cfg.hatch_angle_deg.abs() < 2.0,
                        p,
                        Message::Design(DesignMessage::SetRegionFillAngle(0.0)),
                    ),
                ]
                .spacing(5),
            )
            .push(slider_row(
                "排线间距",
                format!("{:.1} px", cfg.spacing),
                2.5..=10.0,
                cfg.spacing,
                0.5,
                p,
                |v| Message::Design(DesignMessage::SetRegionFillSpacing(v)),
            ));
    }

    if cfg.shading == RegionFillShadingKind::SphereForm {
        sliders = sliders.push(slider_row(
            "暗部反光强度",
            format!("{:.0}%", cfg.reflected_strength * 100.0),
            0.0..=0.8,
            cfg.reflected_strength,
            0.02,
            p,
            |v| Message::Design(DesignMessage::SetRegionFillReflected(v)),
        ));
    }

    let alpha_lock_btn = button(
        text(if cfg.alpha_lock {
            "锁定透明像素 (alpha_lock)：开"
        } else {
            "锁定透明像素 (alpha_lock)：关"
        })
        .size(10.5)
        .font(if cfg.alpha_lock {
            semibold_font()
        } else {
            ui_font()
        })
        .shaping(text::Shaping::Advanced)
        .color(if cfg.alpha_lock { brand_deep } else { ink2 }),
    )
    .width(Length::Fill)
    .padding([5, 8])
    .style(flat_button(
        if cfg.alpha_lock {
            p.brand_soft
        } else {
            p.bg_tint_solid
        },
        p.bg_tint_hover,
        ink1,
        6.0.into(),
    ))
    .on_press(Message::Design(DesignMessage::ToggleRegionFillAlphaLock));

    let apply_selected_btn = button(
        text("铺到选中形状 / 图层")
            .size(11.5)
            .font(bold_font())
            .shaping(text::Shaping::Advanced)
            .color(brand_deep),
    )
    .width(Length::Fill)
    .padding([7, 10])
    .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 7.0.into()))
    .on_press(Message::Design(DesignMessage::ApplyRegionFill(
        RegionFillTarget::SelectedShape,
    )));

    let apply_canvas_btn = button(
        text("铺满画布衬底")
            .size(10.5)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink1),
    )
    .width(Length::Fill)
    .padding([6, 8])
    .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 6.0.into()))
    .on_press(Message::Design(DesignMessage::ApplyRegionFill(
        RegionFillTarget::FullCanvas,
    )));

    let demo_sphere_btn = button(
        text("一键石膏球示范")
            .size(10.5)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink1),
    )
    .width(Length::Fill)
    .padding([6, 8])
    .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 6.0.into()))
    .on_press(Message::Design(DesignMessage::ApplyRegionFill(
        RegionFillTarget::DemoSphere,
    )));

    let body = column![
        region_card(
            column![
                text("物理块面铺调")
                    .size(11.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
                text(target_desc)
                    .size(10.4)
                    .font(ui_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            ]
            .spacing(5),
            p,
        ),
        region_card(
            column![
                text("介质与光影场")
                    .size(11.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
                style_row_1,
                style_row_2,
                shading_row_1,
                shading_row_2,
                light_row,
            ]
            .spacing(6),
            p,
        ),
        region_card(
            column![
                text("主色调与参数")
                    .size(11.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
                swatch_row,
                sliders,
                alpha_lock_btn,
            ]
            .spacing(8),
            p,
        ),
        apply_selected_btn,
        row![apply_canvas_btn, demo_sphere_btn].spacing(6),
    ]
    .spacing(9)
    .width(Length::Fill);

    paper_scroll(
        body.padding(Padding {
            top: 0.0,
            right: 4.0,
            bottom: 24.0,
            left: 0.0,
        }),
        p,
    )
    .height(Length::Fill)
    .into()
}
