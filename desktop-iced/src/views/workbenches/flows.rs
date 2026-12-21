//! Built-in Engineering Workbenches in Pure-Paper Flat Poster Style:
//! 1. Blueprint Workbench (interactive Canvas + MiniMap + Inspector + Playbooks + Inbox)
//! 2. Git Workbench (Commit Graph Canvas + Working Tree Stage/Commit/Branch/Stash + Recursive Files)
//! 3. Daily Report Workbench (Monthly Calendar + History Load/Update + 3-Part Editor + Guide + Auth)

use crate::icons::{DockIcon, UiIcon, dock_icon, ui_icon};
use crate::kernel::{
    DiffLineKind, compact_relative_time,
    compute_diff_render_lines, workspace_basename,
};
use crate::state::*;
use crate::theme::*;
use crate::views::typography::{self as typo, TitleLevel};
use crate::views::{
    bold_font, leaf_primary_btn, mono_font, panel_resizer, semibold_font, ui_font,
};
use crate::widgets::leaf_dot;
use iced::widget::{
    button, column, container, row, space, text, text_input,
};
use iced::{
    Alignment, Color, Element, Length, Padding,
};

use super::blueprint::view_blueprint;

// =========================================================================

/// Dock #2 top-level shell mirroring React `App.tsx:452-510`:
/// Top 46px segmented switcher (`历史编排与技能` | `通用知识图谱与最短路径`) + body.
pub fn view_workbench_shell<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);

    let mode = app.workbench_mode;
    let mode_btn = |label: &'static str, target: WorkbenchMode| {
        let active = mode == target;
        button(
            text(label)
                .size(12.5)
                .font(if active { bold_font() } else { semibold_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if active { ink1 } else { ink3 }),
        )
        .padding([5, 14])
        .style(flat_button(
            if active { p.bg_paper } else { Color::TRANSPARENT },
            p.bg_tint_hover,
            ink1,
            999.0.into(),
        ))
        .on_press(Message::SelectWorkbenchMode(target))
    };

    let tabs = container(
        row![
            mode_btn("历史编排与技能", WorkbenchMode::Flows),
            mode_btn("通用知识图谱与最短路径", WorkbenchMode::Blueprint),
        ]
        .spacing(2),
    )
    .padding(3)
    .style(move |_| flat_surface(p.bg_tint_solid, 999.0.into()));

    let hint = match mode {
        WorkbenchMode::Flows => "查看历史会话编排代码，或沉淀为带来源的知识图谱决策",
        WorkbenchMode::Blueprint => "跨领域知识图谱 · 代码、文档、数据、决策与运营关系",
    };

    let top_bar = container(
        row![
            tabs,
            space().width(Length::Fixed(14.0)),
            text(hint)
                .size(11.5)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
            space::horizontal(),
            if mode == WorkbenchMode::Flows {
                Element::from(
                    button(
                        text("刷新草稿")
                            .size(11.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    )
                    .padding([5, 11])
                    .style(flat_button(
                        p.brand_soft,
                        p.bg_tint_hover,
                        brand_deep,
                        999.0.into(),
                    ))
                    .on_press(Message::SkillWbLoadDrafts),
                )
            } else {
                Element::from(space().width(0))
            },
        ]
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .height(Length::Fixed(46.0))
    .width(Length::Fill)
    .padding(Padding::from([0, 18]))
    .align_y(Alignment::Center);

    let body = match mode {
        WorkbenchMode::Blueprint => view_blueprint(app, p),
        WorkbenchMode::Flows => view_skill_workbench(app, p),
    };

    column![top_bar, body]
        .spacing(0)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

/// Pure-Paper `SkillWorkbench` (`frontend/src/components/SkillWorkbench.tsx`):
/// Left grouped session rail + Right turn/program code comparison (`原始流程 | 当前草稿 | 查看差异`)
/// + Distill to Blueprint + Create/Open Draft Companion Chat.
fn view_skill_workbench<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let ink4 = rgba(p.ink_4);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);

    let wb = &app.skill_wb;
    let q = wb.query.trim().to_lowercase();

    // Draft lookup by source_task so sessions with existing drafts show a badge
    let draft_task_ids: std::collections::HashSet<&str> = wb
        .drafts
        .iter()
        .filter(|d| !d.source_task.is_empty())
        .map(|d| d.source_task.as_str())
        .collect();
    let hidden_chat_ids: std::collections::HashSet<&str> = wb
        .drafts
        .iter()
        .filter_map(|d| d.chat_task.as_deref())
        .collect();

    // 1. Left Session Rail (248px, bg_tint_panel)
    let mut rail_list = column![].spacing(4).width(Length::Fill);

    let visible_tasks: Vec<&crate::kernel::TaskItem> = app
        .tasks
        .iter()
        .filter(|t| !t.archived && !hidden_chat_ids.contains(t.task_id.as_str()))
        .filter(|t| {
            if q.is_empty() {
                return true;
            }
            t.title
                .as_deref()
                .unwrap_or("")
                .to_lowercase()
                .contains(&q)
                || t.prompt.to_lowercase().contains(&q)
                || t.workspace
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase()
                    .contains(&q)
        })
        .take(50)
        .collect();

    if visible_tasks.is_empty() {
        rail_list = rail_list.push(
            container(
                text(if q.is_empty() {
                    "还没有历史会话"
                } else {
                    "没有匹配的会话"
                })
                .size(12.0)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
            )
            .padding([16, 8]),
        );
    } else {
        for t in &visible_tasks {
            let is_sel = wb.selected_task_id.as_deref() == Some(t.task_id.as_str());
            let has_draft = draft_task_ids.contains(t.task_id.as_str());
            let raw = t
                .title
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(t.prompt.as_str());
            let clean: String = raw.split_whitespace().collect::<Vec<_>>().join(" ");
            let short: String = {
                let mut units = 0usize;
                let mut out = String::new();
                for ch in clean.chars() {
                    let w = if ch.is_ascii() { 1 } else { 2 };
                    if units + w > 24 {
                        out.push('…');
                        break;
                    }
                    units += w;
                    out.push(ch);
                }
                if out.is_empty() {
                    "未命名会话".into()
                } else {
                    out
                }
            };
            let rel = compact_relative_time(t.updated_at.max(t.created_at));
            let ws_tag = t
                .workspace
                .as_deref()
                .filter(|w| !w.trim().is_empty())
                .map(workspace_basename)
                .unwrap_or_else(|| "普通聊天".into());

            let mut meta_row = row![
                text(format!("{rel} · {ws_tag}"))
                    .size(10.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink4),
                space::horizontal(),
            ]
            .spacing(4)
            .align_y(Alignment::Center);

            if has_draft {
                meta_row = meta_row.push(
                    container(
                        text("草稿")
                            .size(9.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    )
                    .padding([1, 6])
                    .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
                );
            }

            rail_list = rail_list.push(
                button(
                    column![
                        row![
                            leaf_dot(5.5, if is_sel { brand } else { ink4 }),
                            text(short)
                                .size(12.0)
                                .font(if is_sel { bold_font() } else { ui_font() })
                                .wrapping(text::Wrapping::None)
                                .shaping(text::Shaping::Advanced)
                                .color(if is_sel { ink1 } else { ink2 }),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                        meta_row,
                    ]
                    .spacing(3),
                )
                .width(Length::Fill)
                .padding([8, 10])
                .style(flat_button(
                    if is_sel { p.brand_soft } else { Color::TRANSPARENT },
                    p.bg_tint_hover,
                    ink1,
                    10.0.into(),
                ))
                .on_press(Message::SkillWbSelectTask(t.task_id.clone())),
            );
        }
    }

    if app.daily_report_available() {
        rail_list = rail_list.push(space().height(Length::Fixed(10.0)));
        rail_list = rail_list.push(typo::eyebrow("插件页", p));
        rail_list = rail_list.push(
            button(
                row![
                    dock_icon(DockIcon::Plugins, 14.0, brand_deep),
                    text("工作日报")
                        .size(12.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    space::horizontal(),
                    text("↗").size(11.0).color(ink3),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([8, 10])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 10.0.into()))
            .on_press(Message::OpenPluginPage(Some("daily-report".into()))),
        );
    }

    let left_rail = container(
        column![
            row![
                typo::title("历史会话", TitleLevel::H5, p),
                space::horizontal(),
                text(format!("{}", visible_tasks.len()))
                    .size(11.0)
                    .font(mono_font())
                    .color(ink4),
            ]
            .align_y(Alignment::Center),
            container(
                row![
                    ui_icon(UiIcon::Search, 13.0, ink3),
                    text_input("搜索会话标题与内容…", &wb.query)
                        .on_input(Message::SkillWbQueryChanged)
                        .size(12.0)
                        .padding([5, 4])
                        .style(borderless_input(p)),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding(Padding::from([1, 8]))
            .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into())),
            paper_scroll(rail_list, p)
                .width(Length::Fill)
                .height(Length::Fill),
        ]
        .spacing(10)
        .height(Length::Fill),
    )
    .width(Length::Fixed(app.splits.skill_left_width))
    .height(Length::Fill)
    .padding(14)
    .style(move |_| flat_surface(p.bg_paper, 0.0.into()));

    // 2. Main Right Panel
    let sel_task = wb
        .selected_task_id
        .as_deref()
        .and_then(|id| app.tasks.iter().find(|t| t.task_id == id));

    let main_pane: Element<'a, Message> = if let Some(task) = sel_task {
        let task_id = task.task_id.clone();
        let title = task
            .title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(task.prompt.as_str());
        let clean_title: String = title.split_whitespace().collect::<Vec<_>>().join(" ");
        let short_title: String = if clean_title.chars().count() > 48 {
            format!("{}…", clean_title.chars().take(47).collect::<String>())
        } else {
            clean_title
        };
        let ws_badge = task
            .workspace
            .as_deref()
            .filter(|w| !w.trim().is_empty())
            .map(workspace_basename)
            .unwrap_or_else(|| "普通聊天".into());

        // Session header
        let session_header = container(
            row![
                ui_icon(UiIcon::Doc, 16.0, brand_deep),
                column![
                    typo::title(short_title, TitleLevel::H4, p),
                    typo::caption(ws_badge, p),
                ]
                .spacing(2),
                space::horizontal(),
                button(
                    text("打开原会话 ↗")
                        .size(12.0)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                )
                .padding([6, 12])
                .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 999.0.into()))
                .on_press(Message::CodeChatOpenInMain(task_id.clone())),
            ]
            .spacing(10)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        )
        .width(Length::Fill)
        .padding(Padding::from([12, 16]))
        .style(move |_| flat_surface(p.bg_tint_solid, 16.0.into()));

        // Programs / Draft code area
        let content_area: Element<'a, Message> = if wb.loading_programs {
            container(
                text("正在读取本会话的编排代码记录…")
                    .size(13.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into()
        } else if !wb.load_error.is_empty() {
            container(
                text(format!("读取流程记录失败：{}", wb.load_error))
                    .size(12.5)
                    .shaping(text::Shaping::Advanced)
                    .color(coral),
            )
            .padding(20)
            .into()
        } else if wb.programs.is_empty() && wb.draft_files.is_empty() {
            container(
                container(
                    column![
                        ui_icon(UiIcon::Code, 24.0, ink3),
                        text("这个会话没有运行过流程代码")
                            .size(14.0)
                            .font(bold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                        text("直接回答或在对话里使用工具的工作不一定留下流程代码；可将稳定知识沉淀到个人图谱。")
                            .size(12.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                        row![
                            leaf_primary_btn(
                                "",
                                p,
                                Message::SkillWbDistillToBlueprint(task_id.clone()),
                            ),
                        ]
                        .spacing(10),
                    ]
                    .spacing(10)
                    .align_x(Alignment::Center),
                )
                .width(Length::Fixed(440.0))
                .padding(24)
                .style(move |_| flat_surface(p.bg_tint_solid, arch_radius())),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into()
        } else {
            let active_idx = wb
                .selected_turn_idx
                .min(wb.programs.len().saturating_sub(1));
            let active_turn = wb.programs.get(active_idx);
            let active_draft = wb.active_draft_id.as_deref().and_then(|did| {
                wb.drafts.iter().find(|d| d.id == did)
            });

            // Turn switcher pills
            let mut turn_row = row![
                text(format!("流程代码 · 共 {} 轮", wb.programs.len()))
                    .size(12.0)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            ]
            .spacing(6)
            .align_y(Alignment::Center);
            for (idx, (turn_no, _)) in wb.programs.iter().take(10).enumerate() {
                let is_cur = idx == active_idx && wb.selected_file_path.is_none();
                turn_row = turn_row.push(
                    button(
                        text(format!("第 {turn_no} 轮"))
                            .size(11.5)
                            .font(if is_cur { bold_font() } else { semibold_font() })
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(if is_cur { brand_deep } else { ink3 }),
                    )
                    .padding([4, 10])
                    .style(flat_button(
                        if is_cur { p.brand_soft } else { p.bg_tint_solid },
                        p.bg_tint_hover,
                        ink1,
                        999.0.into(),
                    ))
                    .on_press(Message::SkillWbSelectTurn(idx)),
                );
            }

            // Pick original vs draft text
            let active_file = wb.selected_file_path.as_deref().and_then(|fp| {
                wb.draft_files.iter().find(|f| f.path == fp)
            }).or_else(|| wb.draft_files.first());

            let original_src = active_file
                .and_then(|f| f.original.as_deref())
                .or_else(|| active_turn.map(|(_, s)| s.as_str()))
                .unwrap_or("");
            let draft_src = active_file
                .map(|f| f.current.as_str())
                .unwrap_or(original_src);
            let has_draft = active_draft.is_some();

            let code_tab = if !has_draft {
                SkillCodeTab::Original
            } else {
                wb.code_tab
            };
            let displayed_src = match code_tab {
                SkillCodeTab::Original => original_src,
                SkillCodeTab::Draft => draft_src,
                SkillCodeTab::Diff => draft_src,
            };

            let code_tab_btn = |label: &'static str, target: SkillCodeTab, enabled: bool| {
                let active = code_tab == target;
                let mut b = button(
                    text(label)
                        .size(12.0)
                        .font(if active { bold_font() } else { semibold_font() })
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(if !enabled {
                            ink4
                        } else if active {
                            ink1
                        } else {
                            ink3
                        }),
                )
                .padding([5, 12])
                .style(flat_button(
                    if active { p.bg_paper } else { Color::TRANSPARENT },
                    p.bg_tint_hover,
                    ink1,
                    999.0.into(),
                ));
                if enabled {
                    b = b.on_press(Message::SkillWbSelectCodeTab(target));
                }
                b
            };

            let diff_lines = if has_draft {
                compute_diff_render_lines(original_src, draft_src)
            } else {
                Vec::new()
            };
            let added_cnt = diff_lines
                .iter()
                .filter(|l| l.kind == DiffLineKind::Added)
                .count();
            let del_cnt = diff_lines
                .iter()
                .filter(|l| l.kind == DiffLineKind::Deleted)
                .count();

            // Code Panel Action Row
            let mut action_row = row![
                container(
                    row![
                        code_tab_btn("原始流程", SkillCodeTab::Original, true),
                        code_tab_btn("当前草稿", SkillCodeTab::Draft, has_draft),
                        code_tab_btn("查看差异", SkillCodeTab::Diff, has_draft),
                    ]
                    .spacing(2),
                )
                .padding(3)
                .style(move |_| flat_surface(p.bg_tint_hover, 999.0.into())),
            ]
            .spacing(8)
            .align_y(Alignment::Center);

            if has_draft && (added_cnt > 0 || del_cnt > 0) {
                action_row = action_row.push(
                    container(
                        row![
                            text(format!("+{added_cnt}"))
                                .size(11.0)
                                .font(mono_font())
                                .color(brand_deep),
                            text(format!("-{del_cnt}"))
                                .size(11.0)
                                .font(mono_font())
                                .color(coral),
                        ]
                        .spacing(5),
                    )
                    .padding([3, 8])
                    .style(move |_| flat_surface(p.bg_paper, 999.0.into())),
                );
            }

            action_row = action_row.push(space::horizontal());
            action_row = action_row.push(
                button(
                    text("复制代码")
                        .size(11.5)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                )
                .padding([5, 11])
                .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 999.0.into()))
                .on_press(Message::CopyToClipboard(
                    displayed_src.to_string(),
                    "已复制流程代码".into(),
                )),
            );
            action_row = action_row.push(
                button(
                    text("提炼到蓝图")
                        .size(11.5)
                        .font(semibold_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                )
                .padding([5, 11])
                .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 999.0.into()))
                .on_press(Message::SkillWbDistillToBlueprint(task_id.clone())),
            );

            if let Some(d) = active_draft {
                action_row = action_row.push(leaf_primary_btn(
                    "伴随 AI 改草稿",
                    p,
                    Message::SkillWbOpenDraftChat(d.id.clone()),
                ));
            } else {
                action_row = action_row.push(leaf_primary_btn(
                    if wb.creating_draft {
                        "正在创建…"
                    } else {
                        "创建技能草稿"
                    },
                    p,
                    Message::SkillWbCreateDraft(task_id.clone()),
                ));
            }

            // Optional draft file pills when multiple files exist
            let mut code_card_col = column![action_row].spacing(10).height(Length::Fill);
            if wb.draft_files.len() > 1 {
                let mut frow = row![
                    text("草稿文件:")
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(6)
                .align_y(Alignment::Center);
                for f in wb.draft_files.iter().take(8) {
                    let is_f = active_file.map(|af| af.path == f.path).unwrap_or(false);
                    frow = frow.push(
                        button(
                            text(f.path.clone())
                                .size(11.0)
                                .font(mono_font())
                                .color(if is_f { brand_deep } else { ink2 }),
                        )
                        .padding([3, 9])
                        .style(flat_button(
                            if is_f { p.brand_soft } else { p.bg_paper },
                            p.bg_tint_hover,
                            ink1,
                            8.0.into(),
                        ))
                        .on_press(Message::SkillWbSelectFile(Some(f.path.clone()))),
                    );
                }
                code_card_col = code_card_col.push(frow);
            }

            // Code or Diff Body
            let viewer_col: Element<'a, Message> = if code_tab == SkillCodeTab::Diff {
                let mut dcol = column![].spacing(1).width(Length::Fill);
                if diff_lines.is_empty() {
                    dcol = dcol.push(
                        container(
                            text("当前草稿与原始流程代码一致，暂无改动差异。点击右上角「伴随 AI 改草稿」让 AI 整理成可复用技能。")
                                .size(12.5)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        )
                        .padding(18),
                    );
                } else {
                    for dl in diff_lines.iter().take(400) {
                        let (row_bg, prefix, fg) = match dl.kind {
                            DiffLineKind::Added => (p.brand_soft, "+", brand_deep),
                            DiffLineKind::Deleted => (p.coral_soft, "-", coral),
                            DiffLineKind::HunkHeader => (p.bg_tint_solid, "@@", ink3),
                            DiffLineKind::Context => (Color::TRANSPARENT, " ", ink2),
                        };
                        let ln = dl
                            .new_no
                            .or(dl.old_no)
                            .map(|n| format!("{n:>4}"))
                            .unwrap_or_else(|| "    ".into());
                        dcol = dcol.push(
                            container(
                                row![
                                    text(ln).size(11.0).font(mono_font()).color(ink4),
                                    text(prefix).size(11.5).font(mono_font()).color(fg),
                                    text(dl.text.clone()).size(11.5).font(mono_font()).color(fg),
                                ]
                                .spacing(8),
                            )
                            .width(Length::Fill)
                            .padding([2, 10])
                            .style(move |_| flat_surface(row_bg, 4.0.into())),
                        );
                    }
                }
                paper_scroll(dcol, p)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into()
            } else {
                let mut lines_col = column![].spacing(2).width(Length::Fill);
                for (i, line) in displayed_src.lines().take(500).enumerate() {
                    lines_col = lines_col.push(
                        row![
                            text(format!("{:>4}", i + 1))
                                .size(11.0)
                                .font(mono_font())
                                .color(ink4),
                            text(line.to_string())
                                .size(12.0)
                                .font(mono_font())
                                .color(ink1),
                        ]
                        .spacing(12),
                    );
                }
                paper_scroll(lines_col, p)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .into()
            };

            code_card_col = code_card_col.push(
                container(viewer_col)
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .padding(10)
                    .style(move |_| flat_surface(p.bg_paper, 14.0.into())),
            );

            let code_card = container(code_card_col)
                .width(Length::Fill)
                .height(Length::Fill)
                .padding(14)
                .style(move |_| iced::widget::container::Style {
                    background: Some(p.bg_paper.into()),
                    border: iced::Border {
                        color: rgba(p.ink_4).scale_alpha(0.24),
                        width: 1.0,
                        radius: 14.0.into(),
                    },
                    ..Default::default()
                });

            column![turn_row, code_card]
                .spacing(10)
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
        };

        container(
            column![session_header, content_area]
                .spacing(12)
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding::from([10, 18]))
        .into()
    } else {
        // Centered Empty Hero matching React `SkillWorkbench.tsx:307`
        let card = container(
            column![
                container(ui_icon(UiIcon::Code, 22.0, brand_deep))
                    .width(Length::Fixed(46.0))
                    .height(Length::Fixed(46.0))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center)
                    .style(move |_| flat_surface(p.brand_soft, leaf_stamp_radius())),
                typo::title("选择一个历史会话", TitleLevel::H3, p),
                typo::secondary(
                    "查看编排流程与改动差异，或创建技能草稿并沉淀可复用知识。",
                    p,
                ),
            ]
            .spacing(10)
            .align_x(Alignment::Center),
        )
        .width(Length::Fixed(460.0))
        .padding(28)
        .style(move |_| flat_surface(p.bg_paper, arch_radius()));

        container(card)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .into()
    };

    row![
        left_rail,
        panel_resizer(app, ResizeSide::SkillLeft, p),
        main_pane,
    ]
    .spacing(0)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}
