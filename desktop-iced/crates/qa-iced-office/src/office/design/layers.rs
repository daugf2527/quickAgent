//! Krita-style Left Layer Stack & Workspace Files Docker for Design Studio.

use super::tool_icons::{StudioChromeIcon, chrome_icon, design_tool_icon};
use crate::state::{DesignLeftTab, DesignMessage, DesignStudioState, DesignTool, Message};
use crate::theme::{Palette, flat_button, flat_surface, paper_scroll, rgba};
use crate::views::ui::{paper_input_style, truncate_display_units};
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, row, slider, space, text, text_input};
use iced::{Alignment, Border, Color, Element, Length, Padding};
use rust_design::{BlendMode, DesignNode, NodeKind};

fn small_chip<'a>(label: &'a str, active: bool, p: Palette, msg: Message) -> Element<'a, Message> {
    let bg = if active { p.brand_soft } else { p.bg_tint_solid };
    let fg = if active { rgba(p.brand_deep) } else { rgba(p.ink_2) };
    button(
        text(label)
            .size(10.8)
            .font(if active { semibold_font() } else { ui_font() })
            .shaping(text::Shaping::Advanced)
            .color(fg),
    )
    .padding([4, 7])
    .style(flat_button(bg, p.bg_tint_hover, rgba(p.ink_1), 6.0.into()))
    .on_press(msg)
    .into()
}

fn layer_thumbnail<'a>(node: &DesignNode, p: Palette) -> Element<'a, Message> {
    let border_c = rgba(p.ink_4).scale_alpha(0.38);
    let (bg_c, tool_icon, icon_col) = match &node.kind {
        NodeKind::Rect { fill, .. } => {
            let sw = fill
                .solid_color()
                .map(|c| Color::from_rgb8(c.r, c.g, c.b))
                .unwrap_or(p.bg_tint_solid);
            let fg = if sw.r * 0.3 + sw.g * 0.6 + sw.b * 0.1 > 0.55 {
                Color::from_rgb8(0x1E, 0x29, 0x3B)
            } else {
                Color::WHITE
            };
            (sw, DesignTool::Rect, fg)
        }
        NodeKind::Ellipse { fill, .. } => {
            let sw = fill
                .solid_color()
                .map(|c| Color::from_rgb8(c.r, c.g, c.b))
                .unwrap_or(p.bg_tint_solid);
            let fg = if sw.r * 0.3 + sw.g * 0.6 + sw.b * 0.1 > 0.55 {
                Color::from_rgb8(0x1E, 0x29, 0x3B)
            } else {
                Color::WHITE
            };
            (sw, DesignTool::Ellipse, fg)
        }
        NodeKind::Line { stroke, .. } => {
            let fg = Color::from_rgb8(stroke.color.r, stroke.color.g, stroke.color.b);
            let bg = if fg.r * 0.3 + fg.g * 0.6 + fg.b * 0.1 > 0.72 {
                Color::from_rgb8(0x1E, 0x29, 0x3B)
            } else {
                p.bg_tint_solid
            };
            (bg, DesignTool::Line, fg)
        }
        NodeKind::Path { fill, stroke, .. } => {
            let fg = fill
                .solid_color()
                .or_else(|| stroke.as_ref().map(|s| s.color))
                .map(|c| Color::from_rgb8(c.r, c.g, c.b))
                .unwrap_or_else(|| rgba(p.brand));
            let bg = if fg.r * 0.3 + fg.g * 0.6 + fg.b * 0.1 > 0.72 {
                Color::from_rgb8(0x1E, 0x29, 0x3B)
            } else {
                p.bg_tint_solid
            };
            (bg, DesignTool::Pen, fg)
        }
        NodeKind::Text { color, .. } => {
            let fg = Color::from_rgb8(color.r, color.g, color.b);
            let bg = if fg.r * 0.3 + fg.g * 0.6 + fg.b * 0.1 > 0.72 {
                Color::from_rgb8(0x1E, 0x29, 0x3B)
            } else {
                p.bg_tint_solid
            };
            (bg, DesignTool::Text, fg)
        }
        NodeKind::Raster { .. } => (p.coral_soft, DesignTool::Brush, rgba(p.coral)),
        NodeKind::Image { .. } => (p.ochre_soft, DesignTool::Rect, rgba(p.ochre)),
    };

    container(design_tool_icon(tool_icon, 13.0, icon_col))
        .width(Length::Fixed(24.0))
        .height(Length::Fixed(24.0))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |_| {
            flat_surface(bg_c, 6.0.into()).border(Border {
                color: border_c,
                width: 1.0,
                radius: 6.0.into(),
            })
        })
        .into()
}

pub(super) fn view_left_panel<'a>(st: &'a DesignStudioState, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let rail_bg = rgba(p.ink_4).scale_alpha(0.35);

    let tab_bar = row![
        small_chip(
            "图层",
            st.left_tab == DesignLeftTab::Layers,
            p,
            Message::Design(DesignMessage::SetLeftTab(DesignLeftTab::Layers)),
        ),
        small_chip(
            "文件",
            st.left_tab == DesignLeftTab::Files,
            p,
            Message::Design(DesignMessage::SetLeftTab(DesignLeftTab::Files)),
        ),
        space::horizontal(),
        text(format!("{} 层", st.doc.layers.len()))
            .size(10.5)
            .font(mono_font())
            .color(ink3),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    let body: Element<'a, Message> = match st.left_tab {
        DesignLeftTab::Layers => {
            // Krita-style quick Blend Mode + Opacity slider for active layer
            let mut docker_top = column![].spacing(6);
            if let Some(sel) = st.selected_node() {
                let mut blend_rows = column![].spacing(3);
                for chunk in BlendMode::ALL.chunks(3) {
                    let mut blend_row = row![].spacing(3);
                    for &bm in chunk {
                        let active = sel.blend_mode == bm;
                        blend_row = blend_row.push(
                            button(
                                text(bm.label())
                                    .size(9.8)
                                    .font(if active { semibold_font() } else { ui_font() })
                                    .shaping(text::Shaping::Advanced)
                                    .color(if active { brand_deep } else { ink2 }),
                            )
                            .padding([3, 6])
                            .style(flat_button(
                                if active { p.brand_soft } else { p.bg_tint_solid },
                                p.bg_tint_hover,
                                ink1,
                                5.0.into(),
                            ))
                            .on_press(Message::Design(DesignMessage::SetBlendMode(bm))),
                        );
                    }
                    blend_rows = blend_rows.push(blend_row);
                }
                let blend_row = blend_rows;
                let opacity_row = row![
                    text("不透明度")
                        .size(10.2)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                    slider(0.05..=1.0, sel.opacity, |v| {
                        Message::Design(DesignMessage::SetOpacity(v))
                    })
                    .step(0.01_f32)
                    .width(Length::Fill)
                    .height(14.0)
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
                    text(format!("{:.0}%", sel.opacity * 100.0))
                        .size(10.2)
                        .font(mono_font())
                        .color(ink2),
                ]
                .spacing(6)
                .align_y(Alignment::Center);

                docker_top = docker_top.push(
                    container(column![blend_row, opacity_row].spacing(6))
                        .padding([6, 7])
                        .style(move |_| flat_surface(p.bg_tint_panel, 8.0.into())),
                );
            }

            let add_bar = row![
                small_chip("+ 矩形", false, p, Message::Design(DesignMessage::AddRect)),
                small_chip("+ 椭圆", false, p, Message::Design(DesignMessage::AddEllipse)),
                small_chip("+ 位图", false, p, Message::Design(DesignMessage::AddRasterLayer)),
                small_chip("+ 照片", true, p, Message::Design(DesignMessage::PickPhotoFile)),
            ]
            .spacing(3);
            docker_top = docker_top.push(add_bar);

            let mut list = column![].spacing(4).width(Length::Fill);
            for node in st.doc.layers.iter().rev() {
                let selected = st.is_selected(&node.id);
                let is_primary = st.selected_id.as_deref() == Some(node.id.as_str());
                let bg = if is_primary {
                    p.brand_soft
                } else if selected {
                    p.brand_mist
                } else {
                    p.bg_paper
                };
                let border_c = if selected {
                    brand.scale_alpha(0.55)
                } else {
                    Color::TRANSPARENT
                };
                let title_color = if !node.visible {
                    ink3
                } else if selected {
                    brand_deep
                } else {
                    ink1
                };
                let id_select = node.id.clone();
                let id_toggle = node.id.clone();
                let id_clip = node.id.clone();
                let id_vis = node.id.clone();
                let id_lock = node.id.clone();

                let mut meta_parts = Vec::new();
                if node.clip_to_below {
                    meta_parts.push("↳蒙版".to_owned());
                }
                if node.layer_mask.is_some() {
                    meta_parts.push("黑白蒙版".to_owned());
                }
                if node.clip_rect.is_some() {
                    meta_parts.push("已裁剪".to_owned());
                }
                if node.is_raster() {
                    meta_parts.push("位图分块".to_owned());
                } else {
                    meta_parts.push(format!("{} · {:.0}%", node.kind_badge(), node.opacity * 100.0));
                }
                let sub_meta = meta_parts.join(" · ");

                let chk_border = if selected {
                    brand
                } else {
                    rgba(p.ink_4).scale_alpha(0.75)
                };
                let chk_content: Element<'a, Message> = if selected {
                    container(chrome_icon(StudioChromeIcon::Check, 10.5, Color::WHITE))
                        .width(Length::Fixed(15.0))
                        .height(Length::Fixed(15.0))
                        .align_x(Alignment::Center)
                        .align_y(Alignment::Center)
                        .into()
                } else {
                    space().width(Length::Fixed(15.0)).height(Length::Fixed(15.0)).into()
                };
                let multi_chk = button(chk_content)
                    .width(Length::Fixed(15.0))
                    .height(Length::Fixed(15.0))
                    .padding(0)
                    .style(move |_, status| {
                        let base_bg = if selected {
                            brand
                        } else if matches!(status, button::Status::Hovered | button::Status::Pressed) {
                            p.bg_tint_hover
                        } else {
                            p.bg_paper
                        };
                        button::Style {
                            background: Some(base_bg.into()),
                            text_color: ink1,
                            border: Border {
                                color: chk_border,
                                width: 1.2,
                                radius: 4.0.into(),
                            },
                            ..button::Style::default()
                        }
                    })
                    .on_press(Message::Design(DesignMessage::ToggleSelectNode(id_toggle)));

                let clip_btn = button(
                    container(chrome_icon(
                        StudioChromeIcon::ClippingMask,
                        12.5,
                        if node.clip_to_below {
                            brand_deep
                        } else {
                            ink3.scale_alpha(0.55)
                        },
                    ))
                    .width(Length::Fixed(20.0))
                    .height(Length::Fixed(22.0))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
                )
                .padding(0)
                .style(flat_button(
                    if node.clip_to_below {
                        p.brand_soft
                    } else {
                        Color::TRANSPARENT
                    },
                    p.bg_tint_hover,
                    ink2,
                    5.0.into(),
                ))
                .on_press(Message::Design(DesignMessage::ToggleClippingMask(id_clip)));

                let row_btn = button(
                    row![
                        layer_thumbnail(node, p),
                        column![
                            text(truncate_display_units(&node.name, 11))
                                .size(11.3)
                                .font(if selected { bold_font() } else { ui_font() })
                                .wrapping(text::Wrapping::None)
                                .shaping(text::Shaping::Advanced)
                                .color(title_color),
                            text(sub_meta)
                                .size(9.3)
                                .font(ui_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        ]
                        .spacing(1)
                        .width(Length::Fill),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([4, 4])
                .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 6.0.into()))
                .on_press(Message::Design(DesignMessage::SelectNode(Some(id_select))));

                let vis_btn = button(
                    container(chrome_icon(
                        if node.visible {
                            StudioChromeIcon::Eye
                        } else {
                            StudioChromeIcon::EyeOff
                        },
                        13.5,
                        if node.visible { ink2 } else { ink3 },
                    ))
                    .width(Length::Fixed(22.0))
                    .height(Length::Fixed(22.0))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
                )
                .padding(0)
                .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink2, 5.0.into()))
                .on_press(Message::Design(DesignMessage::ToggleVisible(id_vis)));

                let lock_btn = button(
                    container(chrome_icon(
                        if node.locked {
                            StudioChromeIcon::Lock
                        } else {
                            StudioChromeIcon::Unlock
                        },
                        13.0,
                        if node.locked { brand_deep } else { ink3.scale_alpha(0.65) },
                    ))
                    .width(Length::Fixed(22.0))
                    .height(Length::Fixed(22.0))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
                )
                .padding(0)
                .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink2, 5.0.into()))
                .on_press(Message::Design(DesignMessage::ToggleLocked(id_lock)));

                list = list.push(
                    container(
                        row![multi_chk, row_btn, clip_btn, vis_btn, lock_btn]
                            .spacing(2)
                            .align_y(Alignment::Center),
                    )
                    .width(Length::Fill)
                    .padding([2, 3])
                    .style(move |_| {
                        flat_surface(bg, 8.0.into()).border(Border {
                            color: border_c,
                            width: if selected { 1.2 } else { 0.0 },
                            radius: 8.0.into(),
                        })
                    }),
                );
            }

            // Crisp icon footer bar (Up, Down, Duplicate, Delete)
            let sel_id = st.selected_id.clone();
            let footer_icon = |icon: StudioChromeIcon, col: Color, msg: Option<Message>| {
                let mut b = button(
                    container(chrome_icon(icon, 14.0, col))
                        .width(Length::Fixed(28.0))
                        .height(Length::Fixed(26.0))
                        .align_x(Alignment::Center)
                        .align_y(Alignment::Center),
                )
                .padding(0)
                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 6.0.into()));
                if let Some(m) = msg {
                    b = b.on_press(m);
                }
                b
            };

            let action_bar = row![
                footer_icon(
                    StudioChromeIcon::ArrowUp,
                    ink2,
                    sel_id.clone().map(|id| Message::Design(DesignMessage::MoveLayerUp(id))),
                ),
                footer_icon(
                    StudioChromeIcon::ArrowDown,
                    ink2,
                    sel_id.map(|id| Message::Design(DesignMessage::MoveLayerDown(id))),
                ),
                footer_icon(
                    StudioChromeIcon::Duplicate,
                    ink2,
                    Some(Message::Design(DesignMessage::DuplicateSelected)),
                ),
                space::horizontal(),
                footer_icon(
                    StudioChromeIcon::Trash,
                    rgba(p.coral),
                    Some(Message::Design(DesignMessage::DeleteSelected)),
                ),
            ]
            .spacing(4)
            .align_y(Alignment::Center);

            column![
                docker_top,
                paper_scroll(list, p).height(Length::Fill),
                action_bar,
            ]
            .spacing(8)
            .height(Length::Fill)
            .into()
        }
        DesignLeftTab::Files => {
            let new_row = row![
                text_input("文件名.svg", &st.new_file_path)
                    .size(11.5)
                    .padding([5, 8])
                    .style(paper_input_style(p))
                    .on_input(|v| Message::Design(DesignMessage::NewFilePathChanged(v)))
                    .on_submit(Message::Design(DesignMessage::CreateNewFile)),
                small_chip("新建", true, p, Message::Design(DesignMessage::CreateNewFile)),
            ]
            .spacing(5)
            .align_y(Alignment::Center);

            let filter_input = text_input("筛选 .svg / .qdesign…", &st.filter)
                .size(11.5)
                .padding([5, 8])
                .style(paper_input_style(p))
                .on_input(|v| Message::Design(DesignMessage::FilterChanged(v)));

            let needle = st.filter.trim().to_lowercase();
            let mut list = column![].spacing(4).width(Length::Fill);
            let mut matched = 0usize;
            for f in &st.files {
                if !needle.is_empty() && !f.rel_path.to_lowercase().contains(&needle) {
                    continue;
                }
                matched += 1;
                let active = st.current_path.as_deref() == Some(f.path.as_str());
                let bg = if active { p.brand_soft } else { p.bg_paper };
                list = list.push(
                    button(
                        column![
                            text(truncate_display_units(&f.name, 22))
                                .size(11.5)
                                .font(if active { bold_font() } else { ui_font() })
                                .shaping(text::Shaping::Advanced)
                                .color(if active { brand_deep } else { ink1 }),
                            text(format!(
                                "{} · .{} · {}B",
                                truncate_display_units(&f.rel_path, 18),
                                f.ext,
                                f.size_bytes
                            ))
                            .size(10.0)
                            .font(mono_font())
                            .color(ink3),
                        ]
                        .spacing(2),
                    )
                    .width(Length::Fill)
                    .padding([6, 8])
                    .style(flat_button(bg, p.bg_tint_hover, ink1, 8.0.into()))
                    .on_press(Message::Design(DesignMessage::OpenFile(f.path.clone()))),
                );
            }
            if matched == 0 {
                list = list.push(
                    text("当前工作区暂无 .svg / .qdesign 文件，可直接新建保存。")
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                );
            }
            column![
                new_row,
                filter_input,
                paper_scroll(list, p).height(Length::Fill),
            ]
            .spacing(8)
            .height(Length::Fill)
            .into()
        }
    };

    container(column![tab_bar, body].spacing(8).height(Length::Fill))
        .width(Length::Fixed(232.0))
        .height(Length::Fill)
        .padding(Padding::from([10, 10]))
        .style(move |_| flat_surface(p.bg_paper, 0.0.into()))
        .into()
}
