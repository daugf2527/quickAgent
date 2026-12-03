use super::*;
use crate::icons::{chevron_icon, tool_icon_badge};
use crate::state::{CompactText, Message};
use crate::theme::{
    Palette, capsule_cut_radius, flat_surface, ghost_button, paper_scroll, rgba,
};
use crate::views::{bold_font, mono_font, semibold_font};
use crate::widgets::leaf_dot;
use iced::widget::{button, column, container, row, space, text};
use iced::{Alignment, Color, Element, Length, Padding};
use std::collections::HashSet;

// =========================================================================
// 3. PURE-PAPER FLAT TOOL ROW & EXPANDED RESULT RENDERER
// =========================================================================

#[allow(clippy::too_many_arguments)]
pub fn view_tool_block<'a>(
    seq: i64,
    name: &'a str,
    meta: &'a ToolDisplayMeta,
    status: &'a str,
    full_args: &CompactText,
    full_result: &CompactText,
    preview_only: bool,
    loading: bool,
    expanded: bool,
    visual_evidence: Option<Element<'a, Message>>,
    toggled_json_paths: &'a HashSet<String>,
    content_w: f32,
    p: Palette,
    is_dark: bool,
    has_visual_evidence: bool,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let ink4 = rgba(p.ink_4);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let ochre = rgba(p.ochre);
    let is_error = status == "error";
    let is_running = status == "running";

    let can_expand = has_visual_evidence || preview_only || !full_result.is_empty() || !full_args.is_empty();

    // Collapsed disclosure header: [Leaf-Stamp Icon] [Title] · [Smart Summary] [Badges] [Chevron]
    let mut header_row = row![
        tool_icon_badge(meta.icon, is_dark, is_error),
        text(meta.title.clone())
            .size(13.0)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(if is_error { coral } else { ink1 }),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if !meta.summary.is_empty() {
        let title_units: usize = meta
            .title
            .chars()
            .map(|c| if c.is_ascii() { 1 } else { 2 })
            .sum();
        let reserved = 170.0
            + title_units as f32 * 6.8
            + if is_running || meta.shell_badge.is_some() { 74.0 } else { 0.0 }
            + if meta.duration_label.is_some() { 48.0 } else { 0.0 };
        let max_summary_units = ((content_w - reserved) / 6.8).clamp(14.0, 72.0) as usize;
        let summary_clean: String = {
            let single = meta.summary.split_whitespace().collect::<Vec<_>>().join(" ");
            let mut used = 0usize;
            let mut out = String::new();
            for ch in single.chars() {
                let w = if ch.is_ascii() { 1 } else { 2 };
                if used + w > max_summary_units {
                    out.push('…');
                    break;
                }
                used += w;
                out.push(ch);
            }
            out
        };
        header_row = header_row.push(text("·").size(12.0).color(ink4));
        header_row = header_row.push(
            text(summary_clean)
                .size(12.0)
                .font(mono_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if is_error { coral } else { ink3 }),
        );
    }

    if is_running {
        header_row = header_row.push(
            container(
                row![
                    leaf_dot(5.5, ochre),
                    text("执行中")
                        .size(10.5)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            )
            .padding([2, 8])
            .style(move |_| flat_surface(p.ochre_soft, capsule_cut_radius())),
        );
    } else if let Some((badge_text, bad)) = &meta.shell_badge {
        let bg = if *bad { p.coral_soft } else { p.brand_soft };
        let fg = if *bad { coral } else { brand_deep };
        header_row = header_row.push(
            container(
                text(badge_text.clone())
                    .size(10.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(fg),
            )
            .padding([2, 8])
            .style(move |_| flat_surface(bg, capsule_cut_radius())),
        );
    }

    if let Some((add, del)) = meta.diff_stats {
        if add > 0 || del > 0 {
            let mut srow = row![].spacing(4);
            if add > 0 {
                srow = srow.push(
                    text(format!("+{add}"))
                        .size(11.0)
                        .font(mono_font())
                        .wrapping(text::Wrapping::None)
                        .color(brand),
                );
            }
            if del > 0 {
                srow = srow.push(
                    text(format!("-{del}"))
                        .size(11.0)
                        .font(mono_font())
                        .wrapping(text::Wrapping::None)
                        .color(coral),
                );
            }
            header_row = header_row.push(srow);
        }
    }

    if let Some(dur) = &meta.duration_label {
        header_row = header_row.push(
            text(dur.clone())
                .size(10.5)
                .font(mono_font())
                .wrapping(text::Wrapping::None)
                .color(ink4),
        );
    }

    header_row = header_row.push(space::horizontal());
    if can_expand {
        header_row = header_row.push(chevron_icon(expanded, is_dark));
    }

    let header_el: Element<'a, Message> = if can_expand {
        button(header_row)
            .width(Length::Fill)
            .padding([4, 2])
            .style(ghost_button(ink2, ink1))
            .on_press(Message::ToggleToolExpand(seq))
            .into()
    } else {
        container(header_row)
            .width(Length::Fill)
            .padding([4, 2])
            .into()
    };

    let mut root = column![header_el].spacing(8).width(Length::Fixed(content_w));

    if !can_expand || !expanded {
        return root.into();
    }

    let args_val = CompactText::parse(&full_args.to_string_lossy());
    let raw_result = full_result.to_string_lossy();
    let result_val = CompactText::parse(&raw_result);
    let formatted = format_tool_result(name, &args_val, &result_val, &raw_result);

    // Expanded formatted Pure-Paper card
    let mut detail = column![].spacing(10).width(Length::Fill);
    if let Some(evidence) = visual_evidence {
        detail = detail.push(evidence);
    }

    if preview_only {
        detail = detail.push(text(if loading { "正在加载完整输出…" } else { "仅预览" })
            .size(11.0).color(ink3));
    }

    // Parameter badges bar (zero raw JSON clutter)
    let badges = extract_param_badges(&args_val);
    if !badges.is_empty() {
        let mut brow = row![].spacing(6).align_y(Alignment::Center);
        for b in badges.into_iter().take(4) {
            brow = brow.push(
                container(
                    row![
                        text(b.label)
                            .size(10.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                        text(b.value)
                            .size(11.0)
                            .font(mono_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .padding([3, 9])
                .style(move |_| flat_surface(p.bg_paper, capsule_cut_radius())),
            );
        }
        detail = detail.push(brow);
    }

    // Structured formatted output body
    match formatted {
        FormattedResult::Terminal {
            command,
            workdir,
            exit_code,
            stdout,
            stderr,
        } => {
            if !command.is_empty() {
                let mut cmd_bar = row![
                    text("$").size(12.0).font(bold_font()).color(brand),
                    text(truncate_str(&command, 160))
                        .size(12.0)
                        .font(mono_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                ]
                .spacing(6)
                .align_y(Alignment::Center);
                if let Some(code) = exit_code {
                    let ok = code == 0;
                    let bg = if ok { p.brand_soft } else { p.coral_soft };
                    let fg = if ok { brand_deep } else { coral };
                    cmd_bar = cmd_bar.push(space::horizontal()).push(
                        container(
                            text(format!("exit {code}"))
                                .size(10.5)
                                .font(mono_font())
                                .color(fg),
                        )
                        .padding([2, 7])
                        .style(move |_| flat_surface(bg, capsule_cut_radius())),
                    );
                }
                detail = detail.push(cmd_bar);
            }
            if let Some(wd) = workdir {
                detail = detail.push(
                    text(format!("工作目录 · {wd}"))
                        .size(10.5)
                        .font(mono_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                );
            }
            if !stdout.trim().is_empty() {
                let shown: String = stdout.lines().take(60).collect::<Vec<_>>().join("\n");
                let total_lines = stdout.lines().count();
                let mut out_col = column![
                    text(truncate_str(&shown, 4200))
                        .size(11.5)
                        .font(mono_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                ]
                .spacing(4);
                if total_lines > 60 {
                    out_col = out_col.push(
                        text(format!("… 已预览前 60 / 共 {total_lines} 行（点击下方复制完整输出）"))
                            .size(10.5)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    );
                }
                detail = detail.push(
                    container(paper_scroll(out_col, p).height(Length::Shrink))
                        .max_height(280.0)
                        .padding(Padding::from([10, 12]))
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
                );
            }
            if !stderr.trim().is_empty() {
                detail = detail.push(
                    container(
                        column![
                            text("标准错误 / 诊断")
                                .size(10.5)
                                .font(bold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(coral),
                            text(truncate_str(&stderr, 2200))
                                .size(11.5)
                                .font(mono_font())
                                .shaping(text::Shaping::Advanced)
                                .color(coral),
                        ]
                        .spacing(4),
                    )
                    .padding(Padding::from([9, 12]))
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.coral_soft, 12.0.into())),
                );
            }
            if stdout.trim().is_empty() && stderr.trim().is_empty() {
                detail = detail.push(
                    text("（无终端输出）")
                        .size(11.5)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                );
            }
        }

        FormattedResult::Diff {
            path,
            old_text,
            new_text,
        } => {
            let lines = compute_diff_render_lines(&old_text, &new_text);
            detail = detail.push(
                text(path)
                    .size(11.5)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            );
            let mut dcol = column![].spacing(2);
            for line in lines.iter().take(65) {
                let (prefix, fg, bg) = match line.kind {
                    crate::kernel::DiffLineKind::Added => ("+", brand_deep, Some(p.brand_mist)),
                    crate::kernel::DiffLineKind::Deleted => ("-", coral, Some(p.coral_soft)),
                    crate::kernel::DiffLineKind::HunkHeader => ("@@", brand, Some(p.bg_tint_hover)),
                    crate::kernel::DiffLineKind::Context => (" ", ink2, None),
                };
                let lrow = row![
                    text(prefix).size(11.0).font(mono_font()).color(fg),
                    text(line.text.clone())
                        .size(11.0)
                        .font(mono_font())
                        .shaping(text::Shaping::Advanced)
                        .color(fg),
                ]
                .spacing(6);
                if let Some(bg_c) = bg {
                    dcol = dcol.push(
                        container(lrow)
                            .width(Length::Fill)
                            .padding([1, 6])
                            .style(move |_| flat_surface(bg_c, 4.0.into())),
                    );
                } else {
                    dcol = dcol.push(container(lrow).padding([1, 6]));
                }
            }
            detail = detail.push(
                container(paper_scroll(dcol, p))
                    .max_height(280.0)
                    .padding(Padding::from([8, 8]))
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
            );
        }

        FormattedResult::CodeRead {
            path,
            start_line,
            lines,
        } => {
            let end_line = start_line + lines.len().saturating_sub(1);
            detail = detail.push(
                row![
                    text(path)
                        .size(11.5)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    space::horizontal(),
                    text(format!("L{start_line}–L{end_line} · {} 行", lines.len()))
                        .size(10.5)
                        .font(mono_font())
                        .color(ink3),
                ]
                .align_y(Alignment::Center),
            );
            let mut ccol = column![].spacing(1);
            for (ln, content) in lines.iter().take(60) {
                ccol = ccol.push(
                    row![
                        text(format!("{ln:>4}"))
                            .size(10.5)
                            .font(mono_font())
                            .color(ink4),
                        text(content.clone())
                            .size(11.0)
                            .font(mono_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                    ]
                    .spacing(10),
                );
            }
            detail = detail.push(
                container(paper_scroll(ccol, p))
                    .max_height(280.0)
                    .padding(Padding::from([9, 12]))
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
            );
        }

        FormattedResult::SearchGroups { total, groups } => {
            detail = detail.push(
                text(format!("找到 {total} 处匹配 · {} 个文件", groups.len()))
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            );
            let mut scol = column![].spacing(8);
            for (file_path, hits) in groups.into_iter().take(18) {
                let mut fcol = column![
                    row![
                        text(file_path)
                            .size(11.5)
                            .font(bold_font())
                            .color(ink1),
                        space::horizontal(),
                        text(format!("{} 处", hits.len()))
                            .size(10.5)
                            .color(ink3),
                    ]
                    .align_y(Alignment::Center),
                ]
                .spacing(3);
                for h in hits.into_iter().take(8) {
                    fcol = fcol.push(
                        row![
                            container(
                                text(format!("L{}", h.line))
                                    .size(10.0)
                                    .font(mono_font())
                                    .color(brand_deep),
                            )
                            .padding([1, 6])
                            .style(move |_| flat_surface(p.brand_soft, 6.0.into())),
                            text(truncate_str(&h.preview, 110))
                                .size(11.0)
                                .font(mono_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink2),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                    );
                }
                scol = scol.push(
                    container(fcol)
                        .padding(Padding::from([8, 11]))
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_paper, 11.0.into())),
                );
            }
            detail = detail.push(
                container(paper_scroll(scol, p))
                    .max_height(280.0)
                    .width(Length::Fill),
            );
        }

        FormattedResult::FolderEntries { entries } => {
            let dirs = entries.iter().filter(|e| e.is_dir).count();
            let files = entries.len().saturating_sub(dirs);
            detail = detail.push(
                text(format!("{dirs} 个目录 · {files} 个文件"))
                    .size(11.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            );
            let mut ecol = column![].spacing(3);
            for e in entries.iter().take(50) {
                let norm = e.path.replace('\\', "/");
                let (prefix, fname) = match norm.trim_end_matches('/').rfind('/') {
                    Some(idx) => (&norm[..=idx], &norm[idx + 1..]),
                    None => ("", norm.as_str()),
                };
                let mut erow = row![
                    leaf_dot(5.5, if e.is_dir { brand } else { ink4 }),
                ]
                .spacing(7)
                .align_y(Alignment::Center);
                if !prefix.is_empty() {
                    erow = erow.push(text(prefix.to_string()).size(11.0).font(mono_font()).color(ink3));
                }
                erow = erow.push(
                    text(fname.to_string())
                        .size(11.5)
                        .font(if e.is_dir { bold_font() } else { mono_font() })
                        .shaping(text::Shaping::Advanced)
                        .color(if e.is_dir { brand_deep } else { ink1 }),
                );
                if let Some(sz) = e.size_bytes {
                    erow = erow.push(space::horizontal()).push(
                        text(format_bytes(sz))
                            .size(10.5)
                            .font(mono_font())
                            .color(ink4),
                    );
                }
                ecol = ecol.push(erow);
            }
            detail = detail.push(
                container(paper_scroll(ecol, p))
                    .max_height(260.0)
                    .padding(Padding::from([9, 12]))
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
            );
        }

        FormattedResult::PlanSteps { steps } => {
            let mut pcol = column![].spacing(5);
            for (id, st, title) in steps {
                let (glyph, col_c) = match st.as_str() {
                    "done" | "completed" => ("✓", brand),
                    "in_progress" | "running" => ("●", ochre),
                    "blocked" | "failed" => ("!", coral),
                    _ => ("○", ink3),
                };
                pcol = pcol.push(
                    row![
                        text(glyph).size(12.0).font(bold_font()).color(col_c),
                        text(id).size(10.5).font(mono_font()).color(ink4),
                        text(title)
                            .size(12.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                    ]
                    .spacing(7)
                    .align_y(Alignment::Center),
                );
            }
            detail = detail.push(
                container(pcol)
                    .padding(Padding::from([10, 13]))
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
            );
        }

        FormattedResult::KvAndJson {
            pairs,
            pretty_json,
            raw_value,
        } => {
            if let Some(val) = raw_value {
                let copy = (!preview_only).then(|| full_result.clone());
                detail = detail.push(render_json_tree_card(
                    seq,
                    &val,
                    copy,
                    toggled_json_paths,
                    p,
                    is_dark,
                ));
            } else if !pairs.is_empty() {
                let mut kvcol = column![].spacing(5);
                for (k, v, is_ok_bool) in pairs.into_iter().take(14) {
                    let val_color = if v == "true" && is_ok_bool {
                        brand_deep
                    } else if v == "false" {
                        coral
                    } else if v == "null" {
                        ink4
                    } else if v.parse::<f64>().is_ok() {
                        if is_dark {
                            Color::from_rgb8(0xEB, 0xC6, 0x63)
                        } else {
                            Color::from_rgb8(0xA8, 0x6D, 0x10)
                        }
                    } else {
                        ink1
                    };
                    kvcol = kvcol.push(
                        row![
                            text(k)
                                .size(11.0)
                                .font(mono_font())
                                .color(brand_deep)
                                .width(Length::Fixed(130.0)),
                            text(v)
                                .size(11.5)
                                .font(mono_font())
                                .shaping(text::Shaping::Advanced)
                                .color(val_color),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Start),
                    );
                }
                detail = detail.push(
                    container(kvcol)
                        .padding(Padding::from([10, 12]))
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
                );
            } else if let Some(json_str) = pretty_json {
                detail = detail.push(
                    container(paper_scroll(
                        text(truncate_str(&json_str, 3600))
                            .size(11.0)
                            .font(mono_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink2),
                        p,
                    ))
                    .max_height(220.0)
                    .padding(Padding::from([9, 12]))
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
                );
            }
        }

        FormattedResult::PlainText(txt) => {
            let body = if txt.trim().is_empty() {
                if is_running {
                    "正在执行中，等待结果返回…"
                } else {
                    "（无返回输出）"
                }
                .to_string()
            } else {
                truncate_str(&txt, 3600)
            };
            detail = detail.push(
                container(paper_scroll(
                    text(body)
                        .size(11.5)
                        .font(mono_font())
                        .shaping(text::Shaping::Advanced)
                        .color(if is_error { coral } else { ink1 }),
                    p,
                ))
                .max_height(260.0)
                .padding(Padding::from([10, 12]))
                .width(Length::Fill)
                .style(move |_| {
                    flat_surface(if is_error { p.coral_soft } else { p.bg_paper }, 12.0.into())
                }),
            );
        }
    }

    // Quiet footer bar: raw tool identifier + copy actions
    let mut footer = row![
        text(name.to_string())
            .size(10.5)
            .font(mono_font())
            .color(ink4),
        space::horizontal(),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    if !full_args.is_empty() {
        footer = footer.push(
            button(
                text("复制参数")
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .padding([2, 4])
            .style(ghost_button(ink3, ink1))
            .on_press(Message::CopyCompactText(
                full_args.clone(),
                "已复制工具参数".into(),
            )),
        );
    }
    if !preview_only && !full_result.is_empty() {
        footer = footer.push(
            button(
                text("复制完整输出")
                    .size(11.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand),
            )
            .padding([2, 4])
            .style(ghost_button(brand, ink1))
            .on_press(Message::CopyCompactText(
                full_result.clone(),
                "已复制工具输出".into(),
            )),
        );
    }
    detail = detail.push(footer);

    root = root.push(
        container(detail)
            .padding(Padding::from([12, 14]))
            .width(Length::Fixed(content_w))
            .style(move |_| flat_surface(p.bg_code, 16.0.into())),
    );
    root.into()
}

/// G09 · Collapsible syntax-colored `JsonTree` renderer (key = ink_1, string = emerald,
/// number = amber/ochre, bool/null = muted gray, plus one-click copy full JSON).
fn render_json_tree_card<'a>(
    seq: i64,
    val: &Value,
    copy: Option<CompactText>,
    toggled: &HashSet<String>,
    p: Palette,
    is_dark: bool,
) -> Element<'a, Message> {
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);

    let root_summary = match val {
        Value::Object(m) => format!("JSON Object · {} 字段", m.len()),
        Value::Array(a) => format!("JSON Array · {} 项", a.len()),
        _ => "JSON".to_string(),
    };

    let header = row![
        container(
            text(root_summary)
                .size(10.5)
                .font(mono_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        )
        .padding([2, 7])
        .style(move |_| flat_surface(p.bg_tint_solid, 999.0.into())),
        space::horizontal(),
        button(
            text("复制 JSON")
                .size(11.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(brand_deep),
        )
        .padding([2, 8])
        .style(crate::theme::flat_button(
            p.brand_soft,
            p.bg_tint_hover,
            brand_deep,
            capsule_cut_radius(),
        ))
        .on_press_maybe(copy.map(|payload| Message::CopyCompactText(payload, "已复制完整 JSON".into()))),
    ]
    .align_y(Alignment::Center);

    let mut rows: Vec<Element<'a, Message>> = Vec::new();
    let mut budget = 64usize;
    match val {
        Value::Object(map) => {
            for (k, v) in map {
                if budget == 0 {
                    break;
                }
                push_json_node(
                    &mut rows,
                    &mut budget,
                    format!("{seq}.{k}"),
                    Some(k.clone()),
                    v,
                    0,
                    toggled,
                    p,
                    is_dark,
                );
            }
        }
        Value::Array(arr) => {
            for (idx, v) in arr.iter().enumerate() {
                if budget == 0 {
                    break;
                }
                push_json_node(
                    &mut rows,
                    &mut budget,
                    format!("{seq}[{idx}]"),
                    Some(format!("[{idx}]")),
                    v,
                    0,
                    toggled,
                    p,
                    is_dark,
                );
            }
        }
        other => {
            push_json_node(
                &mut rows,
                &mut budget,
                format!("{seq}.root"),
                None,
                other,
                0,
                toggled,
                p,
                is_dark,
            );
        }
    }

    if budget == 0 {
        rows.push(
            text("… 已省略更多节点（可点击右上角复制完整 JSON）")
                .size(10.5)
                .shaping(text::Shaping::Advanced)
                .color(ink3)
                .into(),
        );
    }

    let tree_col = column(rows).spacing(2);
    container(
        column![
            header,
            container(paper_scroll(tree_col, p))
                .max_height(210.0)
                .width(Length::Fill),
        ]
        .spacing(7),
    )
    .padding(Padding::from([10, 12]))
    .width(Length::Fill)
    .style(move |_| flat_surface(p.bg_paper, 12.0.into()))
    .into()
}

#[allow(clippy::too_many_arguments)]
fn push_json_node<'a>(
    out: &mut Vec<Element<'a, Message>>,
    budget: &mut usize,
    node_path: String,
    key_label: Option<String>,
    val: &Value,
    depth: usize,
    toggled: &HashSet<String>,
    p: Palette,
    is_dark: bool,
) {
    if *budget == 0 {
        return;
    }
    *budget -= 1;

    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);
    let num_color = if is_dark {
        Color::from_rgb8(0xEB, 0xC6, 0x63)
    } else {
        Color::from_rgb8(0xA8, 0x6D, 0x10)
    };
    let indent = (depth as f32) * 14.0;

    match val {
        Value::Object(map) => {
            let default_open = depth < 1;
            let is_open = default_open ^ toggled.contains(&node_path);
            let mut r = row![
                text(if is_open { "▾" } else { "▸" })
                    .size(11.0)
                    .font(mono_font())
                    .color(ink3),
            ]
            .spacing(5)
            .align_y(Alignment::Center);
            if let Some(k) = key_label {
                r = r.push(
                    text(format!("{k}:"))
                        .size(11.2)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                );
            }
            r = r.push(
                container(
                    text(if is_open {
                        format!("{{ {} }}", map.len())
                    } else {
                        format!("{{… {} keys}}", map.len())
                    })
                    .size(10.2)
                    .font(mono_font())
                    .color(ink3),
                )
                .padding([1, 6])
                .style(move |_| flat_surface(p.bg_tint_solid, 6.0.into())),
            );
            out.push(
                container(
                    button(r)
                        .padding([2, 4])
                        .style(ghost_button(ink1, brand_deep))
                        .on_press(Message::ToggleJsonNode(node_path.clone())),
                )
                .padding(Padding {
                    left: indent,
                    ..Padding::ZERO
                })
                .into(),
            );
            if is_open {
                for (ck, cv) in map {
                    if *budget == 0 {
                        break;
                    }
                    push_json_node(
                        out,
                        budget,
                        format!("{node_path}.{ck}"),
                        Some(ck.clone()),
                        cv,
                        depth + 1,
                        toggled,
                        p,
                        is_dark,
                    );
                }
            }
        }
        Value::Array(arr) => {
            let default_open = depth < 1;
            let is_open = default_open ^ toggled.contains(&node_path);
            let mut r = row![
                text(if is_open { "▾" } else { "▸" })
                    .size(11.0)
                    .font(mono_font())
                    .color(ink3),
            ]
            .spacing(5)
            .align_y(Alignment::Center);
            if let Some(k) = key_label {
                r = r.push(
                    text(format!("{k}:"))
                        .size(11.2)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                );
            }
            r = r.push(
                container(
                    text(if is_open {
                        format!("[ {} ]", arr.len())
                    } else {
                        format!("[… {} items]", arr.len())
                    })
                    .size(10.2)
                    .font(mono_font())
                    .color(ink3),
                )
                .padding([1, 6])
                .style(move |_| flat_surface(p.bg_tint_solid, 6.0.into())),
            );
            out.push(
                container(
                    button(r)
                        .padding([2, 4])
                        .style(ghost_button(ink1, brand_deep))
                        .on_press(Message::ToggleJsonNode(node_path.clone())),
                )
                .padding(Padding {
                    left: indent,
                    ..Padding::ZERO
                })
                .into(),
            );
            if is_open {
                for (ci, cv) in arr.iter().enumerate() {
                    if *budget == 0 {
                        break;
                    }
                    push_json_node(
                        out,
                        budget,
                        format!("{node_path}[{ci}]"),
                        Some(format!("[{ci}]")),
                        cv,
                        depth + 1,
                        toggled,
                        p,
                        is_dark,
                    );
                }
            }
        }
        leaf => {
            let (val_txt, val_color) = match leaf {
                Value::String(s) => (
                    format!("\"{}\"", truncate_str(&clean_inline(s), 120)),
                    brand_deep,
                ),
                Value::Number(n) => (n.to_string(), num_color),
                Value::Bool(b) => (if *b { "true" } else { "false" }.to_string(), ink3),
                Value::Null => ("null".to_string(), ink3),
                _ => (String::new(), ink3),
            };
            let mut r = row![].spacing(6).align_y(Alignment::Start);
            if let Some(k) = key_label {
                r = r.push(
                    text(format!("{k}:"))
                        .size(11.2)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                );
            }
            r = r.push(
                text(val_txt)
                    .size(11.2)
                    .font(mono_font())
                    .shaping(text::Shaping::Advanced)
                    .color(val_color),
            );
            out.push(
                container(r)
                    .padding(Padding {
                        left: indent + 14.0,
                        ..Padding::ZERO
                    })
                    .into(),
            );
        }
    }
}

