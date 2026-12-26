//! Tab 2: Smithbox-grade 3-Column `regulation.bin` Param Editor.
//! - Left   (Tables):  194 PARAM tables, search, diff-only toggle, conflict/add badges, source switcher
//! - Middle (Rows):    Row ID & Name list, search, all/diff/conflict filter, pagination, Clone/New/Delete, CSV I/O
//! - Right  (Fields):  Structured Field Inspector Form — every Paramdex field editable inline with type badge,
//!                     3-way Mod A / Mod B diff pill, one-click Adopt A / Adopt B, Apply & Save to regulation.bin!

use std::collections::BTreeMap;

use super::pill_btn;
use crate::state::{Message, SoulsModField, SoulsModMessage, SoulsModStudioState};
use crate::theme::{Palette, borderless_input, flat_button, flat_surface, paper_scroll, rgba};
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, row, space, text, text_input};
use iced::{Alignment, Color, Element, Length, Padding};
use serde_json::Value;

pub(super) fn view_params_tab<'a>(
    st: &'a SoulsModStudioState,
    scan: Option<&'a Value>,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    // Build diff badge map per table from scan.param_merge_preview
    let mut table_badges: BTreeMap<&str, (u64, u64)> = BTreeMap::new(); // (auto_changes, conflicts)
    if let Some(arr) = scan
        .and_then(|s| s.get("param_merge_preview"))
        .and_then(|pm| pm["tables"].as_array())
    {
        for t in arr {
            if let Some(nm) = t["param_name"].as_str() {
                let b_add = t["added_in_b"].as_u64().unwrap_or(0)
                    + t["modified_in_b_only"].as_u64().unwrap_or(0);
                let conf = t["conflicting_row_ids"]
                    .as_array()
                    .map(|a| a.len() as u64)
                    .unwrap_or(0);
                table_badges.insert(nm, (b_add, conf));
            }
        }
    }

    // ==================== COL 1: PARAM TABLES ====================
    let src_bar = row![
        pill_btn("工作区", st.param_source == "active", Message::SoulsMod(SoulsModMessage::SetParamSource("active".into())), p),
        pill_btn("Mod A", st.param_source == "a", Message::SoulsMod(SoulsModMessage::SetParamSource("a".into())), p),
        pill_btn("Mod B", st.param_source == "b", Message::SoulsMod(SoulsModMessage::SetParamSource("b".into())), p),
        pill_btn("原版", st.param_source == "vanilla", Message::SoulsMod(SoulsModMessage::SetParamSource("vanilla".into())), p),
    ]
    .spacing(4);

    let table_search = row![
        container(
            text_input("筛选表名 (SpEffect/Weapon)…", &st.param_query)
                .on_input(|v| Message::SoulsMod(SoulsModMessage::FieldChanged(SoulsModField::ParamQuery, v)))
                .size(11.3)
                .padding([5, 8])
                .style(borderless_input(p)),
        )
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_solid, 7.0.into())),
        pill_btn(
            "仅差异表",
            st.param_only_diff_tables,
            Message::SoulsMod(SoulsModMessage::ToggleOnlyDiffTables),
            p,
        ),
    ]
    .spacing(5)
    .align_y(Alignment::Center);

    let q_tbl = st.param_query.trim().to_ascii_lowercase();
    let tables = scan
        .and_then(|s| s["regulation_a_tables"].as_array())
        .filter(|a| !a.is_empty())
        .or_else(|| scan.and_then(|s| s["regulation_b_tables"].as_array()));

    let mut tbl_list = column![].spacing(3).width(Length::Fill);
    if let Some(arr) = tables {
        for t in arr {
            let name = t["param_name"].as_str().unwrap_or("");
            if !q_tbl.is_empty() && !name.to_ascii_lowercase().contains(&q_tbl) {
                continue;
            }
            let badge = table_badges.get(name).copied();
            if st.param_only_diff_tables && badge.is_none() {
                continue;
            }
            let rows_n = t["row_count"].as_u64().unwrap_or(0);
            let active = st.selected_table.as_deref() == Some(name);
            let is_dirty = st.dirty_tables.iter().any(|d| d == name);
            let disp_tbl = if name.len() > 24 {
                format!("{}…", &name[..23])
            } else {
                name.to_owned()
            };
            let mut r = row![
                text(if is_dirty { format!("● {disp_tbl}") } else { disp_tbl })
                    .size(11.1)
                    .font(if active { bold_font() } else { mono_font() })
                    .color(if is_dirty {
                        Color::from_rgb(0.85, 0.42, 0.12)
                    } else if active {
                        brand_deep
                    } else {
                        ink1
                    })
                    .width(Length::Fill),
            ]
            .spacing(6)
            .align_y(Alignment::Center);

            if let Some((b_add, conf)) = badge {
                if conf > 0 {
                    r = r.push(
                        text(format!("{conf}冲"))
                            .size(9.8)
                            .font(bold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(Color::from_rgb(0.84, 0.24, 0.24)),
                    );
                } else if b_add > 0 {
                    r = r.push(
                        text(format!("+{b_add}"))
                            .size(9.8)
                            .font(mono_font())
                            .color(brand_deep),
                    );
                }
            }
            r = r.push(
                text(format!("{rows_n}"))
                    .size(9.8)
                    .font(mono_font())
                    .color(ink3),
            );

            tbl_list = tbl_list.push(
                button(r)
                    .width(Length::Fill)
                    .padding(Padding::from([5, 8]))
                    .style(flat_button(
                        if active { p.brand_soft } else { Color::TRANSPARENT },
                        p.bg_tint_hover,
                        ink1,
                        6.0.into(),
                    ))
                    .on_press(Message::SoulsMod(SoulsModMessage::InspectTable(name.to_owned()))),
            );
        }
    } else {
        tbl_list = tbl_list.push(
            text("尚未载入 regulation.bin，请点击顶部「扫描资产与信号」。")
                .size(11.5)
                .font(ui_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        );
    }

    let col_tables = container(
        column![
            text("1. 参数表 (PARAM)")
                .size(11.5)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            src_bar,
            table_search,
            paper_scroll(tbl_list, p)
                .width(Length::Fill)
                .height(Length::Fill),
        ]
        .spacing(6)
        .height(Length::Fill),
    )
    .width(Length::Fixed(272.0))
    .height(Length::Fill)
    .padding(Padding::from([9, 10]))
    .style(move |_| flat_surface(p.bg_paper, 12.0.into()));

    // ==================== COL 2: ROWS + CRUD + CSV ====================
    let row_search = container(
        text_input("按行 ID 或名称搜索…", &st.row_query)
            .on_input(|v| Message::SoulsMod(SoulsModMessage::FieldChanged(SoulsModField::RowQuery, v)))
            .size(11.3)
            .padding([5, 8])
            .style(borderless_input(p)),
    )
    .width(Length::Fill)
    .style(move |_| flat_surface(p.bg_tint_solid, 7.0.into()));

    let row_filter_bar = row![
        pill_btn("全部", st.row_filter == "all", Message::SoulsMod(SoulsModMessage::SetRowFilter("all".into())), p),
        pill_btn("仅差异", st.row_filter == "diff", Message::SoulsMod(SoulsModMessage::SetRowFilter("diff".into())), p),
        pill_btn("仅冲突", st.row_filter == "conflict", Message::SoulsMod(SoulsModMessage::SetRowFilter("conflict".into())), p),
        space::horizontal(),
        text(format!("{} 行", st.row_list_total))
            .size(10.2)
            .font(mono_font())
            .color(ink3),
    ]
    .spacing(4)
    .align_y(Alignment::Center);

    let mut row_items = column![].spacing(2).width(Length::Fill);
    if st.selected_table.is_none() {
        row_items = row_items.push(
            text("← 请先在左栏选择一张参数表")
                .size(11.5)
                .font(ui_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        );
    } else if st.row_list.is_empty() {
        row_items = row_items.push(
            text("当前筛选条件下无匹配行")
                .size(11.5)
                .font(ui_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        );
    } else {
        for r in &st.row_list {
            let rid = r["id"].as_i64().unwrap_or(0);
            let rname = r["name"].as_str().unwrap_or("");
            let rstatus = r["status"].as_str().unwrap_or("same");
            let active = st.selected_row_id == Some(rid);
            let (tag, tag_col) = match rstatus {
                "conflict" => ("冲", Color::from_rgb(0.84, 0.24, 0.24)),
                "only_b" | "mod_b" => ("B", Color::from_rgb(0.14, 0.50, 0.85)),
                "only_a" | "mod_a" => ("A", brand_deep),
                _ => ("", ink3),
            };
            let display_name = if rname.is_empty() { "(无名)" } else { rname };
            row_items = row_items.push(
                button(
                    row![
                        text(format!("{rid}"))
                            .size(11.0)
                            .font(if active { bold_font() } else { mono_font() })
                            .color(if active { brand_deep } else { ink1 })
                            .width(Length::Fixed(76.0)),
                        text(display_name)
                            .size(10.8)
                            .font(ui_font())
                            .shaping(text::Shaping::Advanced)
                            .color(if rname.is_empty() { ink3 } else { ink2 })
                            .width(Length::Fill),
                        text(tag)
                            .size(9.8)
                            .font(bold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(tag_col),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding(Padding::from([5, 7]))
                .style(flat_button(
                    if active { p.brand_soft } else { Color::TRANSPARENT },
                    p.bg_tint_hover,
                    ink1,
                    6.0.into(),
                ))
                .on_press(Message::SoulsMod(SoulsModMessage::SelectRow(rid))),
            );
        }
    }

    let page_bar = row![
        button(text("‹ 上页").size(10.5).font(semibold_font()).shaping(text::Shaping::Advanced).color(ink2))
            .padding([3, 8])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 6.0.into()))
            .on_press(Message::SoulsMod(SoulsModMessage::RowPageDelta(-1))),
        space::horizontal(),
        text(format!(
            "{}–{} / {}",
            if st.row_list_total == 0 { 0 } else { st.row_offset + 1 },
            (st.row_offset + st.row_list.len()).min(st.row_list_total),
            st.row_list_total
        ))
        .size(10.2)
        .font(mono_font())
        .color(ink3),
        space::horizontal(),
        button(text("下页 ›").size(10.5).font(semibold_font()).shaping(text::Shaping::Advanced).color(ink2))
            .padding([3, 8])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 6.0.into()))
            .on_press(Message::SoulsMod(SoulsModMessage::RowPageDelta(1))),
    ]
    .align_y(Alignment::Center);

    // Row CRUD + CSV strip at bottom of Col 2
    let crud_bar = column![
        row![
            container(
                text_input("新行 ID…", &st.clone_new_id)
                    .on_input(|v| Message::SoulsMod(SoulsModMessage::FieldChanged(SoulsModField::CloneNewId, v)))
                    .size(10.8)
                    .padding([4, 7])
                    .style(borderless_input(p)),
            )
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 6.0.into())),
            button(
                text(if st.selected_row_id.is_some() { "复制行" } else { "+新建" })
                    .size(10.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([4, 8])
            .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 6.0.into()))
            .on_press(Message::SoulsMod(SoulsModMessage::CloneRow)),
            button(
                text("删行")
                    .size(10.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(Color::from_rgb(0.84, 0.24, 0.24)),
            )
            .padding([4, 7])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, Color::from_rgb(0.84, 0.24, 0.24), 6.0.into()))
            .on_press(Message::SoulsMod(SoulsModMessage::DeleteRow)),
        ]
        .spacing(4)
        .align_y(Alignment::Center),
        row![
            container(
                text_input("CSV 路径（留空用默认目录）", &st.csv_path)
                    .on_input(|v| Message::SoulsMod(SoulsModMessage::FieldChanged(SoulsModField::CsvPath, v)))
                    .size(10.4)
                    .padding([4, 6])
                    .style(borderless_input(p)),
            )
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 6.0.into())),
            button(text("导出CSV").size(10.2).font(semibold_font()).shaping(text::Shaping::Advanced).color(ink1))
                .padding([4, 7])
                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 6.0.into()))
                .on_press(Message::SoulsMod(SoulsModMessage::ExportTableCsv)),
            button(text("导入CSV").size(10.2).font(semibold_font()).shaping(text::Shaping::Advanced).color(brand_deep))
                .padding([4, 7])
                .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 6.0.into()))
                .on_press(Message::SoulsMod(SoulsModMessage::ImportTableCsv)),
        ]
        .spacing(4)
        .align_y(Alignment::Center),
    ]
    .spacing(5);

    let col_rows = container(
        column![
            text(match &st.selected_table {
                Some(t) => format!("2. 行列表 · {t}"),
                None => "2. 行列表 (Rows)".into(),
            })
            .size(11.5)
            .font(bold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink1),
            row_search,
            row_filter_bar,
            paper_scroll(row_items, p)
                .width(Length::Fill)
                .height(Length::Fill),
            page_bar,
            crud_bar,
        ]
        .spacing(6)
        .height(Length::Fill),
    )
    .width(Length::Fixed(275.0))
    .height(Length::Fill)
    .padding(Padding::from([9, 10]))
    .style(move |_| flat_surface(p.bg_paper, 12.0.into()));

    // ==================== COL 3: SMITHBOX FIELD INSPECTOR FORM ====================
    let col_fields = if let Some(ref rd) = st.row_detail {
        let tname = rd["table"].as_str().unwrap_or("");
        let rid = rd["row_id"].as_i64().unwrap_or(0);
        let ptype = rd["param_type"].as_str().unwrap_or("");
        let has_a = rd["has_a"].as_bool().unwrap_or(false);
        let has_b = rd["has_b"].as_bool().unwrap_or(false);
        let pending = st.has_pending_row_edits();

        let mut hdr_actions = row![
            text(format!("ID {rid}"))
                .size(13.0)
                .font(bold_font())
                .color(brand_deep),
            container(
                text_input("行名称 (Row Name)", &st.edit_row_name)
                    .on_input(|v| Message::SoulsMod(SoulsModMessage::FieldChanged(SoulsModField::EditRowName, v)))
                    .size(11.5)
                    .padding([4, 8])
                    .style(borderless_input(p)),
            )
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 7.0.into())),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        if has_a {
            hdr_actions = hdr_actions.push(
                button(text("整行用 A").size(10.5).font(semibold_font()).shaping(text::Shaping::Advanced).color(brand_deep))
                    .padding([4, 8])
                    .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 6.0.into()))
                    .on_press(Message::SoulsMod(SoulsModMessage::ApplySideRow("a".into()))),
            );
        }
        if has_b {
            hdr_actions = hdr_actions.push(
                button(text("整行用 B").size(10.5).font(semibold_font()).shaping(text::Shaping::Advanced).color(Color::from_rgb(0.14, 0.50, 0.85)))
                    .padding([4, 8])
                    .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, Color::from_rgb(0.14, 0.50, 0.85), 6.0.into()))
                    .on_press(Message::SoulsMod(SoulsModMessage::ApplySideRow("b".into()))),
            );
        }
        hdr_actions = hdr_actions.push(
            button(
                text(if pending { "应用修改 ●" } else { "应用修改" })
                    .size(11.0)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(p.brand_ink),
            )
            .padding([5, 11])
            .style(flat_button(brand, brand_deep, p.brand_ink, 7.0.into()))
            .on_press(Message::SoulsMod(SoulsModMessage::ApplyRowEdits)),
        );

        let field_filter_bar = row![
            container(
                text_input("按字段名搜索（如 physGuardCutRate / atk / spEffectId）…", &st.field_query)
                    .on_input(|v| Message::SoulsMod(SoulsModMessage::FieldChanged(SoulsModField::FieldQuery, v)))
                    .size(11.2)
                    .padding([4, 8])
                    .style(borderless_input(p)),
            )
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 7.0.into())),
            pill_btn("仅非零", st.field_only_nonzero, Message::SoulsMod(SoulsModMessage::ToggleFieldNonZero), p),
            pill_btn("仅 A/B 差异", st.field_only_diff, Message::SoulsMod(SoulsModMessage::ToggleFieldOnlyDiff), p),
            text(format!("{tname} ({ptype})"))
                .size(10.0)
                .font(mono_font())
                .color(ink3),
        ]
        .spacing(6)
        .align_y(Alignment::Center);

        let fq = st.field_query.trim().to_ascii_lowercase();
        let mut field_rows = column![].spacing(4).width(Length::Fill);
        let mut total_fields = 0usize;
        let mut visible_fields = 0usize;

        if let Some(fields) = rd["fields"].as_array() {
            total_fields = fields.len();
            for f in fields {
                let fname = f["name"].as_str().unwrap_or("");
                let ftype = f["field_type"].as_str().unwrap_or("");
                let is_zero = f["is_zero"].as_bool().unwrap_or(false);
                let differs_ab = f["differs_ab"].as_bool().unwrap_or(false);
                let val_a = f["val_a"].as_str();
                let val_b = f["val_b"].as_str();

                if !fq.is_empty() && !fname.to_ascii_lowercase().contains(&fq) {
                    continue;
                }
                if st.field_only_nonzero && is_zero && !differs_ab {
                    continue;
                }
                if st.field_only_diff && !differs_ab {
                    continue;
                }
                visible_fields += 1;

                let cur_val = st
                    .field_edits
                    .get(fname)
                    .map(|s| s.as_str())
                    .unwrap_or_else(|| f["value_str"].as_str().unwrap_or(""));
                let is_modified = st
                    .field_originals
                    .get(fname)
                    .map(|o| o.as_str() != cur_val)
                    .unwrap_or(false);
                let fname_owned = fname.to_owned();

                let mut frow = row![
                    text(fname)
                        .size(11.3)
                        .font(if is_modified || differs_ab { bold_font() } else { mono_font() })
                        .color(if is_modified {
                            Color::from_rgb(0.85, 0.42, 0.12)
                        } else if differs_ab {
                            Color::from_rgb(0.84, 0.24, 0.24)
                        } else {
                            ink1
                        })
                        .width(Length::Fixed(215.0)),
                    container(
                        text(ftype).size(9.8).font(mono_font()).color(ink3),
                    )
                    .padding([2, 6])
                    .width(Length::Fixed(52.0))
                    .style(move |_| flat_surface(p.bg_tint_solid, 4.0.into())),
                    container(
                        text_input("", cur_val)
                            .on_input(move |v| {
                                Message::SoulsMod(SoulsModMessage::FieldEditChanged(
                                    fname_owned.clone(),
                                    v,
                                ))
                            })
                            .size(11.3)
                            .padding([4, 8])
                            .style(borderless_input(p)),
                    )
                    .width(Length::Fixed(130.0))
                    .style(move |_| {
                        flat_surface(
                            if is_modified { p.brand_soft } else { p.bg_tint_solid },
                            6.0.into(),
                        )
                    }),
                ]
                .spacing(6)
                .align_y(Alignment::Center);

                if differs_ab {
                    let fn_a = fname.to_owned();
                    let fn_b = fname.to_owned();
                    frow = frow
                        .push(
                            text(format!("A:{} | B:{}", val_a.unwrap_or("—"), val_b.unwrap_or("—")))
                                .size(10.3)
                                .font(mono_font())
                                .color(Color::from_rgb(0.84, 0.24, 0.24))
                                .width(Length::Fill),
                        )
                        .push(
                            button(text("用A").size(9.8).font(bold_font()).shaping(text::Shaping::Advanced).color(brand_deep))
                                .padding([2, 6])
                                .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 5.0.into()))
                                .on_press(Message::SoulsMod(SoulsModMessage::ApplySideField("a".into(), fn_a))),
                        )
                        .push(
                            button(text("用B").size(9.8).font(bold_font()).shaping(text::Shaping::Advanced).color(Color::from_rgb(0.14, 0.50, 0.85)))
                                .padding([2, 6])
                                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, Color::from_rgb(0.14, 0.50, 0.85), 5.0.into()))
                                .on_press(Message::SoulsMod(SoulsModMessage::ApplySideField("b".into(), fn_b))),
                        );
                } else {
                    frow = frow.push(space::horizontal());
                }

                field_rows = field_rows.push(
                    container(frow)
                        .padding(Padding::from([4, 8]))
                        .style(move |_| {
                            flat_surface(
                                if differs_ab { p.bg_tint_solid } else { Color::TRANSPARENT },
                                6.0.into(),
                            )
                        }),
                );
            }
        }

        container(
            column![
                row![
                    text(format!("3. 字段属性编辑器 · 显示 {visible_fields} / {total_fields} 字段"))
                        .size(11.5)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    space::horizontal(),
                    text(
                        st.active_regulation_path
                            .as_deref()
                            .unwrap_or("内存工作区")
                    )
                    .size(10.0)
                    .font(mono_font())
                    .color(ink3),
                ]
                .align_y(Alignment::Center),
                hdr_actions,
                field_filter_bar,
                paper_scroll(field_rows, p)
                    .width(Length::Fill)
                    .height(Length::Fill),
            ]
            .spacing(7)
            .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding::from([10, 12]))
        .style(move |_| flat_surface(p.bg_paper, 12.0.into()))
    } else {
        let preview_text = if let Some(pm) = scan.and_then(|s| s.get("param_merge_preview")).filter(|v| !v.is_null()) {
            format!(
                "三路对比就绪：{} 张差异表 · 自动合并 {} 行 · {} 行冲突。\n\n在最左栏点选任意参数表（例如 SpEffectParam、EquipParamWeapon、Bullet），中栏点选任意行，即可在此处展开 Smithbox 风格全字段表单进行逐项查看、修改、三路对比、CSV 导入导出与加密写回 regulation.bin。",
                pm["touched_tables"].as_u64().unwrap_or(0),
                pm["auto_merged_rows"].as_u64().unwrap_or(0),
                pm["conflict_rows"].as_u64().unwrap_or(0),
            )
        } else {
            "在左栏选择参数表、中栏选择行，即可逐字段查看与编辑全部 Paramdex 字段，并一键写回加密的 regulation.bin。".into()
        };
        container(
            column![
                text("3. 字段属性编辑器 (Field Inspector)")
                    .size(13.0)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                text(preview_text)
                    .size(12.0)
                    .font(ui_font())
                    .line_height(1.55)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            ]
            .spacing(10),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(20)
        .style(move |_| flat_surface(p.bg_paper, 12.0.into()))
    };

    row![col_tables, col_rows, col_fields]
        .spacing(10)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}
