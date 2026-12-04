use crate::icons::{
    UiIcon, brand_mark, ui_icon,
};
use crate::kernel::workspace_basename;
use crate::state::*;
use crate::text_cache::MacTextCache;
use crate::theme::*;
use crate::views::{mono_font, semibold_font, ui_font};
use crate::widgets::leaf_dot;
use cosmic_text::Weight as CosmicWeight;
use iced::widget::{
    Id, button, column, container, row, space, text,
    tooltip,
};
use iced::{Alignment, Background, Border, Color, Element, Length, Padding};


mod composer;
mod overlays;
mod plan_and_media;
mod transcript;

pub use composer::view_context_usage_pill;
pub(super) use composer::{view_prompt_queue, view_user_text};
pub use overlays::{view_model_picker_overlay, view_risk_confirm_overlay};
pub(super) use transcript::{view_copied_file_link, view_user_attachments, view_user_question};

use composer::view_composer;
use transcript::view_conversation;
#[cfg(test)]
use transcript::{process_summary, transcript_rows};

pub fn chat_scroll_id() -> Id {
    Id::new("chat_stream_scroll")
}

fn format_turn_duration(ms: i64) -> String {
    let secs = (ms.max(0) / 1000) as u64;
    if secs < 60 {
        format!("{secs}s")
    } else {
        let mins = secs / 60;
        let rem = secs % 60;
        format!("{mins}m {rem}s")
    }
}

fn truncate_single_line(s: &str, max_units: usize) -> String {
    let clean = s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut used = 0usize;
    let mut out = String::new();
    for ch in clean.chars() {
        let w = if ch.is_ascii() { 1 } else { 2 };
        if used + w > max_units {
            out.push('…');
            return out;
        }
        used += w;
        out.push(ch);
    }
    out
}

fn edited_path_label(path: &str, max_units: usize) -> &str {
    let width = |ch: char| if ch.is_ascii() { 1 } else { 2 };
    let mut used = 0;
    for (idx, ch) in path.char_indices().rev() {
        used += width(ch);
        if used > max_units {
            // Reserve one extra cell for the ellipsis without splitting Unicode.
            let tail = &path[idx + ch.len_utf8()..];
            return match tail.chars().next() {
                Some(first) => &tail[first.len_utf8()..],
                None => tail,
            };
        }
    }
    path
}

fn floating_picker_style(p: Palette, dark: bool) -> container::Style {
    container::Style {
        background: Some(Background::Color(p.bg_paper)),
        border: Border {
            color: Color { a: if dark { 0.16 } else { 0.12 }, ..rgba(p.ink_4) },
            width: 1.0,
            radius: 16.0.into(),
        },
        shadow: iced::Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, if dark { 0.42 } else { 0.13 }),
            offset: iced::Vector::new(0.0, 10.0),
            blur_radius: 28.0,
        },
        ..container::Style::default()
    }
}

fn header_tip<'a, M: 'a>(
    target: impl Into<Element<'a, M>>,
    tip: &'static str,
    p: Palette,
) -> Element<'a, M> {
    let fg = rgba(p.ink_1);
    tooltip(
        target,
        container(
            text(tip)
                .size(11.5)
                .shaping(text::Shaping::Advanced)
                .color(fg),
        )
        .padding([5, 10])
        .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())),
        tooltip::Position::Bottom,
    )
    .gap(6)
    .into()
}

pub fn view_chat_area<'a>(
    app: &'a AppRuntime,
    p: Palette,
    cache: &MacTextCache,
) -> Element<'a, Message> {
    if (app.hero_mode || app.active_task_id.is_none()) && app.visible_pending(PermissionTarget::Main).next().is_none() {
        return view_hero_poster(app, p, cache);
    }
    view_conversation(app, p, cache)
}

// =========================================================================
// T04 · MINIMALIST REACT-ALIGNED HERO WELCOME PAGE (`AgentPage.tsx::HeroPage`)
// =========================================================================

fn view_hero_poster<'a>(
    app: &'a AppRuntime,
    p: Palette,
    cache: &MacTextCache,
) -> Element<'a, Message> {
    let dark = app.tone.is_dark();
    let brand_deep = rgba(p.brand_deep);
    let content_w = app.center_content_width().min(688.0);

    let active_ws = app.active_workspace();
    let current_ws = app
        .projects
        .iter()
        .find(|proj| proj.path == active_ws)
        .map(|proj| proj.path.as_str())
        .unwrap_or("");
    let ws_name = if current_ws.trim().is_empty() {
        String::new()
    } else {
        workspace_basename(current_ws)
    };

    let heading_row: Element<'a, Message> = if app.sidebar_mode == SidebarMode::Chat {
        cache.render_text(
            "今天想聊点什么",
            26.0,
            35.0,
            content_w,
            p.ink_1,
            CosmicWeight::SEMIBOLD,
            false,
        )
    } else if ws_name.is_empty() {
        cache.render_text(
            "准备好开始新的代码任务了吗",
            26.0,
            35.0,
            content_w,
            p.ink_1,
            CosmicWeight::SEMIBOLD,
            false,
        )
    } else {
        row![
            cache.render_text(
                "在",
                26.0,
                35.0,
                40.0,
                p.ink_1,
                CosmicWeight::SEMIBOLD,
                false,
            ),
            container(
                text(ws_name)
                    .size(21.0)
                    .font(mono_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([3, 12])
            .style(move |_| flat_surface(p.brand_soft, leaf_stamp_radius())),
            cache.render_text(
                "开始",
                26.0,
                35.0,
                64.0,
                p.ink_1,
                CosmicWeight::SEMIBOLD,
                false,
            ),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .into()
    };

    let welcome_stack = column![
        brand_mark(44.0, dark),
        heading_row,
        container(view_composer(
            app,
            p,
            if app.sidebar_mode == SidebarMode::Chat {
                "输入你想聊的话题，回车发送…"
            } else {
                "输入代码任务，@ 引用源码或 / 唤醒技能，回车发送…"
            },
            cache,
        ))
        .width(Length::Fixed(content_w))
        .padding(Padding {
            top: 8.0,
            ..Padding::ZERO
        }),
    ]
    .spacing(18)
    .align_x(Alignment::Center)
    .width(Length::Fixed(content_w));

    container(welcome_stack)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .padding(Padding::from([24, 24]))
        .into()
}

// =========================================================================
// T05 · EXACT 48px REACT CONVERSATION HEADER (`CodexHeader.module.css`)
// =========================================================================

fn turn_title(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains("](file;file://") {
        return text.into();
    }
    let (body, links) = crate::kernel::split_copied_file_links(text);
    if !body.trim().is_empty() {
        return body.into();
    }
    links.first().and_then(|token| crate::kernel::copied_file_link(token))
        .map_or_else(|| text.into(), |(_, file)| workspace_basename(&file.path).into())
}

fn view_conversation_header<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let active_task = app.active_task();
    let parent_prefix = active_task
        .and_then(|t| t.parent_task_id.as_deref())
        .and_then(|pid| app.tasks.iter().find(|t| t.task_id == pid))
        .and_then(|pt| pt.title.as_deref())
        .filter(|s| !s.trim().is_empty())
        .map(|s| {
            let clean = crate::kernel::strip_studio_view_context(s);
            format!("{} / ", truncate_single_line(&clean, 16))
        })
        .unwrap_or_default();

    // Collect latest 1–2 user turns for clickable `上一轮` / `当前轮` header nav (matching React)
    let user_turns: Vec<&str> = app
        .transcript_blocks
        .iter()
        .filter_map(|b| match b {
            TranscriptBlock::User {
                text,
                interjection: false,
                ..
            } if !text.trim().is_empty() => Some(text.as_str()),
            _ => None,
        })
        .collect();
    let recent_start = user_turns.len().saturating_sub(2);
    let recent_turns = &user_turns[recent_start..];
    let title_max_units = ((app.center_content_width() * 0.44 - 72.0) / 7.2).clamp(12.0, 34.0) as usize;

    let left_area: Element<'a, Message> = if recent_turns.is_empty() {
        let raw_title = active_task
            .and_then(|t| t.title.as_deref())
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                active_task
                    .map(|t| t.prompt.as_str())
                    .filter(|s| !s.trim().is_empty())
            })
            .unwrap_or("当前对话");
        let stripped = crate::kernel::strip_studio_view_context(raw_title);
        let display = format!(
            "{parent_prefix}{}",
            truncate_single_line(&turn_title(&stripped), title_max_units)
        );
        row![
            ui_icon(UiIcon::Doc, 15.0, ink3),
            text(display)
                .size(13.0)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        ]
        .spacing(8)
        .align_y(Alignment::Center)
        .width(Length::Fill)
        .into()
    } else {
        let mut tlist = column![].spacing(2).width(Length::Fill);
        let len = recent_turns.len();
        for (idx, body) in recent_turns.iter().enumerate() {
            let is_latest = idx + 1 == len;
            let tag = if is_latest { "当前轮" } else { "上一轮" };
            let snippet = truncate_single_line(&turn_title(body), title_max_units);
            tlist = tlist.push(
                button(
                    row![
                        text(tag)
                            .size(10.5)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                        text(snippet)
                            .size(12.0)
                            .font(if is_latest { semibold_font() } else { ui_font() })
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(if is_latest { ink1 } else { ink2 }),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                )
                .padding([1, 4])
                .style(flat_button(
                    Color::TRANSPARENT,
                    p.bg_tint_solid,
                    ink1,
                    6.0.into(),
                ))
                .on_press(Message::SelectChatSubView(ChatSubView::Transcript)),
            );
        }
        row![ui_icon(UiIcon::Doc, 15.0, ink2), tlist]
            .spacing(8)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .into()
    };

    // Center Segmented Pill Tabs (`对话` | `流程图`)
    let seg_tab = |target: ChatSubView, label: &'static str| {
        let active = app.chat_sub_view == target;
        button(
            text(label)
                .size(12.0)
                .font(if active { semibold_font() } else { ui_font() })
                .shaping(text::Shaping::Advanced)
                .color(if active { ink1 } else { ink3 }),
        )
        .padding([4, 13])
        .style(flat_button(
            if active { p.bg_paper } else { Color::TRANSPARENT },
            if active { p.bg_paper } else { p.bg_tint_hover },
            ink1,
            7.0.into(),
        ))
        .on_press(Message::SelectChatSubView(target))
    };

    let center_tabs = container(
        row![
            seg_tab(ChatSubView::Transcript, "对话"),
            seg_tab(ChatSubView::Flow, "流程图"),
        ]
        .spacing(2),
    )
    .padding(3)
    .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into()));

    // Right Utils: History Search (Ctrl+F) + Duration Badge + Right Inspector Toggle
    let mut right_utils = row![].spacing(7).align_y(Alignment::Center);

    let history_btn = header_tip(
        button(
            container(ui_icon(UiIcon::Search, 15.0, ink2))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
        )
        .width(Length::Fixed(28.0))
        .height(Length::Fixed(28.0))
        .padding(0)
        .style(flat_button(
            Color::TRANSPARENT,
            p.bg_tint_solid,
            ink1,
            8.0.into(),
        ))
        .on_press(Message::OpenModal(ModalKind::History)),
        "查找聊天记录与素材 (Ctrl+F)",
        p,
    );
    right_utils = right_utils.push(history_btn);

    // Real current-turn status & duration badge computed from task status + events
    let is_running = app.is_active_running();
    let active_status = app
        .active_task()
        .map(|t| t.status.as_str())
        .unwrap_or("");
    let turn_start_t = app.events.turn_start_time;
    let last_t = app.events.last_time;
    let end_t = if is_running && app.client.is_some() {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        Some(last_t.map_or(now_ms, |t| t.max(now_ms)))
    } else {
        last_t
    };
    let delta_ms = match (turn_start_t, end_t) {
        (Some(t0), Some(t1)) if t1 > t0 => t1 - t0,
        _ => 0,
    };
    let is_interrupted = !is_running && active_status == "interrupted";
    let is_failed = !is_running && matches!(active_status, "failed" | "error");
    let is_cancelled = !is_running && active_status == "cancelled";
    if is_running || is_interrupted || is_failed || is_cancelled || delta_ms >= 1000 {
        let dur = format_turn_duration(delta_ms);
        let (label, dot_color, text_color, bg_color) = if is_running {
            (
                format!("进行中 {dur}"),
                Some(brand),
                brand_deep,
                p.brand_soft,
            )
        } else if is_interrupted {
            (
                if delta_ms >= 1000 {
                    format!("已中断 · {dur}")
                } else {
                    "已中断".to_owned()
                },
                Some(rgba(p.ochre)),
                rgba(p.ochre),
                p.ochre_soft,
            )
        } else if is_failed {
            (
                if delta_ms >= 1000 {
                    format!("已失败 · {dur}")
                } else {
                    "已失败".to_owned()
                },
                Some(rgba(p.coral)),
                rgba(p.coral),
                p.coral_soft,
            )
        } else if is_cancelled {
            (
                if delta_ms >= 1000 {
                    format!("已取消 · {dur}")
                } else {
                    "已取消".to_owned()
                },
                None,
                ink2,
                p.bg_tint_solid,
            )
        } else {
            (format!("耗时 {dur}"), None, brand_deep, p.brand_soft)
        };
        let mut dur_row = row![].spacing(5).align_y(Alignment::Center);
        if let Some(dot) = dot_color {
            dur_row = dur_row.push(leaf_dot(6.0, dot));
        }
        dur_row = dur_row.push(
            text(label)
                .size(11.5)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(text_color),
        );
        right_utils = right_utils.push(
            container(dur_row)
                .padding([4, 10])
                .style(move |_| flat_surface(bg_color, 999.0.into())),
        );
    }

    if app.can_observe_active_task() {
        let obs_on = app.observer_enabled_for_active();
        let has_suggestion = app
            .observer
            .state
            .as_ref()
            .and_then(|s| {
                s.link.latest_suggestion.as_ref().map(|sug| {
                    !s.link
                        .dismissed_suggestion_ids
                        .iter()
                        .any(|id| id == &sug.id)
                })
            })
            .unwrap_or(false);
        let track_bg = if obs_on { brand } else { p.bg_tint_hover };
        let knob = container(space())
            .width(Length::Fixed(12.0))
            .height(Length::Fixed(12.0))
            .style(move |_| flat_surface(Color::WHITE, 999.0.into()));
        let switch_track = container(knob)
            .width(Length::Fixed(28.0))
            .height(Length::Fixed(16.0))
            .padding(2)
            .align_x(if obs_on {
                Alignment::End
            } else {
                Alignment::Start
            })
            .align_y(Alignment::Center)
            .style(move |_| flat_surface(track_bg, 999.0.into()));

        let mut sw_row = row![
            text("观察者")
                .size(11.5)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if obs_on { brand_deep } else { ink2 }),
            switch_track,
        ]
        .spacing(5)
        .align_y(Alignment::Center);

        if obs_on && has_suggestion {
            sw_row = sw_row.push(leaf_dot(6.0, rgba(p.ochre)));
        }

        let obs_toggle = header_tip(
            button(sw_row)
                .padding([4, 9])
                .style(flat_button(
                    if obs_on { p.brand_soft } else { p.bg_tint_solid },
                    p.bg_tint_hover,
                    if obs_on { brand_deep } else { ink2 },
                    999.0.into(),
                ))
                .on_press(Message::ObserverToggleSessionEnabled),
            if obs_on {
                "当前会话观察者已开启（点击关闭并移除右侧观察者 Tab）"
            } else {
                "开启当前会话的蓝图观察者（打开观察者侧边栏并在右侧保留小 Tab）"
            },
            p,
        );
        right_utils = right_utils.push(obs_toggle);
    }

    let panel_btn = header_tip(
        button(
            container(ui_icon(
                UiIcon::RightPanel,
                15.0,
                if app.right_open { brand } else { ink2 },
            ))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
        )
        .width(Length::Fixed(28.0))
        .height(Length::Fixed(28.0))
        .padding(0)
        .style(flat_button(
            if app.right_open {
                p.brand_soft
            } else {
                Color::TRANSPARENT
            },
            p.bg_tint_solid,
            ink1,
            8.0.into(),
        ))
        .on_press(Message::ToggleRightPanel),
        if app.right_open {
            "隐藏右侧检查器"
        } else {
            "显示右侧检查器"
        },
        p,
    );
    if !app.editor_overview {
        right_utils = right_utils.push(panel_btn);
    }

    let left_slot = container(left_area)
        .width(Length::Fill)
        .align_x(Alignment::Start)
        .clip(true);
    let right_slot = container(right_utils)
        .width(Length::Shrink)
        .align_x(Alignment::End);

    container(
        row![left_slot, center_tabs, right_slot]
            .spacing(12)
            .align_y(Alignment::Center)
            .width(Length::Fill),
    )
    .height(Length::Fixed(52.0))
    .width(Length::Fill)
    .padding(Padding::from([0, 16]))
    .align_y(Alignment::Center)
    .into()
}

enum TranscriptRow<'a> {
    Process { key: i64, items: &'a [TranscriptBlock], live: bool },
    Detail { block: &'a TranscriptBlock, show_body: bool },
    Body(&'a TranscriptBlock),
    Evidence(&'a TranscriptBlock),
}


#[cfg(test)]
mod process_tests {
    use super::*;

    fn thought(seq: i64, reasoning: &str, text: &str) -> TranscriptBlock {
        TranscriptBlock::Assistant { seq, turn: 1, text: text.into(), reasoning: reasoning.into(), streaming: true, tool_progress: None, question: None }
    }

    fn tool(seq: i64, path: &str, status: &str) -> TranscriptBlock {
        let args = serde_json::json!({"path": path});
        let meta = crate::tool_format::classify_tool("io.read", &args, &serde_json::Value::Null, status, None);
        TranscriptBlock::Tool {
            seq, call_id: format!("call-{seq}"), name: "io.read".into(), meta, status: status.into(),
            full_args: args.to_string().into(), full_result: Default::default(),
            detail_seq: None, result_preview: String::new(),
        }
    }

    #[test]
    fn folded_tool_summary_keeps_the_end_of_a_long_path() {
        let path = format!("desktop-iced/{}/final_marker.rs", "nested/".repeat(24));
        let summary = process_summary(&[tool(1, &path, "running")], true).0;
        assert!(summary.ends_with(&path), "{summary}");
    }

    #[test]
    fn folded_row_tracks_current_tool_or_reasoning_and_keeps_answer_visible() {
        let mut blocks = vec![thought(1, "Earlier thought", ""), tool(2, "a.rs", "done"), tool(3, "latest.rs", "running")];
        assert!(process_summary(&blocks, true).0.contains("latest.rs"));
        blocks.push(thought(4, "First line\nCurrent thought", ""));
        assert_eq!(process_summary(&blocks, true), ("Current thought".into(), true));
        blocks.push(thought(5, "Final thought", "The final answer"));

        let collapsed = transcript_rows(&blocks, &Default::default(), false);
        assert!(matches!(collapsed[0], TranscriptRow::Process { key: 1, .. }));
        assert!(matches!(collapsed.last(), Some(TranscriptRow::Body(TranscriptBlock::Assistant { seq: 5, .. }))));
        assert_eq!(collapsed.len(), 4); // Header, two independent evidence slots, answer.
        let expanded = transcript_rows(&blocks, &[1].into(), false);
        assert!(expanded.iter().any(|row| matches!(row, TranscriptRow::Detail {
            block: TranscriptBlock::Assistant { seq: 5, .. }, show_body: false,
        })));
        assert_eq!(expanded.len(), collapsed.len() + blocks.len());
    }

    #[test]
    fn intermediate_assistant_text_stays_visible_between_tool_runs() {
        let blocks = vec![
            thought(1, "", "我先确认模块入口"),
            tool(2, "a.rs", "done"),
            tool(3, "b.rs", "done"),
            thought(4, "", "已定位完成，开始修改"),
            tool(5, "c.rs", "running"),
        ];
        let rows = transcript_rows(&blocks, &Default::default(), true);
        // Opening progress message is visible directly as a Body row
        assert!(matches!(rows[0], TranscriptRow::Body(TranscriptBlock::Assistant { seq: 1, .. })));
        // Mid-turn progress message is ALSO visible as a Body row after the first folded tool group
        assert!(rows.iter().any(|r| matches!(r, TranscriptRow::Body(TranscriptBlock::Assistant { seq: 4, .. }))));
        // Final running tool chunk stays live
        assert!(rows.iter().any(|r| matches!(r, TranscriptRow::Process { key: 5, live: true, .. })));
    }

    #[test]
    fn live_tool_progress_shows_even_when_assistant_has_opening_text_and_new_turn_clears_stale_plan() {
        use crate::kernel::{AgentEventItem, extract_latest_plan};
        let streaming_with_text = TranscriptBlock::Assistant {
            seq: 1,
            turn: 2,
            text: "我会把 Excel 界面改成中文".into(),
            reasoning: String::new(),
            streaming: true,
            tool_progress: Some("正在编写执行脚本… (12.4 KB)".into()),
            question: None,
        };
        assert_eq!(
            process_summary(&[streaming_with_text], true),
            ("正在编写执行脚本… (12.4 KB)".into(), true)
        );
        let events = vec![
            AgentEventItem {
                seq: 1,
                time: 0,
                event_type: "plan/updated".into(),
                data: serde_json::json!({"steps":[{"id":"a","title":"旧任务","status":"done"}]}),
            },
            AgentEventItem {
                seq: 2,
                time: 1,
                event_type: "turn/start".into(),
                data: serde_json::json!({"turn": 2}),
            },
        ];
        assert!(extract_latest_plan(&events).is_empty());
        assert_eq!(extract_latest_plan(&events[..1]).len(), 1);
    }
}
