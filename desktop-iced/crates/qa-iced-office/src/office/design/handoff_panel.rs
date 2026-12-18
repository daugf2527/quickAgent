//! Lanhu-style Dev Handoff & UI Prototyping Right Panel:
//! - Multi-screen switcher & `+ 新页面` / `导出交互 HTML`
//! - Exact relative X/Y/W/H/Radius/Color/Typography specs
//! - One-click CSS / Tailwind / Rust `iced` snippet copy
//! - One-click 1x / 2x / 3x PNG & SVG slice export
//! - Interactive link binding (`PrototypeLink`) & numbered PRD annotation editor (`PrdAnnotation`)

use super::handoff_code::view_handoff_code_card;
use crate::state::{
    DesignMessage, DesignStudioState, DesignWorkspaceMode, HandoffCodeLang, Message,
};
use crate::theme::{Palette, flat_button, flat_surface, paper_scroll, rgba};
use crate::views::ui::paper_input_style;
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, row, space, text, text_input};
use iced::{Alignment, Color, Element, Length, Padding};
use rust_design::{
    HandoffUnit, NodeKind, Paint, SemanticCodeTarget, extract_design_tokens,
    generate_css_snippet_with_unit, generate_iced_snippet, generate_tailwind_snippet_with_unit,
};

fn sec_title<'a>(label: &'static str, p: Palette) -> Element<'a, Message> {
    text(label)
        .size(11.0)
        .font(semibold_font())
        .shaping(text::Shaping::Advanced)
        .color(rgba(p.ink_2))
        .into()
}

fn handoff_card<'a>(content: impl Into<Element<'a, Message>>, p: Palette) -> Element<'a, Message> {
    container(content)
        .width(Length::Fill)
        .padding([10, 10])
        .style(move |_| flat_surface(p.bg_tint_panel, 10.0.into()))
        .into()
}

fn pill_fill<'a>(label: &'a str, active: bool, p: Palette, msg: Message) -> Element<'a, Message> {
    let bg = if active { p.brand_soft } else { p.bg_paper };
    let fg = if active { rgba(p.brand_deep) } else { rgba(p.ink_2) };
    button(
        container(
            text(label)
                .size(10.4)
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

fn pill<'a>(label: &'a str, active: bool, p: Palette, msg: Message) -> Element<'a, Message> {
    let bg = if active { p.brand_soft } else { p.bg_tint_solid };
    let fg = if active { rgba(p.brand_deep) } else { rgba(p.ink_2) };
    button(
        text(label)
            .size(10.5)
            .font(if active { semibold_font() } else { ui_font() })
            .shaping(text::Shaping::Advanced)
            .color(fg),
    )
    .padding([4, 8])
    .style(flat_button(bg, p.bg_tint_hover, rgba(p.ink_1), 6.0.into()))
    .on_press(msg)
    .into()
}

fn metric_chip<'a>(k: &'static str, v: String, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    container(
        row![
            text(k).size(10.0).color(ink3),
            space::horizontal(),
            text(v).size(10.8).font(mono_font()).color(ink1),
        ]
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([4, 7])
    .style(move |_| flat_surface(p.bg_tint_solid, 6.0.into()))
    .into()
}

pub(super) fn view_handoff_panel<'a>(
    st: &'a DesignStudioState,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);

    let mut body = column![].spacing(10).width(Length::Fill);

    // 1. Multi-screen page list + Quick actions
    let screens = st.doc.effective_screens();
    let active_screen_id = st
        .active_screen_id
        .as_deref()
        .or_else(|| screens.first().map(|s| s.id.as_str()));

    let mut screen_list = column![].spacing(4).width(Length::Fill);
    for s in &screens {
        let is_active = active_screen_id == Some(s.id.as_str());
        let label = format!("{} ({}×{})", s.name, s.width.round() as i32, s.height.round() as i32);
        let bg = if is_active { p.brand_soft } else { p.bg_paper };
        let fg = if is_active { brand_deep } else { ink1 };
        screen_list = screen_list.push(
            button(
                text(label)
                    .size(11.0)
                    .font(if is_active { semibold_font() } else { ui_font() })
                    .shaping(text::Shaping::Advanced)
                    .color(fg),
            )
            .width(Length::Fill)
            .padding([6, 9])
            .style(flat_button(bg, p.bg_tint_hover, ink1, 7.0.into()))
            .on_press(Message::Design(DesignMessage::ProtoFocusScreen(s.id.clone()))),
        );
    }

    body = body.push(handoff_card(
        column![
            row![
                sec_title("原型页面流", p),
                space::horizontal(),
                pill("+ 新页面", true, p, Message::Design(DesignMessage::ProtoAddScreen)),
            ]
            .align_y(Alignment::Center),
            screen_list,
            row![
                pill_fill(
                    if st.show_proto_links { "连线:开" } else { "连线:关" },
                    st.show_proto_links,
                    p,
                    Message::Design(DesignMessage::ProtoToggleLinks),
                ),
                pill_fill(
                    if st.show_prd_pins { "批注:开" } else { "批注:关" },
                    st.show_prd_pins,
                    p,
                    Message::Design(DesignMessage::ProtoTogglePrdPins),
                ),
                pill_fill(
                    if st.proto_dark_variant { "切浅色" } else { "切暗黑" },
                    st.proto_dark_variant,
                    p,
                    Message::Design(DesignMessage::ToggleProtoThemeVariant),
                ),
            ]
            .spacing(5),
            row![
                pill_fill("交互 HTML", false, p, Message::Design(DesignMessage::ExportPrototypeHtml)),
                pill_fill("批量切图", false, p, Message::Design(DesignMessage::ExportBatchSlices)),
                pill_fill("DESIGN.md", false, p, Message::Design(DesignMessage::ExportDesignMd)),
            ]
            .spacing(5),
            row![
                pill_fill("Tokens", false, p, Message::Design(DesignMessage::ExportDesignTokensCss)),
                pill_fill(
                    "React",
                    false,
                    p,
                    Message::Design(DesignMessage::ExportSemanticScreenCode(
                        SemanticCodeTarget::ReactTailwind,
                    )),
                ),
                pill_fill(
                    "HTML",
                    false,
                    p,
                    Message::Design(DesignMessage::ExportSemanticScreenCode(
                        SemanticCodeTarget::HtmlTailwind,
                    )),
                ),
                pill_fill(
                    "Iced",
                    false,
                    p,
                    Message::Design(DesignMessage::ExportSemanticScreenCode(
                        SemanticCodeTarget::RustIced,
                    )),
                ),
            ]
            .spacing(5),
        ]
        .spacing(7),
        p,
    ));

    // 1.5 Multi-unit selector (px / rem / rpx / dp)
    let mut unit_row = row![
        text("标注单位")
            .size(10.5)
            .font(bold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink3),
        space::horizontal(),
    ]
    .spacing(3)
    .align_y(Alignment::Center);
    for u in HandoffUnit::ALL {
        unit_row = unit_row.push(pill(
            u.label(),
            st.handoff_unit == u,
            p,
            Message::Design(DesignMessage::SetHandoffUnit(u)),
        ));
    }
    body = body.push(unit_row);

    // 2. Selected Layer Lanhu Dev Inspection Specs, Codegen & Slice Export
    if let Some(node) = st.selected_node() {
        let screen = st.doc.screen_for_node(node);
        let [bx, by, bw, bh] = node.bounds();
        let rx = bx - screen.x;
        let ry = by - screen.y;
        let fmt_u = |v: f32| st.handoff_unit.format_len(v, screen.width);

        let mut spec_col = column![
            row![
                sec_title("蓝湖标注 · 选中元素", p),
                space::horizontal(),
                text(node.kind_badge())
                    .size(10.0)
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            ]
            .align_y(Alignment::Center),
            text(node.name.as_str())
                .size(12.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            row![
                metric_chip("X", fmt_u(rx), p),
                metric_chip("Y", fmt_u(ry), p),
            ]
            .spacing(4),
            row![
                metric_chip("W", fmt_u(bw), p),
                metric_chip("H", fmt_u(bh), p),
            ]
            .spacing(4),
        ]
        .spacing(5);

        // Color / Radius / Typography details
        match &node.kind {
            NodeKind::Rect { radius, fill, stroke, .. } => {
                spec_col = spec_col.push(row![
                    metric_chip("圆角", fmt_u(*radius), p),
                    metric_chip("不透明", format!("{}%", (node.opacity * 100.0).round() as i32), p),
                ].spacing(4));
                if let Some(c) = fill.solid_color() {
                    let color_val = Color::from_rgba8(c.r, c.g, c.b, c.alpha_f32());
                    let label = match fill {
                        Paint::LinearGradient { from, to, .. } => {
                            format!("{} → {}", from.to_hex(), to.to_hex())
                        }
                        _ => c.to_hex(),
                    };
                    spec_col = spec_col.push(
                        row![
                            container(space::horizontal())
                                .width(Length::Fixed(16.0))
                                .height(Length::Fixed(16.0))
                                .style(move |_| flat_surface(color_val, 4.0.into())),
                            text(format!("填充 {label}"))
                                .size(10.5)
                                .font(mono_font())
                                .color(ink2),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    );
                }
                if let Some(st_s) = stroke {
                    spec_col = spec_col.push(
                        text(format!("描边 {:.1}px · {}", st_s.width, st_s.color.to_hex()))
                            .size(10.5)
                            .font(mono_font())
                            .color(ink2),
                    );
                }
            }
            NodeKind::Text { font_size, bold, color, .. } => {
                spec_col = spec_col.push(row![
                    metric_chip("字号", fmt_u(*font_size), p),
                    metric_chip("字重", if *bold { "600 Bold".into() } else { "400 Reg".into() }, p),
                ].spacing(4));
                spec_col = spec_col.push(
                    text(format!("色值 {}", color.to_hex()))
                        .size(10.5)
                        .font(mono_font())
                        .color(ink2),
                );
            }
            _ => {
                spec_col = spec_col.push(metric_chip(
                    "不透明",
                    format!("{}%", (node.opacity * 100.0).round() as i32),
                    p,
                ));
            }
        }

        // Elevation Drop Shadow badge & quick toggle
        if matches!(node.kind, NodeKind::Rect { .. } | NodeKind::Ellipse { .. }) {
            let sh_txt = match node.shadow {
                Some(sh) => format!("阴影 Y {} · 模糊 {}", fmt_u(sh.dy), fmt_u(sh.blur)),
                None => "阴影：无".to_string(),
            };
            spec_col = spec_col.push(
                row![
                    text(sh_txt).size(10.2).font(mono_font()).color(ink2).width(Length::Fill),
                    pill(
                        if node.shadow.is_some() { "去阴影" } else { "+ 软阴影" },
                        node.shadow.is_some(),
                        p,
                        Message::Design(DesignMessage::ToggleSelectedShadow),
                    ),
                ]
                .align_y(Alignment::Center),
            );
        }

        // One-click Slice Export (1x / 2x / 3x PNG + SVG)
        spec_col = spec_col.push(
            column![
                sec_title("切图导出（透明裁切）", p),
                row![
                    pill("1× PNG", false, p, Message::Design(DesignMessage::ExportSelectedSlicePng(1.0))),
                    pill("2× PNG", true, p, Message::Design(DesignMessage::ExportSelectedSlicePng(2.0))),
                    pill("3× PNG", false, p, Message::Design(DesignMessage::ExportSelectedSlicePng(3.0))),
                    pill("SVG", false, p, Message::Design(DesignMessage::ExportSelectedSliceSvg)),
                ]
                .spacing(4),
            ]
            .spacing(4),
        );

        // One-click CSS / Tailwind / Rust Iced Codegen (respects px/rem/rpx/dp unit!)
        let snippet = match st.handoff_lang {
            HandoffCodeLang::Css => generate_css_snippet_with_unit(
                node,
                [screen.x, screen.y],
                st.handoff_unit,
                screen.width,
            ),
            HandoffCodeLang::Tailwind => generate_tailwind_snippet_with_unit(
                node,
                [screen.x, screen.y],
                st.handoff_unit,
                screen.width,
            ),
            HandoffCodeLang::Iced => generate_iced_snippet(node, [screen.x, screen.y]),
        };
        let mut lang_tabs = row![].spacing(4);
        for lang in HandoffCodeLang::ALL {
            lang_tabs = lang_tabs.push(pill(
                lang.label(),
                st.handoff_lang == lang,
                p,
                Message::Design(DesignMessage::SetHandoffCodeLang(lang)),
            ));
        }
        let code_box = view_handoff_code_card(&snippet, st.handoff_lang, st.handoff_unit.label(), p);

        spec_col = spec_col.push(
            column![
                sec_title("代码交付", p),
                lang_tabs,
                code_box,
            ]
            .spacing(5),
        );

        // Prototype link binding for selected element
        let existing_link = st
            .doc
            .links
            .iter()
            .find(|l| l.source_layer_id == node.id);
        let mut link_col = column![sec_title("交互跳转连线", p)].spacing(4);
        if let Some(link) = existing_link {
            let target_name = screens
                .iter()
                .find(|s| s.id == link.target_screen_id)
                .map(|s| s.name.as_str())
                .unwrap_or(link.target_screen_id.as_str());
            link_col = link_col.push(
                row![
                    text(format!("点击 → {target_name}"))
                        .size(11.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep)
                        .width(Length::Fill),
                    pill(
                        "解绑",
                        false,
                        p,
                        Message::Design(DesignMessage::ProtoRemoveLink(link.id.clone())),
                    ),
                ]
                .align_y(Alignment::Center),
            );
        }
        if screens.len() > 1 {
            let mut target_row = column![].spacing(3);
            for target in &screens {
                if target.id == screen.id {
                    continue;
                }
                let btn_label = format!("绑定跳转 → {}", target.name);
                target_row = target_row.push(
                    button(
                        text(btn_label)
                            .size(10.5)
                            .shaping(text::Shaping::Advanced)
                            .color(ink2),
                    )
                    .width(Length::Fill)
                    .padding([4, 7])
                    .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 6.0.into()))
                    .on_press(Message::Design(DesignMessage::ProtoBindLink {
                        source_layer_id: node.id.clone(),
                        target_screen_id: target.id.clone(),
                        label: format!("跳转 {}", target.name),
                    })),
                );
            }
            link_col = link_col.push(target_row);
        } else {
            link_col = link_col.push(
                text("点击上方「+ 新页面」即可绑定多屏点击跳转。")
                    .size(10.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            );
        }

        spec_col = spec_col.push(link_col);
        body = body.push(spec_col);
    } else {
        let hint = if st.workspace_mode == DesignWorkspaceMode::Inspect {
            "在画布点击任意元素查看精确坐标、CSS/Tailwind/Iced 代码与切图；选中后悬停其他图层即可测蓝湖红线间距。"
        } else {
            "点击画布上任意图层，即可查看蓝湖标注、复制代码、导切图或绑定页面跳转。"
        };
        body = body.push(
            container(
                text(hint)
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .width(Length::Fill)
            .padding([10, 10])
            .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())),
        );
    }

    // 3. Numbered Lanhu PRD Annotations List + Quick Add
    let mut prd_col = column![sec_title("PRD 需求批注", p)].spacing(5);
    for ann in &st.doc.annotations {
        let badge = container(
            text(ann.number.to_string())
                .size(10.0)
                .font(bold_font())
                .color(Color::WHITE),
        )
        .width(Length::Fixed(18.0))
        .height(Length::Fixed(18.0))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(|_| flat_surface(Color::from_rgb8(0xEF, 0x44, 0x44), 9.0.into()));

        prd_col = prd_col.push(
            container(
                column![
                    row![
                        badge,
                        text(ann.title.as_str())
                            .size(11.0)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1)
                            .width(Length::Fill),
                        pill(
                            "删",
                            false,
                            p,
                            Message::Design(DesignMessage::ProtoDeleteAnnotation(ann.id.clone())),
                        ),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                    text(ann.body.as_str())
                        .size(10.5)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                ]
                .spacing(4),
            )
            .width(Length::Fill)
            .padding([7, 8])
            .style(move |_| flat_surface(p.bg_tint_solid, 7.0.into())),
        );
    }

    prd_col = prd_col.push(
        column![
            text_input("新 PRD 批注标题（吸附到当前选中元素）", &st.new_prd_title)
                .size(11.0)
                .padding([5, 8])
                .style(paper_input_style(p))
                .on_input(|v| Message::Design(DesignMessage::ProtoPrdTitleChanged(v))),
            text_input("详细交互/校验/边界说明...", &st.new_prd_body)
                .size(11.0)
                .padding([5, 8])
                .style(paper_input_style(p))
                .on_input(|v| Message::Design(DesignMessage::ProtoPrdBodyChanged(v))),
            pill(
                "+ 打上 PRD 红点批注",
                true,
                p,
                Message::Design(DesignMessage::ProtoAddAnnotation),
            ),
        ]
        .spacing(4),
    );
    body = body.push(prd_col);

    // 4. Global Design Tokens Summary (Color Palette + Typography Scale)
    let tokens = extract_design_tokens(&st.doc);
    if !tokens.colors.is_empty() {
        let mut swatch_rows = column![].spacing(4);
        for chunk in tokens.colors.chunks(6) {
            let mut r = row![].spacing(4);
            for tok in chunk {
                let c = rust_design::Rgba8::from_hex(&tok.hex).unwrap_or(rust_design::Rgba8::BLACK);
                let col_c = Color::from_rgba8(c.r, c.g, c.b, c.alpha_f32());
                r = r.push(
                    container(space::horizontal())
                        .width(Length::Fixed(28.0))
                        .height(Length::Fixed(18.0))
                        .style(move |_| flat_surface(col_c, 5.0.into())),
                );
            }
            swatch_rows = swatch_rows.push(r);
        }
        let radii_line = if tokens.radii_px.is_empty() {
            "圆角：默认".into()
        } else {
            format!(
                "圆角：{}",
                tokens
                    .radii_px
                    .iter()
                    .map(|r| format!("{r}px"))
                    .collect::<Vec<_>>()
                    .join(" / ")
            )
        };
        body = body.push(
            column![
                sec_title("全局设计规范 (Design Tokens)", p),
                swatch_rows,
                text(radii_line).size(10.2).font(mono_font()).color(ink3),
            ]
            .spacing(5),
        );
    }

    paper_scroll(container(body).padding(Padding::from([6, 10])).width(Length::Fill), p)
        .height(Length::Fill)
        .into()
}
