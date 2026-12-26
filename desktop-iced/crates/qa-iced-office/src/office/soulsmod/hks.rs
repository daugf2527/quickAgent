//! Tab 3: HKS Signal & Memory-Slot Studio with side-by-side Mod A vs Mod B
//! Lua function viewer, one-click merge actions, and WeaponIDList.lua auto-generator.

use super::metric_card;
use crate::state::{Message, SoulsModField, SoulsModMessage, SoulsModStudioState};
use crate::theme::{Palette, borderless_input, flat_button, flat_surface, paper_scroll, rgba};
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, row, space, text, text_input};
use iced::{Alignment, Color, Element, Length, Padding};
use serde_json::Value;

pub(super) fn view_hks_tab<'a>(
    st: &'a SoulsModStudioState,
    scan: Option<&'a Value>,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let toolbar = container(
        row![
            text("HKS 脚本融合与 Havok 内存槽位体检")
                .size(12.5)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            space::horizontal(),
            button(
                text("运行 HKS 三路体检")
                    .size(11.2)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(p.brand_ink),
            )
            .padding([5, 11])
            .style(flat_button(brand, brand_deep, p.brand_ink, 7.0.into()))
            .on_press(Message::SoulsMod(SoulsModMessage::RunHksAudit)),
            button(
                text("自动生成 WeaponIDList.lua")
                    .size(11.2)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([5, 11])
            .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 7.0.into()))
            .on_press(Message::SoulsMod(SoulsModMessage::GenerateWeaponList)),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .padding(Padding::from([8, 12]))
    .style(move |_| flat_surface(p.bg_paper, 10.0.into()));

    let Some(audit) = scan.and_then(|s| s.get("hks_audit")).filter(|v| !v.is_null()) else {
        return column![
            toolbar,
            container(
                text("尚未运行 HKS 体检。点击右上角「运行 HKS 三路体检」，或在顶部配置 Mod A / Mod B 后点击「扫描资产与信号」。")
                    .size(12.2)
                    .font(ui_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding(20)
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
        ]
        .spacing(8)
        .width(Length::Fill)
        .height(Length::Fill)
        .into();
    };

    let funcs = audit["total_functions"].as_u64().unwrap_or(0);
    let conf_n = audit["conflicting_functions"].as_array().map(|a| a.len()).unwrap_or(0);
    let mem_n = audit["memory_slot_clashes"].as_array().map(|a| a.len()).unwrap_or(0);
    let red_n = audit["redline_warnings"].as_array().map(|a| a.len()).unwrap_or(0);

    let metrics = row![
        metric_card("已切片 Lua 函数", funcs.to_string(), ink1, p),
        metric_card("冲突函数", conf_n.to_string(), Color::from_rgb(0.84, 0.45, 0.12), p),
        metric_card(
            "Havok 内存槽位撞值",
            mem_n.to_string(),
            if mem_n > 0 { Color::from_rgb(0.84, 0.24, 0.24) } else { brand_deep },
            p,
        ),
        metric_card(
            "骑马 / SpEffect 红线",
            red_n.to_string(),
            if red_n > 0 { Color::from_rgb(0.84, 0.24, 0.24) } else { brand_deep },
            p,
        ),
    ]
    .spacing(10)
    .width(Length::Fill);

    // Left: Redline warnings + searchable conflicting functions
    let fn_search = container(
        text_input("筛选冲突函数（如 ExecGuard / Ride / Update）…", &st.hks_query)
            .on_input(|v| Message::SoulsMod(SoulsModMessage::FieldChanged(SoulsModField::HksQuery, v)))
            .size(11.2)
            .padding([5, 8])
            .style(borderless_input(p)),
    )
    .width(Length::Fill)
    .style(move |_| flat_surface(p.bg_tint_solid, 7.0.into()));

    let q = st.hks_query.trim().to_ascii_lowercase();
    let mut left_list = column![].spacing(4).width(Length::Fill);

    if let Some(reds) = audit["redline_warnings"].as_array() {
        for w in reds.iter().take(8) {
            let title = w["title"].as_str().unwrap_or("");
            let detail = w["detail"].as_str().unwrap_or("");
            left_list = left_list.push(
                container(
                    column![
                        text(format!("🔴 {title}"))
                            .size(11.0)
                            .font(bold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(Color::from_rgb(0.84, 0.24, 0.24)),
                        text(detail)
                            .size(10.3)
                            .font(ui_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink2),
                    ]
                    .spacing(2),
                )
                .width(Length::Fill)
                .padding(Padding::from([6, 8]))
                .style(move |_| flat_surface(p.bg_tint_solid, 7.0.into())),
            );
        }
    }

    if let Some(confs) = audit["conflicting_functions"].as_array() {
        for c in confs {
            let fname = c["function_name"].as_str().unwrap_or("");
            if !q.is_empty() && !fname.to_ascii_lowercase().contains(&q) {
                continue;
            }
            let crit = c["is_critical_state"].as_bool().unwrap_or(false);
            let active = st.selected_hks_fn.as_deref() == Some(fname);
            left_list = left_list.push(
                button(
                    row![
                        text(if crit { "⚠" } else { "•" })
                            .size(11.0)
                            .color(if crit { Color::from_rgb(0.84, 0.24, 0.24) } else { Color::from_rgb(0.82, 0.48, 0.12) }),
                        text(fname)
                            .size(11.2)
                            .font(if active { bold_font() } else { mono_font() })
                            .color(if active { brand_deep } else { ink1 })
                            .width(Length::Fill),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding(Padding::from([5, 8]))
                .style(flat_button(
                    if active { p.brand_soft } else { Color::TRANSPARENT },
                    p.bg_tint_hover,
                    ink1,
                    6.0.into(),
                ))
                .on_press(Message::SoulsMod(SoulsModMessage::InspectHksFunction(fname.to_owned()))),
            );
        }
    }

    let left_col = container(
        column![
            fn_search,
            paper_scroll(left_list, p)
                .width(Length::Fill)
                .height(Length::Fill),
        ]
        .spacing(6)
        .height(Length::Fill),
    )
    .width(Length::Fixed(310.0))
    .height(Length::Fill)
    .padding(Padding::from([9, 10]))
    .style(move |_| flat_surface(p.bg_paper, 12.0.into()));

    // Right: Side-by-side Mod A vs Mod B Lua source comparison
    let right_col = if let Some(ref detail) = st.hks_fn_detail {
        let fname = detail["function_name"].as_str().unwrap_or("");
        let body_a = detail["mod_a_body"].as_str().unwrap_or("-- Mod A 未定义此函数");
        let body_b = detail["mod_b_body"].as_str().unwrap_or("-- Mod B 未定义此函数");

        let code_pane = |title: &'static str, code: &'a str, accent: Color| {
            let preview: String = code.lines().take(120).collect::<Vec<_>>().join("\n");
            container(
                column![
                    text(title).size(11.2).font(bold_font()).shaping(text::Shaping::Advanced).color(accent),
                    paper_scroll(
                        text(preview).size(10.4).font(mono_font()).color(ink1),
                        p,
                    )
                    .width(Length::Fill)
                    .height(Length::Fill),
                ]
                .spacing(6)
                .height(Length::Fill),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(Padding::from([8, 10]))
            .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into()))
        };

        container(
            column![
                row![
                    text(format!("函数源码对比 · {fname}"))
                        .size(12.2)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    space::horizontal(),
                    button(text("写入采用 Mod A").size(10.8).font(semibold_font()).shaping(text::Shaping::Advanced).color(brand_deep))
                        .padding([4, 10])
                        .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 6.0.into()))
                        .on_press(Message::SoulsMod(SoulsModMessage::ApplyHksSide("a".into()))),
                    button(text("写入采用 Mod B").size(10.8).font(semibold_font()).shaping(text::Shaping::Advanced).color(Color::from_rgb(0.14, 0.50, 0.85)))
                        .padding([4, 10])
                        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, Color::from_rgb(0.14, 0.50, 0.85), 6.0.into()))
                        .on_press(Message::SoulsMod(SoulsModMessage::ApplyHksSide("b".into()))),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                row![
                    code_pane("Mod A 实现", body_a, brand_deep),
                    code_pane("Mod B 实现", body_b, Color::from_rgb(0.14, 0.50, 0.85)),
                ]
                .spacing(8)
                .width(Length::Fill)
                .height(Length::Fill),
            ]
            .spacing(8)
            .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding::from([10, 12]))
        .style(move |_| flat_surface(p.bg_paper, 12.0.into()))
    } else {
        container(
            text("← 点击左侧任意冲突函数，即可展开 Mod A / Mod B 双栏 Lua 源码对比，并一键写入经过 Lua 块平衡校验的合并缓冲。")
                .size(12.0)
                .font(ui_font())
                .shaping(text::Shaping::Advanced)
                .color(ink2),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(20)
        .style(move |_| flat_surface(p.bg_paper, 12.0.into()))
    };

    column![
        toolbar,
        metrics,
        row![left_col, right_col]
            .spacing(10)
            .width(Length::Fill)
            .height(Length::Fill),
    ]
    .spacing(8)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}
