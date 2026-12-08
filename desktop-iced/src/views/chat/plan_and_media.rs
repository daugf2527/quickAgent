use crate::icons::{
    UiIcon, chevron_icon, plan_check_icon, ui_icon,
};
use crate::kernel::workspace_basename;
use crate::state::*;
use crate::theme::*;
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use crate::widgets::{leaf_dot, plan_progress_ring};
use iced::widget::{
    button, column, container, image, row, space, text,
};
use iced::{Alignment, Color, ContentFit, Element, Length, Padding};


use super::truncate_single_line;

fn is_step_done(status: &str) -> bool {
    matches!(status, "completed" | "done")
}

fn is_step_running(status: &str) -> bool {
    matches!(status, "in_progress" | "running")
}

fn is_step_blocked(status: &str) -> bool {
    status == "blocked"
}

fn is_step_failed(status: &str) -> bool {
    matches!(status, "interrupted" | "failed")
}

pub(super) fn view_plan_progress<'a>(
    steps: &'a [crate::kernel::PlanStepItem],
    plan_expanded_override: Option<bool>,
    task_running: bool,
    p: Palette,
    is_dark: bool,
    content_w: f32,
    toggle: impl FnOnce(bool) -> Message,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let ink4 = rgba(p.ink_4);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let ochre = rgba(p.ochre);

    let total = steps.len();
    let done = steps.iter().filter(|s| is_step_done(&s.status)).count();
    let has_failed = steps
        .iter()
        .any(|s| is_step_failed(&s.status) || s.substeps.iter().any(|c| is_step_failed(&c.status)));
    let has_blocked = steps
        .iter()
        .any(|s| is_step_blocked(&s.status) || s.substeps.iter().any(|c| is_step_blocked(&c.status)));
    let has_halted = has_failed || has_blocked;
    let all_done = total > 0 && done == total && !has_halted;
    let ratio = if total == 0 {
        0.0
    } else {
        done as f32 / total as f32
    };

    // Smart default: expanded while work is active/incomplete, calm compact bar once 100% done
    let expanded = plan_expanded_override.unwrap_or(!all_done);

    // Find current focus step for the compact right-side status pill
    let focus_step = steps
        .iter()
        .find(|s| is_step_failed(&s.status))
        .or_else(|| steps.iter().find(|s| is_step_blocked(&s.status)))
        .or_else(|| steps.iter().find(|s| is_step_running(&s.status)));

    let ring_accent = if has_failed {
        coral
    } else if has_blocked {
        ochre
    } else {
        brand
    };
    let check_hex = if is_dark { "#29be8f" } else { "#1d9e75" };

    let ring_track = if is_dark {
        Color::from_rgb8(0x2F, 0x41, 0x3C)
    } else {
        Color::from_rgb8(0xCE, 0xDF, 0xD7)
    };

    let mut header_row = row![
        plan_progress_ring(
            ratio,
            all_done,
            has_halted,
            ring_track,
            ring_accent,
            check_hex,
            if has_failed {
                coral
            } else if has_blocked {
                ochre
            } else {
                brand_deep
            },
        ),
        text("任务计划")
            .size(13.0)
            .font(bold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink1),
        container(
            text(format!("{done} / {total}"))
                .size(11.0)
                .font(mono_font())
                .color(if all_done { brand_deep } else { ink2 }),
        )
        .padding([2, 8])
        .style(move |_| flat_surface(
            if all_done { p.brand_soft } else { p.bg_paper },
            capsule_cut_radius(),
        )),
        space::horizontal(),
    ]
    .spacing(9)
    .align_y(Alignment::Center);

    let pct = (ratio * 100.0).round() as usize;
    if expanded {
        header_row = header_row.push(
            text(format!("{pct}%"))
                .size(11.5)
                .font(mono_font())
                .color(if all_done { brand_deep } else { ink3 }),
        );
    } else if let Some(active) = focus_step {
        let failed = is_step_failed(&active.status);
        let blocked = is_step_blocked(&active.status);
        let pill_bg = if failed {
            p.coral_soft
        } else if blocked || task_running {
            p.ochre_soft
        } else {
            p.bg_paper
        };
        let dot_c = if failed {
            coral
        } else if blocked || task_running {
            ochre
        } else {
            ink3
        };
        let short_title: String = if active.title.chars().count() > 26 {
            format!("{}…", active.title.chars().take(26).collect::<String>())
        } else {
            active.title.clone()
        };
        header_row = header_row.push(
            container(
                row![
                    leaf_dot(6.0, dot_c),
                    text(short_title)
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(if failed {
                            coral
                        } else if blocked {
                            ochre
                        } else {
                            ink1
                        }),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .padding([3, 10])
            .style(move |_| flat_surface(pill_bg, capsule_cut_radius())),
        );
    } else if all_done {
        header_row = header_row.push(
            container(
                text("已全部完成")
                    .size(11.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([3, 10])
            .style(move |_| flat_surface(p.brand_soft, capsule_cut_radius())),
        );
    }

    header_row = header_row.push(chevron_icon(expanded, is_dark));

    // Segmented milestone bar: one rounded flat pill per top-level step
    let mut seg_row = row![].spacing(4).width(Length::Fill);
    for step in steps.iter().take(16) {
        let seg_color = if is_step_done(&step.status) {
            brand
        } else if is_step_failed(&step.status) {
            coral
        } else if is_step_blocked(&step.status) {
            ochre
        } else if is_step_running(&step.status) {
            if task_running { ochre } else { ink3 }
        } else {
            p.bg_tint_hover
        };
        seg_row = seg_row.push(
            container(space())
                .width(Length::Fill)
                .height(Length::Fixed(4.5))
                .style(move |_| flat_surface(seg_color, 999.0.into())),
        );
    }

    let header_btn = button(
        column![header_row, seg_row]
            .spacing(10)
            .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding([0, 0])
    .style(ghost_button(ink1, ink1))
    .on_press(toggle(!expanded));

    let mut card_col = column![header_btn].spacing(10).width(Length::Fill);

    if expanded {
        let mut list_col = column![].spacing(6).width(Length::Fill);
        let tick_white = if is_dark { "#0c1412" } else { "#ffffff" };

        for (idx, step) in steps.iter().enumerate() {
            let done_s = is_step_done(&step.status);
            let run_s = is_step_running(&step.status);
            let fail_s = is_step_failed(&step.status);
            let blk_s = is_step_blocked(&step.status);
            let highlighted = run_s || fail_s || blk_s;

            // Left milestone node (organic leaf-stamp flat chip)
            let node: Element<'a, Message> = if done_s {
                container(plan_check_icon(10.5, tick_white))
                    .width(Length::Fixed(18.0))
                    .height(Length::Fixed(18.0))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center)
                    .style(move |_| flat_surface(brand, leaf_stamp_radius()))
                    .into()
            } else if fail_s {
                container(leaf_dot(7.0, coral))
                    .width(Length::Fixed(18.0))
                    .height(Length::Fixed(18.0))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center)
                    .style(move |_| flat_surface(p.coral_soft, leaf_stamp_radius()))
                    .into()
            } else if blk_s {
                container(leaf_dot(7.0, ochre))
                    .width(Length::Fixed(18.0))
                    .height(Length::Fixed(18.0))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center)
                    .style(move |_| flat_surface(p.ochre_soft, leaf_stamp_radius()))
                    .into()
            } else if run_s {
                container(leaf_dot(7.0, if task_running { ochre } else { ink3 }))
                    .width(Length::Fixed(18.0))
                    .height(Length::Fixed(18.0))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center)
                    .style(move |_| {
                        flat_surface(
                            if task_running { p.ochre_soft } else { p.bg_tint_hover },
                            leaf_stamp_radius(),
                        )
                    })
                    .into()
            } else {
                container(
                    text(format!("{}", idx + 1))
                        .size(10.0)
                        .font(mono_font())
                        .color(ink3),
                )
                .width(Length::Fixed(18.0))
                .height(Length::Fixed(18.0))
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .style(move |_| flat_surface(p.bg_tint_hover, leaf_stamp_radius()))
                .into()
            };

            let mut text_col = column![
                text(step.title.clone())
                    .size(12.5)
                    .font(if highlighted {
                        semibold_font()
                    } else {
                        ui_font()
                    })
                    .shaping(text::Shaping::Advanced)
                    .color(if highlighted {
                        ink1
                    } else if done_s {
                        ink2
                    } else {
                        ink3
                    }),
            ]
            .spacing(2)
            .width(Length::Fill);

            if let Some(note) = &step.note {
                text_col = text_col.push(
                    text(note.clone())
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                );
            }

            let mut step_row = row![node, text_col]
                .spacing(10)
                .align_y(Alignment::Start)
                .width(Length::Fill);

            if !step.substeps.is_empty() {
                let sub_done = step
                    .substeps
                    .iter()
                    .filter(|c| is_step_done(&c.status))
                    .count();
                step_row = step_row.push(
                    container(
                        text(format!("{sub_done}/{}", step.substeps.len()))
                            .size(10.0)
                            .font(mono_font())
                            .color(ink3),
                    )
                    .padding([2, 6])
                    .style(move |_| flat_surface(p.bg_tint_hover, 999.0.into())),
                );
            }

            if highlighted {
                let (badge_txt, badge_bg, badge_fg) = if fail_s {
                    (
                        if step.status == "interrupted" { "已中断" } else { "已失败" },
                        p.coral_soft,
                        coral,
                    )
                } else if blk_s {
                    ("受阻", p.ochre_soft, ochre)
                } else if task_running {
                    ("进行中", p.ochre_soft, ink1)
                } else {
                    ("未完成", p.bg_tint_hover, ink2)
                };
                step_row = step_row.push(
                    container(
                        text(badge_txt)
                            .size(10.0)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(badge_fg),
                    )
                    .padding([2, 8])
                    .style(move |_| flat_surface(badge_bg, capsule_cut_radius())),
                );
            }

            let mut step_wrap = column![step_row].spacing(5).width(Length::Fill);

            // Indented substeps when present
            if !step.substeps.is_empty() {
                let mut sub_col = column![]
                    .spacing(4)
                    .padding(Padding {
                        left: 28.0,
                        top: 2.0,
                        right: 0.0,
                        bottom: 0.0,
                    });
                for sub in &step.substeps {
                    let s_done = is_step_done(&sub.status);
                    let s_run = is_step_running(&sub.status);
                    let s_fail = is_step_failed(&sub.status);
                    let s_blk = is_step_blocked(&sub.status);
                    let dot_c = if s_done {
                        brand
                    } else if s_fail {
                        coral
                    } else if s_blk || s_run {
                        ochre
                    } else {
                        ink4
                    };
                    sub_col = sub_col.push(
                        row![
                            leaf_dot(5.5, dot_c),
                            text(sub.title.clone())
                                .size(11.5)
                                .shaping(text::Shaping::Advanced)
                                .color(if s_run || s_fail || s_blk { ink1 } else { ink3 }),
                        ]
                        .spacing(7)
                        .align_y(Alignment::Center),
                    );
                }
                step_wrap = step_wrap.push(sub_col);
            }

            if highlighted {
                let hi_bg = if fail_s {
                    p.coral_soft
                } else if blk_s {
                    p.ochre_soft
                } else {
                    p.bg_paper
                };
                list_col = list_col.push(
                    container(step_wrap)
                        .padding(Padding::from([8, 12]))
                        .width(Length::Fill)
                        .style(move |_| flat_surface(hi_bg, 14.0.into())),
                );
            } else {
                list_col = list_col.push(
                    container(step_wrap)
                        .padding(Padding::from([3, 6]))
                        .width(Length::Fill),
                );
            }
        }

        card_col = card_col.push(
            container(paper_scroll(list_col, p))
                .max_height(220.0)
                .width(Length::Fill),
        );
    }

    container(card_col)
        .padding(Padding::from([12, 16]))
        .width(Length::Fixed(content_w))
        .style(move |_| flat_surface(p.bg_tint_solid, composer_radius()))
        .into()
}


pub(super) fn approval_tool_label(tool: &str) -> &'static str {
    match tool {
        "exec_command" | "run_program" => "运行命令",
        "write_stdin" => "向命令会话写入输入或读取输出",
        "kill_session" => "终止命令会话",
        "run_project_script" => "运行项目脚本",
        "install_dependencies" => "安装依赖",
        "stop_project_process" => "停止项目进程",
        "browser_open" => "打开浏览器",
        "browser_click" => "在浏览器里点击",
        "browser_press_key" => "在浏览器里按键",
        "browser_upload" => "在浏览器里上传文件",
        "browser_screenshot" => "浏览器截图",
        "browser_read" => "读取浏览器页面",
        "browser_wait" => "等待浏览器页面",
        "browser_diagnostics" => "读取浏览器诊断",
        "browser_close" => "关闭浏览器",
        "write_file" => "写入工作区外的文件",
        "edit_file" | "replace_range" => "修改工作区外的文件",
        "sync_git" => "同步 Git 仓库",
        "read_git" => "读取工作区外的 Git 仓库",
        "read_file" | "read_file_lines" => "读取工作区外的文件",
        "list_dir" => "查看工作区外的目录",
        "search_text" => "在工作区外搜索",
        _ => "敏感操作授权",
    }
}

pub(super) fn view_visual_evidence_strip<'a>(
    app: &'a AppRuntime,
    items: &[&crate::kernel::VisualEvidenceItem],
    content_w: f32,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);

    let gallery: Vec<LightboxItem> = items
        .iter()
        .filter_map(|it| {
            let key = format!("{}/{}", it.task_id, it.artifact_id);
            let path = app
                .visual_cache_paths
                .get(&key)
                .cloned()
                .or_else(|| {
                    let direct = std::path::PathBuf::from(&it.artifact_id);
                    direct.is_file().then_some(direct)
                })?;
            Some(LightboxItem {
                title: workspace_basename(&it.artifact_id),
                subtitle: format!("{} · 视觉证据", it.tool),
                path,
                task_id: Some(it.task_id.clone()),
            })
        })
        .collect();

    let mut strip = row![].spacing(10).align_y(Alignment::Center);
    for it in items.iter().take(8) {
        let key = format!("{}/{}", it.task_id, it.artifact_id);
        let local_path = app
            .visual_cache_paths
            .get(&key)
            .cloned()
            .or_else(|| {
                let direct = std::path::PathBuf::from(&it.artifact_id);
                direct.is_file().then_some(direct)
            });

        let thumb_body: Element<'a, Message> = if let Some(pth) = local_path.as_ref() {
            container(
                image(image::Handle::from_path(pth))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .content_fit(ContentFit::Contain),
            )
            .width(Length::Fixed(136.0))
            .height(Length::Fixed(82.0))
            .padding(6)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(move |_| flat_surface(p.bg_paper, 10.0.into()))
            .into()
        } else {
            container(
                text(if app.failed_visual_downloads.contains_key(&key)
                    && !app.pending_visual_downloads.contains(&key)
                { "图片不可用" } else { "加载图片…" })
                    .size(10.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .width(Length::Fixed(136.0))
            .height(Length::Fixed(82.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(move |_| flat_surface(p.bg_paper, 10.0.into()))
            .into()
        };

        let short_name = truncate_single_line(&workspace_basename(&it.artifact_id), 14);
        let dl_source = if let Some(pth) = local_path.clone() {
            crate::kernel::DownloadAssetSource::LocalFile {
                path: pth,
                suggested_name: Some(workspace_basename(&it.artifact_id)),
            }
        } else {
            crate::kernel::DownloadAssetSource::VisualArtifact {
                task_id: it.task_id.clone(),
                artifact_id: it.artifact_id.clone(),
                suggested_name: Some(workspace_basename(&it.artifact_id)),
            }
        };
        let dl_btn = button(
            container(ui_icon(UiIcon::Download, 11.5, brand_deep))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
        )
        .width(Length::Fixed(22.0))
        .height(Length::Fixed(22.0))
        .padding(0)
        .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 999.0.into()))
        .on_press(Message::DownloadAsset(dl_source));

        let badge_row = row![
            container(
                text(truncate_single_line(&it.tool, 10))
                    .size(9.5)
                    .font(mono_font())
                    .wrapping(text::Wrapping::None)
                    .color(brand_deep),
            )
            .padding([1, 5])
            .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
            text(short_name)
                .size(10.5)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            dl_btn,
        ]
        .spacing(5)
        .align_y(Alignment::Center);

        let lb_idx = local_path.as_ref().and_then(|pth| gallery.iter().position(|g| {
            &g.path == pth && g.title == workspace_basename(&it.artifact_id)
                && g.task_id.as_deref() == Some(it.task_id.as_str())
        }));

        let mut thumb_btn = button(
            container(thumb_body).id(iced::widget::Id::new("visual-evidence-thumbnail")),
        )
        .padding(0)
        .style(flat_button(
            Color::TRANSPARENT,
            p.bg_tint_hover,
            ink1,
            10.0.into(),
        ));
        if let Some(index) = lb_idx {
            thumb_btn = thumb_btn.on_press(Message::OpenLightbox {
                items: gallery.clone(),
                index,
            });
        }

        let card = container(column![thumb_btn, badge_row].spacing(6))
            .padding(8)
            .style(move |_| flat_surface(p.bg_tint_solid, 14.0.into()));

        strip = strip.push(card);
    }

    container(
        paper_scroll_x(
            strip.padding(Padding {
                bottom: 4.0,
                ..Padding::ZERO
            }),
            p,
        )
        .width(Length::Fixed((content_w - 30.0).max(200.0))),
    )
    .padding(Padding {
        left: 30.0,
        ..Padding::ZERO
    })
    .into()
}

