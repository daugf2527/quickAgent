//! Tab 1: Asset & Conflict Radar with category filtering and direct jump into
//! Param Editor, Container Explorer, or FLVER2 → Studio3D 3D Viewport.

use super::{metric_card, pill_btn};
use crate::state::{Message, SoulsModField, SoulsModMessage, SoulsModStudioState};
use crate::theme::{Palette, borderless_input, flat_button, flat_surface, paper_scroll, rgba};
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, row, space, text, text_input};
use iced::{Alignment, Color, Element, Length, Padding};
use serde_json::Value;

fn resolve_asset_abs(st: &SoulsModStudioState, rel: &str, status: &str) -> Option<String> {
    let base_raw = if status == "only_b" {
        &st.mod_b_dir
    } else {
        &st.mod_a_dir
    };
    let base = std::path::Path::new(base_raw.trim());
    for root in [base.join("mod"), base.to_path_buf()] {
        let cand = root.join(rel);
        if cand.is_file() {
            return Some(cand.to_string_lossy().replace('\\', "/"));
        }
    }
    None
}

fn is_model_asset(rel: &str) -> bool {
    let low = rel.to_ascii_lowercase();
    if low.ends_with("c0000.chrbnd.dcx") {
        // Player base c0000.chrbnd only contains skeleton/dummies; player meshes live in parts/*.partsbnd.dcx
        return false;
    }
    low.ends_with(".partsbnd.dcx") || low.ends_with(".chrbnd.dcx") || low.ends_with(".flver") || low.ends_with(".flver.dcx")
}

fn is_container_asset(rel: &str) -> bool {
    let low = rel.to_ascii_lowercase();
    low.ends_with(".anibnd.dcx")
        || low.ends_with(".behbnd.dcx")
        || low.ends_with(".partsbnd.dcx")
        || low.ends_with(".chrbnd.dcx")
        || low.ends_with(".tpf.dcx")
        || low.ends_with(".ffxbnd.dcx")
}

pub(super) fn view_radar_tab<'a>(
    st: &'a SoulsModStudioState,
    scan: Option<&'a Value>,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);

    let Some(sc) = scan else {
        return container(
            column![
                text("尚未扫描 Mod 资产与信号注册表")
                    .size(15.0)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                text("在顶部填入 Mod A / Mod B 目录后点击「扫描资产与信号」即可开始：\n• ② 参数编辑器：像 Smithbox 一样三栏浏览、搜索、修改字段、复制/新建行、导入导出 CSV 并写回 regulation.bin\n• ③ HKS 脚本对比：双栏查看冲突 Lua 函数、Havok 内存槽位撞值与骑马红线\n• ④ 容器与 Studio3D：解包 BND4/DCX，一键把法魂/法环武器与角色 FLVER2 模型送进 Studio3D 实时 3D 视口！")
                    .size(12.2)
                    .font(ui_font())
                    .line_height(1.55)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            ]
            .spacing(10),
        )
        .padding(24)
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_paper, 14.0.into()))
        .into();
    };

    let total_assets = sc["total_assets"].as_u64().unwrap_or(0);
    let conflict_assets = sc["conflict_assets"].as_u64().unwrap_or(0);
    let reg_tables = sc["regulation_a_tables"]
        .as_array()
        .map(|a| a.len())
        .unwrap_or(0)
        .max(sc["regulation_b_tables"].as_array().map(|a| a.len()).unwrap_or(0));
    let model_count = sc["assets"]
        .as_array()
        .map(|a| a.iter().filter(|x| is_model_asset(x["rel_path"].as_str().unwrap_or(""))).count())
        .unwrap_or(0);

    let metrics = row![
        metric_card("总注册资产", total_assets.to_string(), ink1, p),
        metric_card(
            "文件级冲突",
            conflict_assets.to_string(),
            if conflict_assets > 0 { Color::from_rgb(0.84, 0.24, 0.24) } else { brand_deep },
            p,
        ),
        metric_card("regulation.bin 表", reg_tables.to_string(), brand_deep, p),
        metric_card("可预览 3D 模型 (FLVER)", model_count.to_string(), Color::from_rgb(0.14, 0.50, 0.85), p),
    ]
    .spacing(10)
    .width(Length::Fill);

    let filter_bar = container(
        row![
            pill_btn("全部", st.radar_filter == "all", Message::SoulsMod(SoulsModMessage::SetRadarFilter("all".into())), p),
            pill_btn("仅冲突", st.radar_filter == "conflict", Message::SoulsMod(SoulsModMessage::SetRadarFilter("conflict".into())), p),
            pill_btn("3D 模型 (FLVER)", st.radar_filter == "models", Message::SoulsMod(SoulsModMessage::SetRadarFilter("models".into())), p),
            pill_btn("动画与行为树", st.radar_filter == "behavior", Message::SoulsMod(SoulsModMessage::SetRadarFilter("behavior".into())), p),
            pill_btn("HKS 脚本", st.radar_filter == "hks", Message::SoulsMod(SoulsModMessage::SetRadarFilter("hks".into())), p),
            space::horizontal(),
            container(
                text_input("搜索路径（如 wp_a_ / c0000 / regulation）…", &st.radar_query)
                    .on_input(|v| Message::SoulsMod(SoulsModMessage::FieldChanged(SoulsModField::RadarQuery, v)))
                    .size(11.5)
                    .padding([4, 9])
                    .style(borderless_input(p)),
            )
            .width(Length::Fixed(280.0))
            .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())),
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .padding(Padding::from([7, 12]))
    .style(move |_| flat_surface(p.bg_paper, 10.0.into()));

    let q = st.radar_query.trim().to_ascii_lowercase();
    let mut list = column![].spacing(5).width(Length::Fill);
    let mut shown = 0usize;

    if let Some(assets) = sc["assets"].as_array() {
        for item in assets {
            let rel = item["rel_path"].as_str().unwrap_or("");
            let cat = item["category"].as_str().unwrap_or("other");
            let status = item["status"].as_str().unwrap_or("only_a");
            let low = rel.to_ascii_lowercase();
            if !q.is_empty() && !low.contains(&q) && !cat.to_ascii_lowercase().contains(&q) {
                continue;
            }
            let keep = match st.radar_filter.as_str() {
                "conflict" => status == "conflict",
                "models" => is_model_asset(rel),
                "behavior" => low.ends_with(".anibnd.dcx") || low.ends_with(".behbnd.dcx"),
                "hks" => cat == "hks_lua" || low.ends_with(".hks") || low.ends_with(".lua"),
                _ => true,
            };
            if !keep {
                continue;
            }
            if shown >= 180 {
                break;
            }
            shown += 1;

            let (st_label, st_col) = match status {
                "conflict" => ("冲突", Color::from_rgb(0.84, 0.24, 0.24)),
                "identical" => ("一致", ink3),
                "only_b" => ("仅 Mod B", Color::from_rgb(0.15, 0.48, 0.85)),
                _ => ("仅 Mod A", brand_deep),
            };

            let mut r = row![
                text(st_label)
                    .size(10.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(st_col)
                    .width(Length::Fixed(62.0)),
                text(cat)
                    .size(10.2)
                    .font(mono_font())
                    .color(ink3)
                    .width(Length::Fixed(108.0)),
                text(rel)
                    .size(11.4)
                    .font(mono_font())
                    .color(ink1)
                    .width(Length::Fill),
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            if low == "regulation.bin" {
                r = r.push(
                    button(
                        text("在参数表打开")
                            .size(10.6)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    )
                    .padding([3, 9])
                    .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 6.0.into()))
                    .on_press(Message::SoulsMod(SoulsModMessage::SetTab("params".into()))),
                );
            } else if low.ends_with("c0000.hks") {
                r = r.push(
                    button(
                        text("HKS 对比")
                            .size(10.6)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    )
                    .padding([3, 9])
                    .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 6.0.into()))
                    .on_press(Message::SoulsMod(SoulsModMessage::SetTab("hks".into()))),
                );
            } else if is_model_asset(rel) {
                if let Some(abs) = resolve_asset_abs(st, rel, status) {
                    let abs2 = abs.clone();
                    r = r
                        .push(
                            button(
                                text("查看容器")
                                    .size(10.5)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink2),
                            )
                            .padding([3, 8])
                            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 6.0.into()))
                            .on_press(Message::SoulsMod(SoulsModMessage::BrowseContainer(abs2))),
                        )
                        .push(
                            button(
                                text("3D 预览 (Studio3D)")
                                    .size(10.6)
                                    .font(bold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(Color::WHITE),
                            )
                            .padding([3, 10])
                            .style(flat_button(
                                Color::from_rgb(0.14, 0.50, 0.85),
                                Color::from_rgb(0.10, 0.40, 0.72),
                                Color::WHITE,
                                6.0.into(),
                            ))
                            .on_press(Message::SoulsMod(SoulsModMessage::SendFlverToStudio3D(abs, None))),
                        );
                }
            } else if is_container_asset(rel) {
                if let Some(abs) = resolve_asset_abs(st, rel, status) {
                    r = r.push(
                        button(
                            text("展开容器")
                                .size(10.5)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink2),
                        )
                        .padding([3, 8])
                        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 6.0.into()))
                        .on_press(Message::SoulsMod(SoulsModMessage::BrowseContainer(abs))),
                    );
                }
            }

            list = list.push(
                container(r)
                    .padding(Padding::from([5, 10]))
                    .style(move |_| flat_surface(p.bg_paper, 8.0.into())),
            );
        }
    }

    if shown == 0 {
        list = list.push(
            container(
                text("当前筛选条件下没有匹配的资产。")
                    .size(12.0)
                    .font(ui_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .padding(16),
        );
    }

    column![
        metrics,
        filter_bar,
        paper_scroll(list, p)
            .height(Length::Fill)
            .width(Length::Fill),
    ]
    .spacing(8)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}
