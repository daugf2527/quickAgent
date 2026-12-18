//! Right Inspector Docker for Design Studio:
//! 3 tabs — Properties (HSV color wheel + smooth sliders + align icons),
//! Brushes (Krita 8-preset Brush Engine), and Live SVG Source.

use super::brushes::view_brushes_panel;
use super::color_picker::view_hsv_color_picker;
use super::handoff_panel::view_handoff_panel;
use super::region_panel::view_region_fill_panel;
use super::svg_code::view_svg_source_panel;
use super::tool_icons::{StudioChromeIcon, chrome_icon};
use crate::state::{
    DesignAlign, DesignInspectorTab, DesignMessage, DesignPosterMsg, DesignStudioState, Message,
    PhotoAdjField,
};
use crate::theme::{Palette, flat_button, flat_surface, paper_scroll, rgba};
use crate::views::ui::paper_input_style;
use crate::views::{mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, row, slider, space, text, text_input};
use iced::{Alignment, Border, Color, Element, Length, Padding};
use rust_design::{
    ArtboardPreset, BlendMode, GradientMapPreset, NodeKind, Paint, PosterFontStyle, Rgba8,
    TextAlign,
};

fn section_title<'a>(label: &'static str, p: Palette) -> Element<'a, Message> {
    text(label)
        .size(11.0)
        .font(semibold_font())
        .shaping(text::Shaping::Advanced)
        .color(rgba(p.ink_2))
        .into()
}

fn section_card<'a>(
    content: impl Into<Element<'a, Message>>,
    p: Palette,
) -> Element<'a, Message> {
    container(content)
        .width(Length::Fill)
        .padding([10, 10])
        .style(move |_| flat_surface(p.bg_tint_panel, 10.0.into()))
        .into()
}

fn mini_pill<'a>(label: &'a str, active: bool, p: Palette, msg: Message) -> Element<'a, Message> {
    let bg = if active { p.brand_soft } else { p.bg_tint_solid };
    let fg = if active { rgba(p.brand_deep) } else { rgba(p.ink_2) };
    button(
        text(label)
            .size(10.5)
            .font(if active { semibold_font() } else { ui_font() })
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(fg),
    )
    .padding([4, 7])
    .style(flat_button(bg, p.bg_tint_hover, rgba(p.ink_1), 6.0.into()))
    .on_press(msg)
    .into()
}

fn mini_pill_fill<'a>(
    label: &'a str,
    active: bool,
    p: Palette,
    msg: Message,
) -> Element<'a, Message> {
    let bg = if active { p.brand_soft } else { p.bg_paper };
    let fg = if active { rgba(p.brand_deep) } else { rgba(p.ink_2) };
    button(
        container(
            text(label)
                .size(10.5)
                .font(if active { semibold_font() } else { ui_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(fg),
        )
        .width(Length::Fill)
        .align_x(Alignment::Center),
    )
    .width(Length::FillPortion(1))
    .padding([5, 4])
    .style(flat_button(bg, p.bg_tint_hover, rgba(p.ink_1), 7.0.into()))
    .on_press(msg)
    .into()
}

fn inspector_tab_btn<'a>(
    label: &'static str,
    dot: bool,
    active: bool,
    p: Palette,
    msg: Message,
) -> Element<'a, Message> {
    let bg = if active { p.bg_paper } else { Color::TRANSPARENT };
    let fg = if active { rgba(p.brand_deep) } else { rgba(p.ink_2) };
    let brand = rgba(p.brand);
    let inner: Element<'a, Message> = if dot {
        row![
            text(label)
                .size(11.0)
                .font(if active { semibold_font() } else { ui_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(fg),
            container(space().width(Length::Fixed(5.0)).height(Length::Fixed(5.0)))
                .style(move |_| flat_surface(brand, 3.0.into())),
        ]
        .spacing(3)
        .align_y(Alignment::Center)
        .into()
    } else {
        text(label)
            .size(11.0)
            .font(if active { semibold_font() } else { ui_font() })
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(fg)
            .into()
    };
    button(
        container(inner)
            .width(Length::Fill)
            .align_x(Alignment::Center),
    )
    .width(Length::FillPortion(1))
    .padding([5, 2])
    .style(flat_button(bg, p.bg_tint_hover, rgba(p.ink_1), 7.0.into()))
    .on_press(msg)
    .into()
}

fn artboard_preset_card<'a>(
    preset: ArtboardPreset,
    active: bool,
    p: Palette,
) -> Element<'a, Message> {
    let (pw, ph) = preset.size();
    let title = preset
        .label()
        .split('(')
        .next()
        .unwrap_or(preset.label())
        .trim();
    let bg = if active { p.brand_soft } else { p.bg_paper };
    let title_c = if active { rgba(p.brand_deep) } else { rgba(p.ink_1) };
    let dim_c = if active { rgba(p.brand_deep).scale_alpha(0.85) } else { rgba(p.ink_3) };
    button(
        column![
            text(title)
                .size(11.0)
                .font(if active { semibold_font() } else { ui_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(title_c),
            text(format!("{:.0} × {:.0}", pw, ph))
                .size(9.8)
                .font(mono_font())
                .wrapping(text::Wrapping::None)
                .color(dim_c),
        ]
        .spacing(2)
        .width(Length::Fill),
    )
    .width(Length::FillPortion(1))
    .padding([7, 9])
    .style(flat_button(bg, p.bg_tint_hover, rgba(p.ink_1), 8.0.into()))
    .on_press(Message::Design(DesignMessage::SetArtboardPreset(preset)))
    .into()
}

fn prop_slider<'a>(
    label: &'static str,
    val_text: String,
    range: std::ops::RangeInclusive<f32>,
    value: f32,
    step: f32,
    p: Palette,
    on_change: impl Fn(f32) -> Message + 'a,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let brand = rgba(p.brand);
    let rail_bg = rgba(p.ink_4).scale_alpha(0.35);

    column![
        row![
            text(label)
                .size(10.8)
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
    .width(Length::Fill)
    .into()
}

fn swatch_grid<'a>(
    swatches: &[Rgba8],
    p: Palette,
    on_pick: impl Fn(Rgba8) -> Message,
) -> Element<'a, Message> {
    let mut rows = column![].spacing(5).width(Length::Fill);
    for chunk in swatches.chunks(6) {
        let mut r = row![].spacing(5).width(Length::Fill);
        for &c in chunk {
            let color = Color::from_rgba8(c.r, c.g, c.b, c.alpha_f32());
            let subtle = rgba(p.ink_4).scale_alpha(0.22);
            let is_light = (c.r as u16 + c.g as u16 + c.b as u16) > 680;
            r = r.push(
                button(space::horizontal())
                    .width(Length::FillPortion(1))
                    .height(Length::Fixed(22.0))
                    .style(move |_, status| {
                        let hovered = matches!(status, button::Status::Hovered);
                        button::Style {
                            background: Some(color.into()),
                            border: Border {
                                color: if hovered {
                                    rgba(p.brand)
                                } else if is_light {
                                    subtle
                                } else {
                                    Color::TRANSPARENT
                                },
                                width: if hovered { 1.8 } else if is_light { 1.0 } else { 0.0 },
                                radius: 6.0.into(),
                            },
                            ..button::Style::default()
                        }
                    })
                    .on_press(on_pick(c)),
            );
        }
        rows = rows.push(r);
    }
    rows.into()
}

fn align_icon_btn<'a>(
    icon: StudioChromeIcon,
    p: Palette,
    msg: Message,
) -> Element<'a, Message> {
    button(
        container(chrome_icon(icon, 14.0, rgba(p.ink_2)))
            .width(Length::Fixed(28.0))
            .height(Length::Fixed(24.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
    )
    .padding(0)
    .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, rgba(p.ink_1), 6.0.into()))
    .on_press(msg)
    .into()
}

pub(super) fn view_inspector<'a>(st: &'a DesignStudioState, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);

    let tabs = container(
        row![
            inspector_tab_btn(
                "属性",
                false,
                st.inspector_tab == DesignInspectorTab::Properties,
                p,
                Message::Design(DesignMessage::SetInspectorTab(DesignInspectorTab::Properties)),
            ),
            inspector_tab_btn(
                "标注",
                false,
                st.inspector_tab == DesignInspectorTab::Handoff,
                p,
                Message::Design(DesignMessage::SetInspectorTab(DesignInspectorTab::Handoff)),
            ),
            inspector_tab_btn(
                "画笔",
                false,
                st.inspector_tab == DesignInspectorTab::Brushes,
                p,
                Message::Design(DesignMessage::SetInspectorTab(DesignInspectorTab::Brushes)),
            ),
            inspector_tab_btn(
                "铺调",
                false,
                st.inspector_tab == DesignInspectorTab::RegionFill,
                p,
                Message::Design(DesignMessage::SetInspectorTab(DesignInspectorTab::RegionFill)),
            ),
            inspector_tab_btn(
                "源码",
                st.doc.source_script.is_some(),
                st.inspector_tab == DesignInspectorTab::SvgSource,
                p,
                Message::Design(DesignMessage::SetInspectorTab(DesignInspectorTab::SvgSource)),
            ),
        ]
        .spacing(2)
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding(3)
    .style(move |_| flat_surface(p.bg_tint_solid, 9.0.into()));

    let content: Element<'a, Message> = match st.inspector_tab {
        DesignInspectorTab::Handoff => view_handoff_panel(st, p),
        DesignInspectorTab::Brushes => view_brushes_panel(st, p),
        DesignInspectorTab::RegionFill => view_region_fill_panel(st, p),
        DesignInspectorTab::SvgSource => view_svg_source_panel(st, p),
        DesignInspectorTab::Properties => {
            let mut col = column![].spacing(9).width(Length::Fill);

            if let Some(node) = st.selected_node() {
                let [bx, by, bw, bh] = node.bounds();
                col = col.push(section_title("选中图层", p));
                col = col.push(
                    text_input("图层名称", &node.name)
                        .size(12.0)
                        .padding([6, 8])
                        .style(paper_input_style(p))
                        .on_input(|v| Message::Design(DesignMessage::RenameSelected(v))),
                );
                col = col.push(
                    container(
                        row![
                            text(format!("X {:.0}", bx)).size(10.5).font(mono_font()).color(ink2),
                            text(format!("Y {:.0}", by)).size(10.5).font(mono_font()).color(ink2),
                            text(format!("W {:.0}", bw)).size(10.5).font(mono_font()).color(ink1),
                            text(format!("H {:.0}", bh)).size(10.5).font(mono_font()).color(ink1),
                        ]
                        .spacing(10),
                    )
                    .padding([5, 8])
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_tint_panel, 7.0.into())),
                );

                // Crisp SVG Alignment Icons + Distribute, Flip, Z-order & Layer Crop / Clipping Mask
                let sel_count = st.effective_selected_ids().len();
                col = col.push(section_title(
                    if sel_count > 1 {
                        "多图层对齐与变换"
                    } else {
                        "对齐、裁剪与变换"
                    },
                    p,
                ));
                col = col.push(
                    row![
                        align_icon_btn(StudioChromeIcon::AlignLeft, p, Message::Design(DesignMessage::AlignSelected(DesignAlign::Left))),
                        align_icon_btn(StudioChromeIcon::AlignCenterH, p, Message::Design(DesignMessage::AlignSelected(DesignAlign::CenterH))),
                        align_icon_btn(StudioChromeIcon::AlignRight, p, Message::Design(DesignMessage::AlignSelected(DesignAlign::Right))),
                        align_icon_btn(StudioChromeIcon::AlignTop, p, Message::Design(DesignMessage::AlignSelected(DesignAlign::Top))),
                        align_icon_btn(StudioChromeIcon::AlignCenterV, p, Message::Design(DesignMessage::AlignSelected(DesignAlign::CenterV))),
                        align_icon_btn(StudioChromeIcon::AlignBottom, p, Message::Design(DesignMessage::AlignSelected(DesignAlign::Bottom))),
                    ]
                    .spacing(4),
                );
                col = col.push(
                    row![
                        mini_pill("水平翻转", false, p, Message::Design(DesignMessage::FlipSelectedHorizontal)),
                        mini_pill("垂直翻转", false, p, Message::Design(DesignMessage::FlipSelectedVertical)),
                        mini_pill("置顶", false, p, Message::Design(DesignMessage::BringToFront)),
                        mini_pill("置底", false, p, Message::Design(DesignMessage::SendToBack)),
                    ]
                    .spacing(4),
                );
                let node_id_clip = node.id.clone();
                let mut crop_row = row![
                    mini_pill("裁剪元素(C)", false, p, Message::Design(DesignMessage::StartLayerCrop)),
                    mini_pill(
                        if node.clip_to_below { "释放剪切蒙版" } else { "剪切蒙版" },
                        node.clip_to_below,
                        p,
                        Message::Design(DesignMessage::ToggleClippingMask(node_id_clip)),
                    ),
                ]
                .spacing(4);
                if node.clip_rect.is_some() {
                    crop_row = crop_row.push(mini_pill(
                        "还原裁剪",
                        false,
                        p,
                        Message::Design(DesignMessage::ClearLayerCrop(node.id.clone())),
                    ));
                }
                col = col.push(crop_row);
                // Non-destructive Grayscale Layer Mask (`图层黑白蒙版`)
                let mask_row = if node.layer_mask.is_none() {
                    row![mini_pill(
                        "+ 黑白蒙版",
                        false,
                        p,
                        Message::Design(DesignMessage::Poster(DesignPosterMsg::AddLayerMask)),
                    )]
                    .spacing(4)
                } else {
                    let mut mr = row![
                        mini_pill(
                            if st.editing_layer_mask { "蒙版绘制中" } else { "编辑蒙版" },
                            st.editing_layer_mask,
                            p,
                            Message::Design(DesignMessage::Poster(
                                DesignPosterMsg::ToggleEditLayerMask
                            )),
                        ),
                        mini_pill(
                            "反相",
                            false,
                            p,
                            Message::Design(DesignMessage::Poster(DesignPosterMsg::InvertLayerMask)),
                        ),
                        mini_pill(
                            "删蒙版",
                            false,
                            p,
                            Message::Design(DesignMessage::Poster(DesignPosterMsg::RemoveLayerMask)),
                        ),
                    ]
                    .spacing(4);
                    if st.editing_layer_mask {
                        mr = mr.push(mini_pill(
                            "黑白(X)",
                            true,
                            p,
                            Message::Design(DesignMessage::Poster(
                                DesignPosterMsg::SwapMaskBlackWhite
                            )),
                        ));
                    }
                    mr
                };
                col = col.push(mask_row);
                if sel_count >= 2 {
                    col = col.push(
                        row![
                            mini_pill("水平分布", false, p, Message::Design(DesignMessage::DistributeSelected { horizontal: true })),
                            mini_pill("垂直分布", false, p, Message::Design(DesignMessage::DistributeSelected { horizontal: false })),
                            mini_pill(
                                if st.lock_aspect_ratio { "等比:开" } else { "等比锁" },
                                st.lock_aspect_ratio,
                                p,
                                Message::Design(DesignMessage::ToggleLockAspectRatio),
                            ),
                        ]
                        .spacing(4),
                    );
                }

                // Text controls
                if let NodeKind::Text { content, font_size, bold, align, .. } = &node.kind {
                    col = col.push(section_title("排版文字", p));
                    col = col.push(
                        text_input("输入文字…", content)
                            .size(12.0)
                            .padding([6, 8])
                            .style(paper_input_style(p))
                            .on_input(|v| Message::Design(DesignMessage::SetTextContent(v))),
                    );
                    col = col.push(
                        row![
                            text(format!("字号 {:.0}px", font_size))
                                .size(11.0)
                                .font(mono_font())
                                .color(ink2)
                                .width(Length::Fill),
                            mini_pill("-", false, p, Message::Design(DesignMessage::AdjustFontSize(-2.0))),
                            mini_pill("+", false, p, Message::Design(DesignMessage::AdjustFontSize(2.0))),
                            mini_pill("粗体", *bold, p, Message::Design(DesignMessage::ToggleTextBold)),
                        ]
                        .spacing(4)
                        .align_y(Alignment::Center),
                    );
                    col = col.push(
                        row![
                            mini_pill("左对齐", *align == TextAlign::Left, p, Message::Design(DesignMessage::SetTextAlign(TextAlign::Left))),
                            mini_pill("居中", *align == TextAlign::Center, p, Message::Design(DesignMessage::SetTextAlign(TextAlign::Center))),
                            mini_pill("右对齐", *align == TextAlign::Right, p, Message::Design(DesignMessage::SetTextAlign(TextAlign::Right))),
                        ]
                        .spacing(4),
                    );
                    let ts = node.text_style;
                    col = col.push(section_title("海报排版与特效", p));
                    let mut font_row = row![].spacing(4);
                    for fs in PosterFontStyle::ALL {
                        font_row = font_row.push(mini_pill(
                            fs.label(),
                            ts.font_style == fs,
                            p,
                            Message::Design(DesignMessage::Poster(
                                DesignPosterMsg::SetTextFontStyle(fs),
                            )),
                        ));
                    }
                    col = col.push(font_row);
                    col = col.push(
                        row![
                            mini_pill(
                                if ts.vertical { "竖排文字:开" } else { "竖排文字" },
                                ts.vertical,
                                p,
                                Message::Design(DesignMessage::Poster(
                                    DesignPosterMsg::ToggleTextVertical
                                )),
                            ),
                            mini_pill(
                                "无描边",
                                ts.stroke_color.is_none(),
                                p,
                                Message::Design(DesignMessage::Poster(
                                    DesignPosterMsg::SetTextOutlineColor(None)
                                )),
                            ),
                            mini_pill(
                                "无发光",
                                ts.glow_color.is_none(),
                                p,
                                Message::Design(DesignMessage::Poster(
                                    DesignPosterMsg::SetTextGlowColor(None)
                                )),
                            ),
                        ]
                        .spacing(4),
                    );
                    col = col.push(prop_slider(
                        "字距",
                        format!("{:+.0} px", ts.letter_spacing),
                        -6.0..=36.0,
                        ts.letter_spacing.clamp(-6.0, 36.0),
                        1.0,
                        p,
                        |v| Message::Design(DesignMessage::Poster(DesignPosterMsg::SetTextLetterSpacing(v))),
                    ));
                    let eff_lh = if ts.line_height <= 0.1 { 1.28 } else { ts.line_height };
                    col = col.push(prop_slider(
                        "行距",
                        format!("{:.2}×", eff_lh),
                        0.85..=2.5,
                        eff_lh.clamp(0.85, 2.5),
                        0.05,
                        p,
                        |v| Message::Design(DesignMessage::Poster(DesignPosterMsg::SetTextLineHeight(v))),
                    ));
                    col = col.push(prop_slider(
                        "文字描边",
                        format!("{:.1} px", ts.stroke_width),
                        0.0..=16.0,
                        ts.stroke_width.clamp(0.0, 16.0),
                        0.5,
                        p,
                        |v| Message::Design(DesignMessage::Poster(DesignPosterMsg::SetTextOutlineWidth(v))),
                    ));
                    col = col.push(swatch_grid(
                        &[
                            Rgba8::rgb(0x0F, 0x17, 0x2A),
                            Rgba8::WHITE,
                            Rgba8::rgb(0xF5, 0x9E, 0x0B),
                            Rgba8::rgb(0x10, 0xB9, 0x81),
                            Rgba8::rgb(0xE1, 0x1D, 0x48),
                            Rgba8::rgb(0x63, 0x66, 0xF1),
                        ],
                        p,
                        |c| {
                            Message::Design(DesignMessage::Poster(
                                DesignPosterMsg::SetTextOutlineColor(Some(c)),
                            ))
                        },
                    ));
                    col = col.push(prop_slider(
                        "外发光",
                        format!("{:.1} px", ts.glow_radius),
                        0.0..=32.0,
                        ts.glow_radius.clamp(0.0, 32.0),
                        1.0,
                        p,
                        |v| Message::Design(DesignMessage::Poster(DesignPosterMsg::SetTextGlowRadius(v))),
                    ));
                    col = col.push(swatch_grid(
                        &[
                            Rgba8::WHITE,
                            Rgba8::rgb(0x38, 0xBD, 0xF8),
                            Rgba8::rgb(0xFB, 0xBF, 0x24),
                            Rgba8::rgb(0xF4, 0x72, 0xB6),
                            Rgba8::rgb(0x10, 0xB9, 0x81),
                            Rgba8::rgb(0xA8, 0x55, 0xF7),
                        ],
                        p,
                        |c| {
                            Message::Design(DesignMessage::Poster(
                                DesignPosterMsg::SetTextGlowColor(Some(c)),
                            ))
                        },
                    ));
                }

                // PS Camera Raw Photo Editing controls for Image layers
                if let NodeKind::Image {
                    img_width,
                    img_height,
                    mask_png_base64,
                    adjustments,
                    ..
                } = &node.kind
                {
                    let mask_tag = if mask_png_base64.is_some() {
                        "已建主体遮罩"
                    } else {
                        "未建遮罩"
                    };
                    col = col.push(section_title("照片构图裁切（PS）", p));
                    col = col.push(
                        text(format!("{img_width}×{img_height} px · {mask_tag}"))
                            .size(10.5)
                            .font(mono_font())
                            .color(ink2),
                    );
                    col = col.push(
                        row![
                            mini_pill("1:1", false, p, Message::Design(DesignMessage::CropAspect("1:1"))),
                            mini_pill("4:3", false, p, Message::Design(DesignMessage::CropAspect("4:3"))),
                            mini_pill("3:4", false, p, Message::Design(DesignMessage::CropAspect("3:4"))),
                            mini_pill("16:9", false, p, Message::Design(DesignMessage::CropAspect("16:9"))),
                        ]
                        .spacing(4),
                    );
                    if mask_png_base64.is_some() {
                        col = col.push(
                            row![
                                mini_pill(
                                    "提取独立主体层",
                                    true,
                                    p,
                                    Message::Design(DesignMessage::ExtractSubjectLayer),
                                ),
                            ]
                            .spacing(4),
                        );
                    }
                    col = col.push(
                        row![
                            section_title("Camera Raw 调色精修", p),
                            space::horizontal(),
                            mini_pill("重置", false, p, Message::Design(DesignMessage::ResetPhotoAdjustments)),
                        ]
                        .align_y(Alignment::Center),
                    );
                    col = col.push(prop_slider(
                        "曝光",
                        format!("{:+.2} EV", adjustments.exposure),
                        -2.0..=2.0,
                        adjustments.exposure,
                        0.05,
                        p,
                        |v| Message::Design(DesignMessage::SetPhotoAdjustment(PhotoAdjField::Exposure, v)),
                    ));
                    col = col.push(prop_slider(
                        "对比度",
                        format!("{:+.0}%", adjustments.contrast * 100.0),
                        -1.0..=1.0,
                        adjustments.contrast,
                        0.02,
                        p,
                        |v| Message::Design(DesignMessage::SetPhotoAdjustment(PhotoAdjField::Contrast, v)),
                    ));
                    col = col.push(prop_slider(
                        "高光",
                        format!("{:+.0}%", adjustments.highlights * 100.0),
                        -1.0..=1.0,
                        adjustments.highlights,
                        0.02,
                        p,
                        |v| Message::Design(DesignMessage::SetPhotoAdjustment(PhotoAdjField::Highlights, v)),
                    ));
                    col = col.push(prop_slider(
                        "阴影",
                        format!("{:+.0}%", adjustments.shadows * 100.0),
                        -1.0..=1.0,
                        adjustments.shadows,
                        0.02,
                        p,
                        |v| Message::Design(DesignMessage::SetPhotoAdjustment(PhotoAdjField::Shadows, v)),
                    ));
                    col = col.push(prop_slider(
                        "色温（暖/冷）",
                        format!("{:+.0}%", adjustments.temperature * 100.0),
                        -1.0..=1.0,
                        adjustments.temperature,
                        0.02,
                        p,
                        |v| Message::Design(DesignMessage::SetPhotoAdjustment(PhotoAdjField::Temperature, v)),
                    ));
                    col = col.push(prop_slider(
                        "自然饱和度",
                        format!("{:+.0}%", adjustments.saturation * 100.0),
                        -1.0..=1.0,
                        adjustments.saturation,
                        0.02,
                        p,
                        |v| Message::Design(DesignMessage::SetPhotoAdjustment(PhotoAdjField::Saturation, v)),
                    ));
                    col = col.push(prop_slider(
                        "局部清晰度",
                        format!("{:.0}%", adjustments.clarity * 100.0),
                        0.0..=1.0,
                        adjustments.clarity,
                        0.02,
                        p,
                        |v| Message::Design(DesignMessage::SetPhotoAdjustment(PhotoAdjField::Clarity, v)),
                    ));
                    col = col.push(prop_slider(
                        "微锐化（毛发）",
                        format!("{:.0}%", adjustments.sharpen * 100.0),
                        0.0..=1.5,
                        adjustments.sharpen,
                        0.05,
                        p,
                        |v| Message::Design(DesignMessage::SetPhotoAdjustment(PhotoAdjField::Sharpen, v)),
                    ));
                    col = col.push(prop_slider(
                        "镜头暗角",
                        format!("{:.0}%", adjustments.vignette * 100.0),
                        0.0..=1.0,
                        adjustments.vignette,
                        0.02,
                        p,
                        |v| Message::Design(DesignMessage::SetPhotoAdjustment(PhotoAdjField::Vignette, v)),
                    ));
                    col = col.push(section_title("曲线 / HSL 风格预设", p));
                    col = col.push(
                        row![
                            mini_pill("胶片暖调", false, p, Message::Design(DesignMessage::ApplyColorGradePreset("film_warm"))),
                            mini_pill("青橙电影", false, p, Message::Design(DesignMessage::ApplyColorGradePreset("teal_orange"))),
                        ]
                        .spacing(4),
                    );
                    col = col.push(
                        row![
                            mini_pill("日系清新", false, p, Message::Design(DesignMessage::ApplyColorGradePreset("japanese_fresh"))),
                            mini_pill("通透肤色", false, p, Message::Design(DesignMessage::ApplyColorGradePreset("portrait_skin"))),
                        ]
                        .spacing(4),
                    );
                    col = col.push(section_title("磨皮频率分离 & 透视矫正", p));
                    col = col.push(
                        row![
                            mini_pill("自然磨皮", false, p, Message::Design(DesignMessage::ApplyFrequencySeparation { radius: 8, strength: 0.55 })),
                            mini_pill("商业精修", false, p, Message::Design(DesignMessage::ApplyFrequencySeparation { radius: 11, strength: 0.78 })),
                        ]
                        .spacing(4),
                    );
                    col = col.push(
                        row![
                            mini_pill("垂直+", false, p, Message::Design(DesignMessage::ApplyKeystoneStep { vertical: 0.12, horizontal: 0.0 })),
                            mini_pill("垂直-", false, p, Message::Design(DesignMessage::ApplyKeystoneStep { vertical: -0.12, horizontal: 0.0 })),
                            mini_pill("水平+", false, p, Message::Design(DesignMessage::ApplyKeystoneStep { vertical: 0.0, horizontal: 0.12 })),
                            mini_pill("水平-", false, p, Message::Design(DesignMessage::ApplyKeystoneStep { vertical: 0.0, horizontal: -0.12 })),
                        ]
                        .spacing(4),
                    );
                }

                // Fill section + Live HSV Color Picker
                if !matches!(
                    node.kind,
                    NodeKind::Line { .. } | NodeKind::Raster { .. } | NodeKind::Image { .. }
                ) {
                    let is_grad = matches!(
                        &node.kind,
                        NodeKind::Rect { fill: Paint::LinearGradient { .. }, .. }
                            | NodeKind::Ellipse { fill: Paint::LinearGradient { .. }, .. }
                            | NodeKind::Path { fill: Paint::LinearGradient { .. }, .. }
                    );
                    col = col.push(section_title("填充与调色盘", p));
                    col = col.push(view_hsv_color_picker(st.hsv, p, 112.0));
                    col = col.push(swatch_grid(&st.doc.swatches, p, |c| {
                        Message::Design(DesignMessage::SetFillColor(c))
                    }));
                    col = col.push(
                        row![
                            text_input("#1D9E75", &st.fill_hex_input)
                                .size(11.5)
                                .padding([5, 7])
                                .style(paper_input_style(p))
                                .on_input(|v| Message::Design(DesignMessage::FillHexChanged(v)))
                                .on_submit(Message::Design(DesignMessage::ApplyFillHex)),
                            mini_pill("应用", false, p, Message::Design(DesignMessage::ApplyFillHex)),
                            mini_pill("渐变", is_grad, p, Message::Design(DesignMessage::ToggleLinearGradient)),
                            mini_pill("无", false, p, Message::Design(DesignMessage::SetFillNone)),
                        ]
                        .spacing(4)
                        .align_y(Alignment::Center),
                    );
                }

                // Stroke section with smooth slider
                if !matches!(
                    node.kind,
                    NodeKind::Text { .. } | NodeKind::Raster { .. } | NodeKind::Image { .. }
                ) {
                    let (sw, dashed) = match &node.kind {
                        NodeKind::Rect { stroke: Some(s), .. }
                        | NodeKind::Ellipse { stroke: Some(s), .. }
                        | NodeKind::Path { stroke: Some(s), .. }
                        | NodeKind::Line { stroke: s, .. } => (s.width, s.dashed),
                        _ => (0.0, false),
                    };
                    col = col.push(section_title("描边", p));
                    col = col.push(swatch_grid(&st.doc.swatches, p, |c| {
                        Message::Design(DesignMessage::SetStrokeColor(c))
                    }));
                    col = col.push(
                        row![
                            text_input("#0F766E", &st.stroke_hex_input)
                                .size(11.5)
                                .padding([5, 7])
                                .style(paper_input_style(p))
                                .on_input(|v| Message::Design(DesignMessage::StrokeHexChanged(v)))
                                .on_submit(Message::Design(DesignMessage::ApplyStrokeHex)),
                            mini_pill("应用", false, p, Message::Design(DesignMessage::ApplyStrokeHex)),
                            mini_pill("虚线", dashed, p, Message::Design(DesignMessage::ToggleStrokeDashed)),
                            mini_pill("无", false, p, Message::Design(DesignMessage::SetStrokeNone)),
                        ]
                        .spacing(4)
                        .align_y(Alignment::Center),
                    );
                    col = col.push(prop_slider(
                        "描边线宽",
                        format!("{:.1} px", sw),
                        0.5..=24.0,
                        sw.clamp(0.5, 24.0),
                        0.5,
                        p,
                        |v| Message::Design(DesignMessage::SetStrokeWidth(v)),
                    ));
                }

                // Corner radius smooth slider for Rect
                if let NodeKind::Rect { radius, .. } = &node.kind {
                    col = col.push(prop_slider(
                        "圆角半径",
                        format!("{:.0} px", radius),
                        0.0..=140.0,
                        radius.clamp(0.0, 140.0),
                        1.0,
                        p,
                        |v| Message::Design(DesignMessage::SetCornerRadius(v)),
                    ));
                }

                // Opacity slider & Blend mode
                col = col.push(prop_slider(
                    "图层不透明度",
                    format!("{:.0}%", node.opacity * 100.0),
                    0.05..=1.0,
                    node.opacity,
                    0.01,
                    p,
                    |v| Message::Design(DesignMessage::SetOpacity(v)),
                ));
                let mut bm_rows = column![].spacing(4);
                for chunk in BlendMode::ALL.chunks(3) {
                    let mut bm_row = row![].spacing(4);
                    for &bm in chunk {
                        bm_row = bm_row.push(mini_pill(
                            bm.label(),
                            node.blend_mode == bm,
                            p,
                            Message::Design(DesignMessage::SetBlendMode(bm)),
                        ));
                    }
                    bm_rows = bm_rows.push(bm_row);
                }
                col = col.push(bm_rows);

                // Non-destructive Layer Filters (Gaussian blur, bloom, motion blur, chromatic aberration)
                let fl = node.filters;
                col = col.push(
                    row![
                        section_title("图层滤镜与光效", p),
                        space::horizontal(),
                        mini_pill(
                            "重置",
                            !fl.is_default(),
                            p,
                            Message::Design(DesignMessage::ResetLayerFilters),
                        ),
                    ]
                    .align_y(Alignment::Center),
                );
                col = col.push(prop_slider(
                    "高斯模糊",
                    format!("{:.1} px", fl.blur_px),
                    0.0..=36.0,
                    fl.blur_px.clamp(0.0, 36.0),
                    0.5,
                    p,
                    |v| Message::Design(DesignMessage::SetLayerBlur(v)),
                ));
                col = col.push(prop_slider(
                    "柔光辉光",
                    format!("{:.0}%", fl.bloom_strength * 100.0),
                    0.0..=1.5,
                    fl.bloom_strength.clamp(0.0, 1.5),
                    0.05,
                    p,
                    |v| Message::Design(DesignMessage::SetLayerBloom(v)),
                ));
                col = col.push(prop_slider(
                    "动感模糊",
                    format!("{:.1} px", fl.motion_blur_px),
                    0.0..=32.0,
                    fl.motion_blur_px.clamp(0.0, 32.0),
                    0.5,
                    p,
                    |v| Message::Design(DesignMessage::SetLayerMotionBlur(v)),
                ));
                col = col.push(prop_slider(
                    "边缘色差",
                    format!("{:.1} px", fl.chromatic_aberration_px),
                    0.0..=8.0,
                    fl.chromatic_aberration_px.clamp(0.0, 8.0),
                    0.2,
                    p,
                    |v| Message::Design(DesignMessage::SetLayerChromaticAberration(v)),
                ));
                col = col.push(prop_slider(
                    "图层亮度",
                    format!("{:+.0}%", fl.brightness * 100.0),
                    -0.5..=0.5,
                    fl.brightness.clamp(-0.5, 0.5),
                    0.02,
                    p,
                    |v| Message::Design(DesignMessage::Poster(DesignPosterMsg::SetLayerBrightness(v))),
                ));
                col = col.push(prop_slider(
                    "图层对比",
                    format!("{:+.0}%", fl.contrast * 100.0),
                    -0.5..=0.5,
                    fl.contrast.clamp(-0.5, 0.5),
                    0.02,
                    p,
                    |v| Message::Design(DesignMessage::Poster(DesignPosterMsg::SetLayerContrast(v))),
                ));
                col = col.push(section_title("图层渐变映射（色阶重映射）", p));
                let mut gm_rows = column![].spacing(4);
                for chunk in GradientMapPreset::ALL.chunks(3) {
                    let mut r = row![].spacing(4);
                    for &preset in chunk {
                        r = r.push(mini_pill(
                            preset.label(),
                            fl.gradient_map == preset,
                            p,
                            Message::Design(DesignMessage::Poster(
                                DesignPosterMsg::SetLayerGradientMap(preset),
                            )),
                        ));
                    }
                    gm_rows = gm_rows.push(r);
                }
                col = col.push(gm_rows);
                if fl.gradient_map != GradientMapPreset::None {
                    col = col.push(prop_slider(
                        "映射强度",
                        format!("{:.0}%", fl.gradient_map_strength * 100.0),
                        0.0..=1.0,
                        fl.gradient_map_strength.clamp(0.0, 1.0),
                        0.05,
                        p,
                        |v| {
                            Message::Design(DesignMessage::Poster(
                                DesignPosterMsg::SetLayerGradientMapStrength(v),
                            ))
                        },
                    ));
                }
            } else {
                // Artboard Presets — clean 2-column studio tile grid inside frameless tinted card
                let cur_w = st.doc.artboard.width;
                let cur_h = st.doc.artboard.height;
                let is_preset = |pr: ArtboardPreset| {
                    let (pw, ph) = pr.size();
                    (cur_w - pw).abs() < 1.0 && (cur_h - ph).abs() < 1.0
                };
                let cur_info_tile = container(
                    column![
                        text("当前画布")
                            .size(11.0)
                            .font(ui_font())
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(rgba(p.ink_3)),
                        text(format!("{:.0} × {:.0}", cur_w, cur_h))
                            .size(9.8)
                            .font(mono_font())
                            .wrapping(text::Wrapping::None)
                            .color(ink1),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                )
                .width(Length::FillPortion(1))
                .padding([7, 9])
                .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into()));

                let mut preset_rows = column![
                    row![
                        section_title("画板规格", p),
                        space::horizontal(),
                        text(format!("{} 图层", st.doc.layers.len()))
                            .size(10.0)
                            .font(mono_font())
                            .color(rgba(p.ink_3)),
                    ]
                    .align_y(Alignment::Center),
                ]
                .spacing(6);
                let mut cur_tile_opt = Some(cur_info_tile);
                for chunk in ArtboardPreset::ALL.chunks(2) {
                    let mut r = row![].spacing(6).width(Length::Fill);
                    for &preset in chunk {
                        r = r.push(artboard_preset_card(preset, is_preset(preset), p));
                    }
                    if chunk.len() == 1
                        && let Some(tile) = cur_tile_opt.take()
                    {
                        r = r.push(tile);
                    }
                    preset_rows = preset_rows.push(r);
                }
                let preset_card = section_card(preset_rows, p);
                col = col.push(preset_card);

                // Artboard Background Color Card
                let ab_bg = st.doc.artboard.background;
                let ab_col = Color::from_rgba8(ab_bg.r, ab_bg.g, ab_bg.b, ab_bg.alpha_f32());
                let bg_card = section_card(
                    column![
                        section_title("画板背景色", p),
                        row![
                            container(space().width(Length::Fixed(24.0)).height(Length::Fixed(24.0)))
                                .style(move |_| flat_surface(ab_col, 7.0.into())),
                            text_input("#FFFFFF", &st.artboard_bg_input)
                                .size(11.5)
                                .padding([5, 8])
                                .style(paper_input_style(p))
                                .on_input(|v| Message::Design(DesignMessage::ArtboardBgHexChanged(v))),
                        ]
                        .spacing(7)
                        .align_y(Alignment::Center),
                        swatch_grid(
                            &[
                                Rgba8::WHITE,
                                Rgba8::rgb(0xF8, 0xFA, 0xFC),
                                Rgba8::rgb(0xF3, 0xF7, 0xF5),
                                Rgba8::rgb(0x11, 0x18, 0x27),
                                Rgba8::rgb(0x0F, 0x17, 0x2A),
                                Rgba8::rgb(0x1E, 0x29, 0x3B),
                            ],
                            p,
                            |c| Message::Design(DesignMessage::ApplyArtboardBg(c)),
                        ),
                    ]
                    .spacing(8),
                    p,
                );
                col = col.push(bg_card);

                // Document-wide Commercial Poster Cinema Grading & Paper Grain Card
                let pg = st.doc.post_grade;
                let mut doc_gm_rows = column![].spacing(5).width(Length::Fill);
                for chunk in GradientMapPreset::ALL.chunks(3) {
                    let mut r = row![].spacing(5).width(Length::Fill);
                    for &preset in chunk {
                        r = r.push(mini_pill_fill(
                            preset.label(),
                            pg.gradient_map == preset,
                            p,
                            Message::Design(DesignMessage::Poster(
                                DesignPosterMsg::SetDocGradientMap(preset),
                            )),
                        ));
                    }
                    for _ in chunk.len()..3 {
                        r = r.push(space().width(Length::FillPortion(1)));
                    }
                    doc_gm_rows = doc_gm_rows.push(r);
                }
                let mut grade_col = column![
                    row![
                        section_title("全局海报调色", p),
                        space::horizontal(),
                        mini_pill(
                            "重置",
                            !pg.is_default() || st.doc.paper_grain > 0.001,
                            p,
                            Message::Design(DesignMessage::Poster(
                                DesignPosterMsg::ResetDocPostGrade
                            )),
                        ),
                    ]
                    .align_y(Alignment::Center),
                    doc_gm_rows,
                ]
                .spacing(8);
                if pg.gradient_map != GradientMapPreset::None {
                    grade_col = grade_col.push(prop_slider(
                        "映射强度",
                        format!("{:.0}%", pg.gradient_map_strength * 100.0),
                        0.0..=1.0,
                        pg.gradient_map_strength.clamp(0.0, 1.0),
                        0.05,
                        p,
                        |v| {
                            Message::Design(DesignMessage::Poster(
                                DesignPosterMsg::SetDocGradientMapStrength(v),
                            ))
                        },
                    ));
                }
                grade_col = grade_col
                    .push(prop_slider(
                        "全局亮度",
                        format!("{:+.0}%", pg.brightness * 100.0),
                        -0.5..=0.5,
                        pg.brightness.clamp(-0.5, 0.5),
                        0.02,
                        p,
                        |v| Message::Design(DesignMessage::Poster(DesignPosterMsg::SetDocBrightness(v))),
                    ))
                    .push(prop_slider(
                        "全局对比",
                        format!("{:+.0}%", pg.contrast * 100.0),
                        -0.5..=0.5,
                        pg.contrast.clamp(-0.5, 0.5),
                        0.02,
                        p,
                        |v| Message::Design(DesignMessage::Poster(DesignPosterMsg::SetDocContrast(v))),
                    ))
                    .push(prop_slider(
                        "印刷纸纹",
                        format!("{:.0}%", st.doc.paper_grain * 100.0),
                        0.0..=1.0,
                        st.doc.paper_grain.clamp(0.0, 1.0),
                        0.05,
                        p,
                        |v| Message::Design(DesignMessage::Poster(DesignPosterMsg::SetDocPaperGrain(v))),
                    ));
                col = col.push(section_card(grade_col, p));
            }

            paper_scroll(
                col.padding(Padding {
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
    };

    container(column![tabs, content].spacing(10).height(Length::Fill))
        .width(Length::Fixed(288.0))
        .height(Length::Fill)
        .padding(Padding::from([10, 10]))
        .style(move |_| flat_surface(p.bg_paper, 0.0.into()))
        .into()
}
