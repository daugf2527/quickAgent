//! Tab 4: BND4/DCX Container Explorer, FLVER2 → Studio3D 3D Model Bridge,
//! Live AI/Human Activity Timeline & ModEngine Pack Status.

use crate::state::{Message, SoulsModField, SoulsModMessage, SoulsModStudioState};
use crate::theme::{Palette, borderless_input, flat_button, flat_surface, paper_scroll, rgba};
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, row, space, text, text_input};
use iced::{Alignment, Color, Element, Length, Padding};
use serde_json::Value;

fn resolve_abs(st: &SoulsModStudioState, rel: &str, status: &str) -> Option<String> {
    let base_raw = if status == "only_b" { &st.mod_b_dir } else { &st.mod_a_dir };
    let base = std::path::Path::new(base_raw.trim());
    for root in [base.join("mod"), base.to_path_buf()] {
        let cand = root.join(rel);
        if cand.is_file() {
            return Some(cand.to_string_lossy().replace('\\', "/"));
        }
    }
    None
}

pub(super) fn view_containers_tab<'a>(
    st: &'a SoulsModStudioState,
    snap: Option<&'a Value>,
    scan: Option<&'a Value>,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);

    // Top container path bar + direct actions
    let cur_path = st.container_path.clone();
    let cur_path_2 = st.container_path.clone();
    let cur_path_3 = st.container_path.clone();

    let path_bar = container(
        row![
            container(
                text_input("输入任意 .partsbnd.dcx / .chrbnd.dcx / .anibnd.dcx / .behbnd.dcx / .flver 路径…", &st.container_path)
                    .on_input(|v| Message::SoulsMod(SoulsModMessage::FieldChanged(SoulsModField::ContainerPath, v)))
                    .size(11.4)
                    .padding([5, 9])
                    .style(borderless_input(p)),
            )
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 7.0.into())),
            button(text("展开条目").size(11.0).font(semibold_font()).shaping(text::Shaping::Advanced).color(brand_deep))
                .padding([5, 11])
                .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 7.0.into()))
                .on_press(Message::SoulsMod(SoulsModMessage::BrowseContainer(cur_path))),
            button(text("解包到目录").size(11.0).font(semibold_font()).shaping(text::Shaping::Advanced).color(ink1))
                .padding([5, 10])
                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 7.0.into()))
                .on_press(Message::SoulsMod(SoulsModMessage::UnpackContainer(cur_path_2))),
            button(text("送入 Studio3D 预览 (FLVER2)").size(11.0).font(bold_font()).shaping(text::Shaping::Advanced).color(Color::WHITE))
                .padding([5, 12])
                .style(flat_button(
                    Color::from_rgb(0.14, 0.50, 0.85),
                    Color::from_rgb(0.10, 0.40, 0.72),
                    Color::WHITE,
                    7.0.into(),
                ))
                .on_press(Message::SoulsMod(SoulsModMessage::SendFlverToStudio3D(cur_path_3, None))),
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .padding(Padding::from([8, 12]))
    .style(move |_| flat_surface(p.bg_paper, 10.0.into()));

    // Left: Quick-pick models & key BND4 containers discovered in scan
    let mut quick_list = column![].spacing(4).width(Length::Fill);
    if let Some(assets) = scan.and_then(|s| s["assets"].as_array()) {
        let mut count = 0usize;
        for item in assets {
            let rel = item["rel_path"].as_str().unwrap_or("");
            let status = item["status"].as_str().unwrap_or("only_a");
            let low = rel.to_ascii_lowercase();
            let is_flver_bnd = low.ends_with(".partsbnd.dcx") || low.ends_with(".chrbnd.dcx");
            let is_anim_bnd = low.ends_with(".anibnd.dcx") || low.ends_with(".behbnd.dcx");
            if !is_flver_bnd && !is_anim_bnd {
                continue;
            }
            if count >= 80 {
                break;
            }
            let Some(abs) = resolve_abs(st, rel, status) else { continue };
            count += 1;
            let abs2 = abs.clone();
            let mut r = row![
                text(if is_flver_bnd { "3D" } else { "BND" })
                    .size(9.8)
                    .font(bold_font())
                    .color(if is_flver_bnd { Color::from_rgb(0.14, 0.50, 0.85) } else { brand_deep })
                    .width(Length::Fixed(30.0)),
                text(rel).size(10.8).font(mono_font()).color(ink1).width(Length::Fill),
            ]
            .spacing(5)
            .align_y(Alignment::Center);
            if is_flver_bnd {
                r = r.push(
                    button(text("3D").size(9.8).font(bold_font()).color(Color::WHITE))
                        .padding([2, 7])
                        .style(flat_button(
                            Color::from_rgb(0.14, 0.50, 0.85),
                            Color::from_rgb(0.10, 0.40, 0.72),
                            Color::WHITE,
                            5.0.into(),
                        ))
                        .on_press(Message::SoulsMod(SoulsModMessage::SendFlverToStudio3D(abs2, None))),
                );
            }
            quick_list = quick_list.push(
                button(r)
                    .width(Length::Fill)
                    .padding(Padding::from([5, 8]))
                    .style(flat_button(
                        if st.container_path == abs { p.brand_soft } else { Color::TRANSPARENT },
                        p.bg_tint_hover,
                        ink1,
                        6.0.into(),
                    ))
                    .on_press(Message::SoulsMod(SoulsModMessage::BrowseContainer(abs))),
            );
        }
        if count == 0 {
            quick_list = quick_list.push(
                text("扫描 Mod 后此处会自动列出武器/角色 .partsbnd.dcx、.chrbnd.dcx 及动作/行为树 .anibnd/.behbnd。")
                    .size(11.3)
                    .font(ui_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            );
        }
    }

    let left_col = container(
        column![
            text("快捷容器 & 3D 模型列表")
                .size(11.5)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            paper_scroll(quick_list, p)
                .width(Length::Fill)
                .height(Length::Fill),
        ]
        .spacing(6)
        .height(Length::Fill),
    )
    .width(Length::Fixed(320.0))
    .height(Length::Fill)
    .padding(Padding::from([9, 10]))
    .style(move |_| flat_surface(p.bg_paper, 12.0.into()));

    // Center: Unpacked/Inspected BND4 entries
    let mut entry_list = column![].spacing(4).width(Length::Fill);
    let cq = st.container_query.trim().to_ascii_lowercase();
    if let Some(ref cd) = st.container_detail {
        let codec = cd["codec"].as_str().unwrap_or("");
        let ecount = cd["entry_count"].as_u64().unwrap_or(0);
        entry_list = entry_list.push(
            text(format!("压缩格式: {codec} · 共 {ecount} 个内部条目"))
                .size(11.2)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(brand_deep),
        );
        if let Some(entries) = cd["sample_entries"].as_array() {
            for (idx, e) in entries.iter().enumerate() {
                let id = e["id"].as_i64().unwrap_or(0);
                let nm = e["name"].as_str().unwrap_or("");
                let kind = e["kind"].as_str().unwrap_or("");
                let sz = e["size"].as_u64().unwrap_or(0);
                if !cq.is_empty() && !nm.to_ascii_lowercase().contains(&cq) {
                    continue;
                }
                let is_flver = nm.to_ascii_lowercase().ends_with(".flver");
                let mut erow = row![
                    text(format!("#{id}")).size(10.3).font(mono_font()).color(ink3).width(Length::Fixed(78.0)),
                    text(kind).size(10.0).font(mono_font()).color(brand_deep).width(Length::Fixed(72.0)),
                    text(nm).size(10.8).font(mono_font()).color(ink1).width(Length::Fill),
                    text(format!("{} KB", (sz + 1023) / 1024)).size(10.2).font(mono_font()).color(ink3),
                ]
                .spacing(6)
                .align_y(Alignment::Center);
                if is_flver {
                    let cp = st.container_path.clone();
                    erow = erow.push(
                        button(text("在 Studio3D 打开").size(10.0).font(bold_font()).shaping(text::Shaping::Advanced).color(Color::WHITE))
                            .padding([3, 8])
                            .style(flat_button(
                                Color::from_rgb(0.14, 0.50, 0.85),
                                Color::from_rgb(0.10, 0.40, 0.72),
                                Color::WHITE,
                                5.0.into(),
                            ))
                            .on_press(Message::SoulsMod(SoulsModMessage::SendFlverToStudio3D(cp, Some(idx)))),
                    );
                }
                entry_list = entry_list.push(
                    container(erow)
                        .padding(Padding::from([5, 8]))
                        .style(move |_| flat_surface(p.bg_tint_solid, 6.0.into())),
                );
            }
        }
    } else {
        entry_list = entry_list.push(
            text("← 点选左侧任意武器/角色/动画容器，即可查看内部 BND4 条目，并一键把 .flver 网格送入 Studio3D 3D 视口！")
                .size(11.8)
                .font(ui_font())
                .shaping(text::Shaping::Advanced)
                .color(ink2),
        );
    }

    let center_col = container(
        column![
            row![
                text("BND4 / DCX 内部条目")
                    .size(11.5)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                space::horizontal(),
                container(
                    text_input("筛选内部条目…", &st.container_query)
                        .on_input(|v| Message::SoulsMod(SoulsModMessage::FieldChanged(SoulsModField::ContainerQuery, v)))
                        .size(10.8)
                        .padding([3, 7])
                        .style(borderless_input(p)),
                )
                .width(Length::Fixed(180.0))
                .style(move |_| flat_surface(p.bg_tint_solid, 6.0.into())),
            ]
            .align_y(Alignment::Center),
            paper_scroll(entry_list, p)
                .width(Length::Fill)
                .height(Length::Fill),
        ]
        .spacing(6)
        .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .padding(Padding::from([9, 10]))
    .style(move |_| flat_surface(p.bg_paper, 12.0.into()));

    // Right: Live AI / Human Activity Timeline & Outpack Info
    let last_out = snap
        .and_then(|s| s["last_pack_output"].as_str())
        .unwrap_or("尚未出包");
    let mut log_col = column![].spacing(4).width(Length::Fill);
    if st.activity_log.is_empty() {
        log_col = log_col.push(
            text("实时操作流水：无论人工点击还是 AI 调用 soulsmod__* 工具，都会在此同步记录。")
                .size(11.0)
                .font(ui_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        );
    } else {
        for line in st.activity_log.iter().rev() {
            log_col = log_col.push(
                container(
                    text(line)
                        .size(10.5)
                        .font(mono_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                )
                .width(Length::Fill)
                .padding(Padding::from([5, 7]))
                .style(move |_| flat_surface(p.bg_tint_solid, 6.0.into())),
            );
        }
    }

    let right_col = container(
        column![
            text("AI / 人工实时操作流水")
                .size(11.5)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            text(format!("最近整合包：{last_out}"))
                .size(10.3)
                .font(mono_font())
                .color(brand_deep),
            paper_scroll(log_col, p)
                .width(Length::Fill)
                .height(Length::Fill),
        ]
        .spacing(6)
        .height(Length::Fill),
    )
    .width(Length::Fixed(275.0))
    .height(Length::Fill)
    .padding(Padding::from([9, 10]))
    .style(move |_| flat_surface(p.bg_paper, 12.0.into()));

    column![
        path_bar,
        row![left_col, center_col, right_col]
            .spacing(10)
            .width(Length::Fill)
            .height(Length::Fill),
    ]
    .spacing(8)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}
