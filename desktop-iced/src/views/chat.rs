use crate::icons::{
    UiIcon, brand_mark, chevron_icon, material_file_icon, plan_check_icon, ui_icon,
};
use crate::kernel::{
    FileOpenKind, classify_file_open_kind, resolve_preview_image_path, workspace_basename,
};
use crate::markdown_view::render_markdown;
use crate::state::*;
use crate::text_cache::MacTextCache;
use crate::theme::*;
use crate::views::{bold_font, leaf_primary_btn, mono_font, semibold_font, status_color, ui_font};
use crate::widgets::{context_ring, leaf_dot, plan_progress_ring};
use cosmic_text::Weight as CosmicWeight;
use iced::keyboard::{Key, key::Named};
use iced::widget::{
    Id, button, column, container, image, mouse_area, row, space, stack, svg, text, text_editor,
    tooltip,
};
use iced::{Alignment, Background, Border, Color, ContentFit, Element, Length, Padding};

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
    if app.hero_mode || app.active_task_id.is_none() {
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
        .map(|s| format!("{} / ", truncate_single_line(s, 16)))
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
        let display = format!("{parent_prefix}{}", truncate_single_line(raw_title, title_max_units));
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
            let snippet = truncate_single_line(body, title_max_units);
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

    // Real current-turn duration badge computed from task events
    let is_running = app.is_active_running();
    let turn_start_t = app
        .events
        .iter()
        .rev()
        .find(|e| e.event_type == "turn/start" || e.event_type == "user/message")
        .map(|e| e.time)
        .or_else(|| app.events.first().map(|e| e.time));
    let last_t = app.events.last().map(|e| e.time);
    if let (Some(t0), Some(t1)) = (turn_start_t, last_t) {
        let delta_ms = if t1 > t0 { t1 - t0 } else { 0 };
        if is_running || delta_ms >= 1000 {
            let label = if is_running {
                format!("进行中 {}", format_turn_duration(delta_ms))
            } else {
                format!("耗时 {}", format_turn_duration(delta_ms))
            };
            let mut dur_row = row![].spacing(5).align_y(Alignment::Center);
            if is_running {
                dur_row = dur_row.push(leaf_dot(6.0, brand));
            }
            dur_row = dur_row.push(
                text(label)
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            );
            right_utils = right_utils.push(
                container(dur_row)
                    .padding([4, 10])
                    .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
            );
        }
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
    right_utils = right_utils.push(panel_btn);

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

fn view_conversation<'a>(
    app: &'a AppRuntime,
    p: Palette,
    cache: &MacTextCache,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let coral = rgba(p.coral);
    let content_w = app.center_content_width();
    let active_task = app.active_task();

    let top_header = view_conversation_header(app, p);

    // FlowView shares the exact same 48px `CodexHeader` (matching React `AgentPage.tsx`)
    if app.chat_sub_view == ChatSubView::Flow {
        return column![
            top_header,
            crate::views::right_panel::view_flow_canvas(app, p),
        ]
        .width(Length::Fill)
        .height(Length::Fill)
        .into();
    }

    // Read-only selection mode (kept accessible via shortcut if needed, no noisy header button)
    if app.select_mode {
        let editor = text_editor(&app.select_editor)
            .on_action(Message::SelectEditorAction)
            .height(Length::Fill)
            .font(ui_font())
            .size(14.5)
            .padding(18)
            .style(move |_theme, _status| text_editor::Style {
                background: Background::Color(p.bg_tint_solid),
                border: Border {
                    color: Color::TRANSPARENT,
                    width: 0.0,
                    radius: 20.0.into(),
                },
                placeholder: ink3,
                value: ink1,
                selection: p.brand_soft,
            });

        let centered_select_body = container(
            column![editor]
                .width(Length::Fixed(content_w))
                .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center);
        let centered_composer = container(
            container(view_composer(app, p, "输入指令，@ 引用源码 / 唤醒技能…"))
                .width(Length::Fixed(content_w)),
        )
        .width(Length::Fill)
        .align_x(Alignment::Center)
        .padding(Padding {
            bottom: 14.0,
            ..Padding::ZERO
        });

        return column![top_header, centered_select_body, centered_composer]
            .spacing(10)
            .width(Length::Fill)
            .height(Length::Fill)
            .into();
    }

    let mut stream = column![]
        .spacing(18)
        .width(Length::Fixed(content_w))
        .padding(Padding {
            top: 6.0,
            right: 4.0,
            bottom: 14.0,
            left: 0.0,
        });

    if app.loading_task {
        stream = stream.push(
            text("正在加载会话事件…")
                .size(13.5)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        );
    }

    let total = app.transcript_blocks.len();
    let start_idx = total.saturating_sub(app.visible_limit);
    if start_idx > 0 {
        stream = stream.push(
            container(
                text(format!("··· 上滑自动加载更早的 {start_idx} 条消息 ···"))
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(rgba(p.ink_4)),
            )
            .width(Length::Fill)
            .align_x(Alignment::Center)
            .padding(Padding::from([4, 0])),
        );
    }

    for blk in &app.transcript_blocks[start_idx..] {
        match blk {
            TranscriptBlock::User {
                turn,
                text: body,
                studio_badge,
                attachments,
                interjection,
                ..
            } => {
                let bubble_max_w = (content_w * 0.78).max(260.0);
                let bubble_text_w = (bubble_max_w - 36.0).max(220.0);
                let mut stack_col = column![].spacing(6).align_x(Alignment::End);

                // AttachmentCards cleanly stacked above user bubble:
                // - Images render as clickable 56x56 thumbnail blocks (click -> Lightbox zoom)
                // - PPT / Excel / Word / PDF / code files render as Material-icon + filename blocks
                if !attachments.is_empty() {
                    let ws_opt = app.active_workspace();
                    let ws_ref = (!ws_opt.is_empty()).then_some(ws_opt.as_str());
                    let ring_border = app.tone.ring_track();
                    let user_img_gallery: Vec<LightboxItem> = attachments
                        .iter()
                        .filter_map(|a| {
                            if a.is_image
                                || matches!(
                                    classify_file_open_kind(&a.name),
                                    FileOpenKind::Image { .. }
                                )
                            {
                                resolve_preview_image_path(ws_ref, &a.name).map(|abs| LightboxItem {
                                    title: workspace_basename(&a.name),
                                    subtitle: "消息附件图片".into(),
                                    path: abs,
                                    task_id: app.active_task_id.clone(),
                                })
                            } else {
                                None
                            }
                        })
                        .collect();

                    let mut arow = row![].spacing(8).align_y(Alignment::Center);
                    for a in attachments {
                        let display_name = workspace_basename(&a.name);
                        let is_img_kind = a.is_image
                            || matches!(
                                classify_file_open_kind(&a.name),
                                FileOpenKind::Image { .. }
                            );
                        let card: Element<'a, Message> = if is_img_kind {
                            let is_svg = matches!(
                                classify_file_open_kind(&a.name),
                                FileOpenKind::Image { is_svg: true }
                            );
                            let abs = resolve_preview_image_path(ws_ref, &a.name);
                            let thumb: Element<'a, Message> = match &abs {
                                Some(pbuf) if is_svg => svg(svg::Handle::from_path(pbuf))
                                    .width(Length::Fixed(48.0))
                                    .height(Length::Fixed(48.0))
                                    .content_fit(ContentFit::Contain)
                                    .into(),
                                Some(pbuf) => image(image::Handle::from_path(pbuf))
                                    .width(Length::Fixed(52.0))
                                    .height(Length::Fixed(52.0))
                                    .content_fit(ContentFit::Contain)
                                    .into(),
                                None => material_file_icon(&a.name, 26.0),
                            };
                            let lb_idx = abs
                                .as_ref()
                                .and_then(|pbuf| {
                                    user_img_gallery.iter().position(|g| &g.path == pbuf)
                                })
                                .unwrap_or(0);
                            let mut btn = button(
                                container(thumb)
                                    .width(Length::Fixed(56.0))
                                    .height(Length::Fixed(56.0))
                                    .align_x(Alignment::Center)
                                    .align_y(Alignment::Center),
                            )
                            .padding(0)
                            .style(move |_theme, status| {
                                let bg = match status {
                                    button::Status::Hovered | button::Status::Pressed => {
                                        p.bg_tint_hover
                                    }
                                    _ => p.bg_paper,
                                };
                                button::Style {
                                    background: Some(Background::Color(bg)),
                                    text_color: ink1,
                                    border: Border {
                                        color: ring_border,
                                        width: 1.0,
                                        radius: 10.0.into(),
                                    },
                                    ..button::Style::default()
                                }
                            });
                            if !user_img_gallery.is_empty() {
                                btn = btn.on_press(Message::OpenLightbox {
                                    items: user_img_gallery.clone(),
                                    index: lb_idx,
                                });
                            }
                            composer_tip(btn, format!("点击放大查看 · {display_name}"), p)
                        } else {
                            let type_label = attachment_type_label(&a.name);
                            let short_name = truncate_single_line(&display_name, 22);
                            let card_btn = button(
                                row![
                                    material_file_icon(&a.name, 24.0),
                                    column![
                                        text(short_name)
                                            .size(11.5)
                                            .font(semibold_font())
                                            .wrapping(text::Wrapping::None)
                                            .shaping(text::Shaping::Advanced)
                                            .color(ink1),
                                        text(type_label)
                                            .size(10.0)
                                            .shaping(text::Shaping::Advanced)
                                            .color(ink3),
                                    ]
                                    .spacing(1),
                                ]
                                .spacing(8)
                                .align_y(Alignment::Center),
                            )
                            .padding([6, 11])
                            .style(move |_theme, status| {
                                let bg = match status {
                                    button::Status::Hovered | button::Status::Pressed => {
                                        p.bg_tint_hover
                                    }
                                    _ => p.bg_paper,
                                };
                                button::Style {
                                    background: Some(Background::Color(bg)),
                                    text_color: ink1,
                                    border: Border {
                                        color: ring_border,
                                        width: 1.0,
                                        radius: 10.0.into(),
                                    },
                                    ..button::Style::default()
                                }
                            })
                            .on_press(Message::PreviewFileAt {
                                path: a.name.clone(),
                                lines: None,
                            });
                            composer_tip(card_btn, format!("点击预览 · {display_name}"), p)
                        };
                        arow = arow.push(card);
                    }
                    stack_col = stack_col.push(paper_scroll_x(arow, p));
                }

                let mut ucol = column![].spacing(6);
                if *interjection {
                    ucol = ucol.push(
                        text("插话指令")
                            .size(10.5)
                            .font(bold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand),
                    );
                }
                if let Some(badge) = studio_badge {
                    ucol = ucol.push(
                        container(
                            row![
                                leaf_dot(6.0, brand),
                                text(badge.clone())
                                    .size(11.0)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(rgba(p.brand_deep)),
                                text("视图上下文")
                                    .size(10.0)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink3),
                            ]
                            .spacing(6)
                            .align_y(Alignment::Center),
                        )
                        .padding([3, 8])
                        .style(move |_| flat_surface(p.brand_soft, capsule_cut_radius())),
                    );
                }
                if !body.trim().is_empty() {
                    ucol = ucol.push(cache.render_selectable_text(
                        body,
                        14.0,
                        23.0,
                        bubble_text_w,
                        p.ink_1,
                        CosmicWeight::MEDIUM,
                        false,
                    ));
                }

                let has_body = !body.trim().is_empty();
                let mut user_actions = row![].spacing(8).align_y(Alignment::Center);
                if has_body {
                    user_actions = user_actions.push(
                        button(
                            row![
                                ui_icon(UiIcon::Copy, 12.5, ink3),
                                text("复制")
                                    .size(10.5)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink3),
                            ]
                            .spacing(4)
                            .align_y(Alignment::Center),
                        )
                        .padding([2, 6])
                        .style(flat_button(
                            Color::TRANSPARENT,
                            p.bg_tint_solid,
                            ink1,
                            6.0.into(),
                        ))
                        .on_press(Message::CopyToClipboard(
                            body.clone(),
                            "已复制消息内容".into(),
                        )),
                    );
                }
                user_actions = user_actions.push(
                    button(
                        row![
                            ui_icon(UiIcon::Rewind, 12.5, ink3),
                            text("回退")
                                .size(10.5)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        ]
                        .spacing(4)
                        .align_y(Alignment::Center),
                    )
                    .padding([2, 6])
                    .style(flat_button(
                        Color::TRANSPARENT,
                        p.bg_tint_solid,
                        ink1,
                        6.0.into(),
                    ))
                    .on_press(Message::RewindToTurn(*turn)),
                );

                stack_col = stack_col
                    .push(
                        container(ucol)
                            .padding(Padding::from([12, 18]))
                            .max_width(bubble_max_w)
                            .style(move |_| {
                                flat_surface(
                                    if *interjection {
                                        p.ochre_soft
                                    } else {
                                        p.bg_user
                                    },
                                    arch_radius(),
                                )
                            }),
                    )
                    .push(user_actions);

                stream = stream.push(
                    container(stack_col)
                        .width(Length::Fill)
                        .align_x(Alignment::End),
                );
            }
            TranscriptBlock::Assistant {
                seq,
                text: body,
                reasoning,
                streaming,
                ..
            } => {
                let mut acol = column![].spacing(10);
                if !reasoning.trim().is_empty() {
                    let open = app.expanded_reasoning.contains(seq);
                    acol = acol.push(
                        button(
                            row![
                                leaf_dot(6.5, if *streaming { brand } else { ink3 }),
                                text(if *streaming {
                                    "正在深度思考…"
                                } else {
                                    "思考过程"
                                })
                                .size(12.0)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink2),
                                chevron_icon(open, app.tone.is_dark()),
                            ]
                            .spacing(7)
                            .align_y(Alignment::Center),
                        )
                        .padding([2, 0])
                        .style(ghost_button(ink3, ink1))
                        .on_press(Message::ToggleReasoningExpand(*seq)),
                    );
                    if open {
                        acol = acol.push(
                            container(cache.render_selectable_text(
                                reasoning,
                                12.5,
                                20.5,
                                (content_w - 36.0).max(220.0),
                                p.ink_2,
                                CosmicWeight::NORMAL,
                                false,
                            ))
                            .padding(Padding::from([10, 14]))
                            .style(move |_| flat_surface(p.bg_tint_solid, 14.0.into())),
                        );
                    }
                }

                if !body.trim().is_empty() {
                    acol = acol.push(render_markdown(
                        body,
                        (content_w - 8.0).max(240.0),
                        p,
                        cache,
                        |code| Message::CopyToClipboard(code, "已复制代码块".into()),
                        Message::OpenLink,
                    ));
                    acol = acol.push(
                        row![
                            button(
                                row![
                                    ui_icon(UiIcon::Copy, 12.5, ink3),
                                    text("复制")
                                        .size(10.5)
                                        .shaping(text::Shaping::Advanced)
                                        .color(ink3),
                                ]
                                .spacing(4)
                                .align_y(Alignment::Center),
                            )
                            .padding([3, 7])
                            .style(flat_button(
                                Color::TRANSPARENT,
                                p.bg_tint_solid,
                                ink1,
                                6.0.into(),
                            ))
                            .on_press(Message::CopyToClipboard(
                                body.clone(),
                                "已复制助手回复".into(),
                            )),
                            text(if *streaming { "● 输出中…" } else { "" })
                                .size(11.0)
                                .shaping(text::Shaping::Advanced)
                                .color(brand),
                        ]
                        .spacing(10)
                        .align_y(Alignment::Center),
                    );
                }
                stream = stream.push(acol);
            }
            TranscriptBlock::Tool {
                seq,
                call_id,
                name,
                meta,
                status,
                args_val,
                result_val,
                full_args,
                full_result,
                ..
            } => {
                let open = app.expanded_tools.contains(seq);
                stream = stream.push(crate::tool_format::view_tool_block(
                    *seq,
                    name,
                    meta,
                    status,
                    args_val,
                    result_val,
                    full_args,
                    full_result,
                    open,
                    &app.toggled_json_paths,
                    content_w,
                    p,
                    app.tone.is_dark(),
                ));

                // G09 · VisualEvidenceStrip rendered outside the collapsible tool detail
                if !call_id.is_empty() {
                    let matched: Vec<&crate::kernel::VisualEvidenceItem> = app
                        .cached_visuals
                        .iter()
                        .filter(|v| v.call_id.as_deref() == Some(call_id.as_str()))
                        .collect();
                    if !matched.is_empty() {
                        stream = stream.push(view_visual_evidence_strip(
                            app,
                            &matched,
                            content_w,
                            p,
                        ));
                    }
                }
            }
            TranscriptBlock::Subagent {
                task_id,
                title,
                status,
                summary,
                ..
            } => {
                let mut r = row![
                    leaf_dot(8.0, status_color(status, p)),
                    column![
                        text(format!("子代理 · {title}"))
                            .size(13.0)
                            .font(bold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                        text(summary.clone())
                            .size(12.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink2),
                    ]
                    .spacing(3),
                    space::horizontal(),
                ]
                .spacing(10)
                .align_y(Alignment::Center);
                if !task_id.is_empty() {
                    r = r.push(
                        button(
                            text("查看子会话 →")
                                .size(11.5)
                                .font(bold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(rgba(p.brand_deep)),
                        )
                        .padding([5, 12])
                        .style(flat_button(
                            p.brand_soft,
                            p.bg_tint_hover,
                            rgba(p.brand_deep),
                            leaf_dual_radius(),
                        ))
                        .on_press(Message::SelectTask(task_id.clone())),
                    );
                }
                stream = stream.push(
                    container(r)
                        .padding(Padding::from([12, 16]))
                        .width(Length::Fixed(content_w))
                        .style(move |_| flat_surface(p.bg_tint_solid, 18.0.into())),
                );
            }
            TranscriptBlock::ObserverCard {
                title,
                reason,
                severity,
                ..
            } => {
                let bg = if severity == "warn" || severity == "high" {
                    p.coral_soft
                } else {
                    p.ochre_soft
                };
                stream = stream.push(
                    container(
                        column![
                            text(format!("◈ 蓝图观察者 · {title}"))
                                .size(12.5)
                                .font(bold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                            text(reason.clone())
                                .size(12.5)
                                .shaping(text::Shaping::Advanced)
                                .color(ink2),
                        ]
                        .spacing(4),
                    )
                    .padding(Padding::from([12, 16]))
                    .width(Length::Fixed(content_w))
                    .style(move |_| flat_surface(bg, 16.0.into())),
                );
            }
            TranscriptBlock::TurnError {
                message,
                interrupted,
                ..
            } => {
                let bg = if *interrupted {
                    p.ochre_soft
                } else {
                    p.coral_soft
                };
                stream = stream.push(
                    container(
                        text(message.clone())
                            .size(12.5)
                            .shaping(text::Shaping::Advanced)
                            .color(if *interrupted { ink1 } else { coral }),
                    )
                    .padding(Padding::from([10, 14]))
                    .width(Length::Fixed(content_w))
                    .style(move |_| flat_surface(bg, 14.0.into())),
                );
            }
        }
    }

    // T11 · Inline Pure-Paper ChangesCard (matching React `ChangesCard.tsx`)
    if active_task.is_some_and(|task| crate::kernel::show_finished_task_changes(&task.status))
        && let Some(latest_turn) = app.cached_changes.last()
    {
        let added: usize = latest_turn.files.iter().filter(|f| !f.reverted).map(|f| f.added).sum();
        let deleted: usize = latest_turn.files.iter().filter(|f| !f.reverted).map(|f| f.deleted).sum();
        let action = if latest_turn.files.iter().all(|f| f.reverted) { "已撤销" } else { "已编辑" };
        let first_path = latest_turn
            .files
            .first()
            .map(|f| f.path.clone())
            .unwrap_or_default();
        let turn_num = latest_turn.turn;
        let tid = app.active_task_id.clone().unwrap_or_default();
        let header = row![
            container(ui_icon(UiIcon::Doc, 14.5, rgba(p.brand_deep)))
                .width(Length::Fixed(28.0))
                .height(Length::Fixed(28.0))
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .style(move |_| flat_surface(p.brand_soft, leaf_stamp_radius())),
            column![
                text(format!("{action} {} 个文件", latest_turn.files.len()))
                    .size(12.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                row![
                    text(format!("+{added}"))
                        .size(11.0)
                        .font(mono_font())
                        .color(brand),
                    text(format!("-{deleted}"))
                        .size(11.0)
                        .font(mono_font())
                        .color(coral),
                ]
                .spacing(6),
            ]
            .spacing(1),
            space::horizontal(),
            button(
                row![
                    text("撤销")
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(if latest_turn.undo_available { coral } else { ink3 }),
                    ui_icon(UiIcon::Rewind, 11.5, if latest_turn.undo_available { coral } else { ink3 }),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .padding([5, 10])
            .style(flat_button(
                Color::TRANSPARENT,
                p.bg_tint_hover,
                coral,
                capsule_cut_radius(),
            ))
            .on_press_maybe(latest_turn.undo_available.then(|| Message::RequestConfirm(ConfirmDialogState {
                title: format!("撤销第 {turn_num} 轮文件改动？"),
                body: "将恢复该轮记录的文件改动。".into(),
                confirm_label: "确认撤销".into(),
                action: ConfirmAction::UndoTurnChanges(tid, turn_num),
            }))),
            button(
                text("查看变更")
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            )
            .padding([5, 12])
            .style(flat_button(
                p.bg_paper,
                p.bg_tint_hover,
                ink1,
                capsule_cut_radius(),
            ))
            .on_press(Message::SelectDiffFile(turn_num, first_path)),
        ]
        .spacing(10)
        .align_y(Alignment::Center);

        let mut flist = column![].spacing(4);
        for f in latest_turn.files.iter().take(5) {
            let stat_width = (f.added.to_string().len() + f.deleted.to_string().len()) as f32 * 7.0;
            let max_units = ((content_w - 172.0 - stat_width) / 7.5).max(6.0) as usize;
            let tail = edited_path_label(&f.path, max_units);
            let clipped = tail.len() != f.path.len();
            let label = if clipped { format!("…{tail}") } else { tail.to_owned() };
            let dark = app.tone.is_dark();
            let path_text = text(label)
                .size(11.5)
                .font(mono_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink1)
                .width(Length::Fill);
            let path_row: Element<'_, Message> = tooltip(
                path_text,
                container(
                    text(f.path.clone())
                        .size(11.5)
                        .font(mono_font())
                        .wrapping(text::Wrapping::WordOrGlyph)
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                )
                .padding([8, 12])
                .max_width(content_w.min(520.0))
                .style(move |_| floating_picker_style(p, dark)),
                tooltip::Position::Top,
            )
            .gap(6)
            .into();
            let open_lbl = match classify_file_open_kind(&f.path) {
                FileOpenKind::Plugin { .. } => "插件打开",
                FileOpenKind::Image { .. } => "看图",
                FileOpenKind::Code { .. } => "编辑",
            };
            flist = flist.push(
                row![
                    button(
                        row![
                            material_file_icon(&f.path, 16.0),
                            path_row,
                            text(format!("+{}", f.added))
                                .size(11.0)
                                .font(mono_font())
                                .color(brand),
                            text(format!("-{}", f.deleted))
                                .size(11.0)
                                .font(mono_font())
                                .color(coral),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .width(Length::Fill),
                    )
                    .width(Length::Fill)
                    .padding([5, 8])
                    .style(flat_button(
                        Color::TRANSPARENT,
                        p.bg_tint_hover,
                        ink1,
                        8.0.into(),
                    ))
                    .on_press(Message::SelectDiffFile(turn_num, f.path.clone())),
                    button(
                        text(open_lbl)
                            .size(11.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink2),
                    )
                    .padding([4, 8])
                    .style(flat_button(
                        p.bg_paper,
                        p.bg_tint_hover,
                        ink1,
                        6.0.into(),
                    ))
                    .on_press(Message::PreviewFile(f.path.clone())),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        }

        stream = stream.push(
            container(column![header, flist].spacing(10))
                .padding(Padding::from([12, 14]))
                .width(Length::Fixed(content_w))
                .style(move |_| flat_surface(p.bg_tint_solid, 18.0.into())),
        );
    }

    // T11 · Inline NoteProposals (AGENTS.md suggestions)
    for note in &app.cached_notes {
        if app.dismissed_notes.contains(&note.call_id) {
            continue;
        }
        stream = stream.push(
            container(
                column![
                    row![
                        container(ui_icon(UiIcon::Doc, 13.5, rgba(p.brand_deep)))
                            .width(Length::Fixed(24.0))
                            .height(Length::Fixed(24.0))
                            .align_x(Alignment::Center)
                            .align_y(Alignment::Center)
                            .style(move |_| flat_surface(p.brand_soft, leaf_stamp_radius())),
                        text("提议写入项目规则 (AGENTS.md)")
                            .size(12.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(rgba(p.brand_deep)),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                    text(note.note.clone())
                        .size(13.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    row![
                        leaf_primary_btn(
                            "采纳写入",
                            p,
                            Message::AcceptNoteProposal(note.call_id.clone(), note.note.clone()),
                        ),
                        button(
                            text("忽略")
                                .size(12.0)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        )
                        .padding([6, 10])
                        .style(ghost_button(ink3, ink1))
                        .on_press(Message::DismissNoteProposal(note.call_id.clone())),
                    ]
                    .spacing(10),
                ]
                .spacing(9),
            )
            .padding(Padding::from([14, 16]))
            .width(Length::Fixed(content_w))
            .style(move |_| flat_surface(p.brand_mist, 18.0.into())),
        );
    }

    // T11 · Pending ApprovalCards (matching React `ApprovalCards.tsx`)
    for ap in &app.cached_approvals {
        let action_label = approval_tool_label(&ap.tool);
        let mut actions = row![
            leaf_primary_btn(
                "允许这一次",
                p,
                Message::DecideApproval {
                    call_id: ap.call_id.clone(),
                    decision: "once".into(),
                },
            ),
            button(
                text("本会话允许")
                    .size(12.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            )
            .padding([7, 13])
            .style(flat_button(
                p.bg_paper,
                p.bg_tint_hover,
                ink1,
                capsule_cut_radius(),
            ))
            .on_press(Message::DecideApproval {
                call_id: ap.call_id.clone(),
                decision: "session".into(),
            }),
        ]
        .spacing(8)
        .align_y(Alignment::Center);

        if ap.allow_project {
            actions = actions.push(
                button(
                    text("该项目允许")
                        .size(12.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(rgba(p.brand_deep)),
                )
                .padding([7, 13])
                .style(flat_button(
                    p.brand_soft,
                    p.bg_tint_hover,
                    rgba(p.brand_deep),
                    capsule_cut_radius(),
                ))
                .on_press(Message::DecideApproval {
                    call_id: ap.call_id.clone(),
                    decision: "project".into(),
                }),
            );
        }

        actions = actions.push(space::horizontal());
        actions = actions.push(
            button(
                text("拒绝")
                    .size(12.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(coral),
            )
            .padding([6, 12])
            .style(flat_button(
                Color::TRANSPARENT,
                p.bg_paper,
                coral,
                capsule_cut_radius(),
            ))
            .on_press(Message::DecideApproval {
                call_id: ap.call_id.clone(),
                decision: "deny".into(),
            }),
        );

        stream = stream.push(
            container(
                column![
                    row![
                        container(ui_icon(UiIcon::ShieldAsk, 14.5, coral))
                            .width(Length::Fixed(28.0))
                            .height(Length::Fixed(28.0))
                            .align_x(Alignment::Center)
                            .align_y(Alignment::Center)
                            .style(move |_| flat_surface(p.bg_paper, leaf_stamp_radius())),
                        column![
                            text(format!("需要确认 · {action_label}"))
                                .size(13.0)
                                .font(bold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                            text(ap.tool.clone())
                                .size(10.5)
                                .font(mono_font())
                                .color(ink3),
                        ]
                        .spacing(1),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                    container(
                        text(ap.summary.clone())
                            .size(12.5)
                            .font(mono_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                    )
                    .padding(Padding::from([8, 12]))
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 10.0.into())),
                    actions,
                ]
                .spacing(10),
            )
            .padding(Padding::from([14, 16]))
            .width(Length::Fixed(content_w))
            .style(move |_| flat_surface(p.coral_soft, 18.0.into())),
        );
    }

    let centered_stream = container(stream)
        .width(Length::Fill)
        .align_x(Alignment::Center);

    // Bottom seat: PlanProgress (variant="dock") sits directly above Composer (or Subagent read-only bar)
    let mut composer_seat = column![].spacing(8).width(Length::Fill);

    if !app.cached_plan.is_empty() {
        let docked_plan = container(view_plan_progress(
            &app.cached_plan,
            app.plan_expanded,
            app.is_active_running(),
            p,
            app.tone.is_dark(),
            content_w,
        ))
        .width(Length::Fill)
        .align_x(Alignment::Center);
        composer_seat = composer_seat.push(docked_plan);
    }

    let is_subagent = active_task
        .and_then(|t| t.parent_task_id.as_deref())
        .is_some();

    if is_subagent {
        let parent_id = active_task
            .and_then(|t| t.parent_task_id.clone())
            .unwrap_or_default();
        let sub_bar = container(
            row![
                leaf_dot(7.0, brand),
                text("正在查看子代理任务的只读记录")
                    .size(12.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
                space::horizontal(),
                button(
                    text("返回主会话")
                        .size(12.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced),
                )
                .padding([6, 14])
                .style(flat_button(p.brand_soft, p.bg_tint_hover, rgba(p.brand_deep), capsule_cut_radius()))
                .on_press(Message::SelectTask(parent_id)),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        )
        .padding(Padding::from([10, 16]))
        .width(Length::Fixed(content_w))
        .style(move |_| flat_surface(p.bg_tint_solid, arch_radius()));

        composer_seat = composer_seat.push(
            container(sub_bar)
                .width(Length::Fill)
                .align_x(Alignment::Center),
        );
    } else {
        let centered_composer = container(
            container(view_composer(
                app,
                p,
                "输入指令、@ 引用源码或 / 唤醒技能，回车发送…",
            ))
            .width(Length::Fixed(content_w)),
        )
        .width(Length::Fill)
        .align_x(Alignment::Center);
        composer_seat = composer_seat.push(centered_composer);
    }

    let bottom_seat = container(composer_seat)
        .width(Length::Fill)
        .padding(Padding {
            top: 4.0,
            right: 0.0,
            bottom: 14.0,
            left: 0.0,
        });

    let scroll_pane: Element<'a, Message> = paper_scroll(centered_stream, p)
        .id(chat_scroll_id())
        .on_scroll(|vp| Message::ChatScrolled {
            offset_y: vp.absolute_offset().y,
            content_height: vp.content_bounds().height,
            viewport_height: vp.bounds().height,
        })
        .width(Length::Fill)
        .height(Length::Fill)
        .into();

    // T08 · Floating `ScrollToBottom` button when scrolled up away from the newest line.
    // Keep `stack![scroll_pane, jump_slot]` unconditional so `scroll_pane` always stays at
    // `Stack -> Child[0]` and Iced never destroys/resets `scrollable::State` back to y=0!
    let jump_slot: Element<'a, Message> = if app.chat_scrolled_away {
        let jump_btn = tooltip(
            button(
                container(ui_icon(UiIcon::ArrowDown, 15.0, ink1))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
            )
            .width(Length::Fixed(34.0))
            .height(Length::Fixed(34.0))
            .padding(0)
            .style(flat_button(
                p.bg_tint_solid,
                p.bg_tint_hover,
                ink1,
                999.0.into(),
            ))
            .on_press(Message::ScrollChatToBottom),
            container(
                text("回到底部")
                    .size(11.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            )
            .padding([5, 10])
            .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())),
            tooltip::Position::Top,
        )
        .gap(6);

        container(jump_btn)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::Center)
            .align_y(Alignment::End)
            .padding(Padding {
                bottom: 10.0,
                ..Padding::ZERO
            })
            .into()
    } else {
        container(space())
            .width(Length::Fixed(0.0))
            .height(Length::Fixed(0.0))
            .into()
    };

    // Right-edge persistent Blueprint Observer small Tab:
    // Visible ONLY when Observer is switched ON for this session (and not currently showing the Observer tab in right panel).
    // Disappears completely when the top-right Observer toggle switch is turned OFF.
    // Kept as a constant 3rd child inside `stack!` so `scroll_pane` stays at `Child[0]` and never resets scroll.
    let observer_slot: Element<'a, Message> = if app.observer_enabled_for_active()
        && !(app.right_open && app.inspector_tab == InspectorTab::Observer)
    {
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
        let obs_busy = app.observer.loading || app.observer_is_running();
        let dot_color = if obs_busy || has_suggestion {
            rgba(p.ochre)
        } else {
            brand
        };
        let (tab_bg, tab_hover, tab_fg) = if has_suggestion {
            (p.ochre_soft, p.bg_tint_hover, rgba(p.ochre))
        } else {
            (p.brand_soft, p.bg_tint_hover, rgba(p.brand_deep))
        };
        let tab_radius = iced::border::Radius {
            top_left: 12.0,
            top_right: 0.0,
            bottom_right: 0.0,
            bottom_left: 12.0,
        };
        let edge_tab = tooltip(
            button(
                column![
                    leaf_dot(6.5, dot_color),
                    text("观")
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(tab_fg),
                    text("察")
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(tab_fg),
                    text("者")
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(tab_fg),
                ]
                .spacing(2)
                .align_x(Alignment::Center),
            )
            .padding([10, 8])
            .style(flat_button(tab_bg, tab_hover, tab_fg, tab_radius))
            .on_press(Message::ObserverOpenTab),
            container(
                text(if has_suggestion {
                    "打开观察者侧边栏（有待确认建议）"
                } else if obs_busy {
                    "观察者正在巡检当前会话…"
                } else {
                    "展开当前会话的观察者侧边栏"
                })
                .size(11.5)
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            )
            .padding([5, 10])
            .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())),
            tooltip::Position::Left,
        )
        .gap(6);

        container(edge_tab)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::End)
            .align_y(Alignment::Center)
            .into()
    } else {
        container(space())
            .width(Length::Fixed(0.0))
            .height(Length::Fixed(0.0))
            .into()
    };

    let transcript_area: Element<'a, Message> = stack![scroll_pane, jump_slot, observer_slot]
        .width(Length::Fill)
        .height(Length::Fill)
        .into();

    column![top_header, transcript_area, bottom_seat]
        .spacing(0)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}

fn is_step_done(status: &str) -> bool {
    matches!(status, "completed" | "done")
}

fn is_step_running(status: &str) -> bool {
    matches!(status, "in_progress" | "running")
}

fn is_step_blocked(status: &str) -> bool {
    matches!(status, "blocked" | "interrupted" | "failed")
}

fn view_plan_progress<'a>(
    steps: &'a [crate::kernel::PlanStepItem],
    plan_expanded_override: Option<bool>,
    task_running: bool,
    p: Palette,
    is_dark: bool,
    content_w: f32,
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
    let has_blocked = steps
        .iter()
        .any(|s| is_step_blocked(&s.status) || s.substeps.iter().any(|c| is_step_blocked(&c.status)));
    let all_done = total > 0 && done == total && !has_blocked;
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
        .find(|s| is_step_blocked(&s.status))
        .or_else(|| steps.iter().find(|s| is_step_running(&s.status)));

    let ring_accent = if has_blocked { coral } else { brand };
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
            has_blocked,
            ring_track,
            ring_accent,
            check_hex,
            if has_blocked { coral } else { brand_deep },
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
        let blocked = is_step_blocked(&active.status);
        let pill_bg = if blocked {
            p.coral_soft
        } else if task_running {
            p.ochre_soft
        } else {
            p.bg_paper
        };
        let dot_c = if blocked {
            coral
        } else if task_running {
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
                        .color(if blocked { coral } else { ink1 }),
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
        } else if is_step_blocked(&step.status) {
            coral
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
    .on_press(Message::TogglePlanExpand);

    let mut card_col = column![header_btn].spacing(10).width(Length::Fill);

    if expanded {
        let mut list_col = column![].spacing(6).width(Length::Fill);
        let tick_white = if is_dark { "#0c1412" } else { "#ffffff" };

        for (idx, step) in steps.iter().enumerate() {
            let done_s = is_step_done(&step.status);
            let run_s = is_step_running(&step.status);
            let blk_s = is_step_blocked(&step.status);
            let highlighted = run_s || blk_s;

            // Left milestone node (organic leaf-stamp flat chip)
            let node: Element<'a, Message> = if done_s {
                container(plan_check_icon(10.5, tick_white))
                    .width(Length::Fixed(18.0))
                    .height(Length::Fixed(18.0))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center)
                    .style(move |_| flat_surface(brand, leaf_stamp_radius()))
                    .into()
            } else if blk_s {
                container(leaf_dot(7.0, coral))
                    .width(Length::Fixed(18.0))
                    .height(Length::Fixed(18.0))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center)
                    .style(move |_| flat_surface(p.coral_soft, leaf_stamp_radius()))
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
                let (badge_txt, badge_bg, badge_fg) = if blk_s {
                    ("受阻", p.coral_soft, coral)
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
                    let s_blk = is_step_blocked(&sub.status);
                    let dot_c = if s_done {
                        brand
                    } else if s_blk {
                        coral
                    } else if s_run {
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
                                .color(if s_run || s_blk { ink1 } else { ink3 }),
                        ]
                        .spacing(7)
                        .align_y(Alignment::Center),
                    );
                }
                step_wrap = step_wrap.push(sub_col);
            }

            if highlighted {
                let hi_bg = if blk_s { p.coral_soft } else { p.bg_paper };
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

// =========================================================================
// T06 · REACT-PARITY PURE-PAPER COMPOSER (`Composer.tsx` + `PermissionPicker.tsx` + `ContextRing.tsx`)
// =========================================================================

fn format_tokens_k(value: u64) -> String {
    if value >= 10_000 {
        format!("{}k", (value as f64 / 1000.0).round() as u64)
    } else if value >= 1_000 {
        format!("{:.1}k", value as f64 / 1000.0)
    } else {
        value.to_string()
    }
}

fn composer_tip<'a, M: 'a>(
    target: impl Into<Element<'a, M>>,
    tip: String,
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
        .max_width(320.0)
        .padding([6, 10])
        .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())),
        tooltip::Position::Top,
    )
    .gap(6)
    .into()
}

fn view_composer<'a>(
    app: &'a AppRuntime,
    p: Palette,
    placeholder: &'a str,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let ochre = rgba(p.ochre);

    let mut stack_col = column![].spacing(8);

    // 1. Queued prompts indicator (when user queues prompts during a running turn)
    if !app.queued_prompts.is_empty() {
        let mut qcol = column![].spacing(5);
        for (i, q) in app.queued_prompts.iter().enumerate() {
            qcol = qcol.push(
                row![
                    leaf_dot(5.5, ochre),
                    text(format!("排队 #{} · {}", i + 1, truncate_single_line(q, 54)))
                        .size(11.5)
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    space::horizontal(),
                    button(ui_icon(UiIcon::Close, 12.0, coral))
                        .padding([2, 4])
                        .style(ghost_button(coral, ink1))
                        .on_press(Message::RemoveQueuedPrompt(i)),
                ]
                .spacing(7)
                .align_y(Alignment::Center),
            );
        }
        stack_col = stack_col.push(
            container(qcol)
                .padding(Padding::from([8, 14]))
                .width(Length::Fill)
                .style(move |_| flat_surface(p.ochre_soft, 14.0.into())),
        );
    }

    // 2. Vertical @ / / autocomplete listbox (matching React `Composer.tsx`)
    if let Some(last_word) = app.draft.split_whitespace().last() {
        if let Some(prefix) = last_word.strip_prefix('/') {
            let matches: Vec<&(String, String)> = app
                .slash_commands
                .iter()
                .filter(|(cmd, _)| prefix.is_empty() || cmd.contains(prefix))
                .take(6)
                .collect();
            if !matches.is_empty() {
                let mut lcol = column![].spacing(2);
                for (cmd, desc) in matches {
                    let insert = format!("/{cmd} ");
                    lcol = lcol.push(
                        button(
                            row![
                                text(format!("/{cmd}"))
                                    .size(12.0)
                                    .font(semibold_font())
                                    .color(brand_deep),
                                text(truncate_single_line(desc, 48))
                                    .size(11.5)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink3),
                            ]
                            .spacing(10)
                            .align_y(Alignment::Center)
                            .width(Length::Fill),
                        )
                        .width(Length::Fill)
                        .padding([6, 10])
                        .style(flat_button(
                            Color::TRANSPARENT,
                            p.bg_tint_hover,
                            ink1,
                            10.0.into(),
                        ))
                        .on_press(Message::ApplyAutocomplete(insert)),
                    );
                }
                stack_col = stack_col.push(
                    container(lcol)
                        .padding(6)
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_tint_solid, 16.0.into())),
                );
            }
        } else if last_word.starts_with('@') && !app.file_suggestions.is_empty() {
            let mut lcol = column![].spacing(2);
            for path in app.file_suggestions.iter().take(6) {
                let insert = format!("@{path} ");
                lcol = lcol.push(
                    button(
                        row![
                            ui_icon(UiIcon::Doc, 13.0, brand_deep),
                            text(path.clone())
                                .size(11.5)
                                .font(mono_font())
                                .color(ink1),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .width(Length::Fill),
                    )
                    .width(Length::Fill)
                    .padding([6, 10])
                    .style(flat_button(
                        Color::TRANSPARENT,
                        p.bg_tint_hover,
                        ink1,
                        10.0.into(),
                    ))
                    .on_press(Message::ApplyAutocomplete(insert)),
                );
            }
            stack_col = stack_col.push(
                container(lcol)
                    .padding(6)
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_tint_solid, 16.0.into())),
            );
        }
    }

    // 3. PermissionPicker popover (`工作区操作权限`: ask / auto_review / full_access)
    if app.perm_menu_open {
        let perm_option = |mode: &'static str,
                           icon: UiIcon,
                           icon_color: Color,
                           icon_bg: Color,
                           title: &'static str,
                           desc: &'static str| {
            let active = app.permission_mode == mode;
            let mut r = row![
                container(ui_icon(icon, 14.5, icon_color))
                    .width(Length::Fixed(28.0))
                    .height(Length::Fixed(28.0))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center)
                    .style(move |_| flat_surface(icon_bg, leaf_stamp_radius())),
                column![
                    text(title)
                        .size(12.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    text(desc)
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(2)
                .width(Length::Fill),
            ]
            .spacing(10)
            .align_y(Alignment::Start)
            .width(Length::Fill);

            if active {
                r = r.push(
                    container(ui_icon(UiIcon::Check, 14.0, brand))
                        .padding(Padding {
                            top: 4.0,
                            ..Padding::ZERO
                        }),
                );
            }

            button(r)
                .width(Length::Fill)
                .padding(Padding::from([8, 10]))
                .style(flat_button(
                    if active {
                        p.bg_paper
                    } else {
                        Color::TRANSPARENT
                    },
                    p.bg_tint_hover,
                    ink1,
                    12.0.into(),
                ))
                .on_press(Message::SelectPermissionMode(mode.into()))
        };

        let perm_card = container(
            column![
                row![
                    text("工作区操作权限")
                        .size(12.0)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                    space::horizontal(),
                    button(ui_icon(UiIcon::Close, 13.0, ink3))
                        .padding(3)
                        .style(ghost_button(ink3, ink1))
                        .on_press(Message::TogglePermMenu),
                ]
                .align_y(Alignment::Center),
                perm_option(
                    "ask",
                    UiIcon::ShieldAsk,
                    brand_deep,
                    p.brand_soft,
                    "执行前询问",
                    "运行命令、访问跨项目目录或打开浏览器前先询问；敏感凭据与宿主保护规则始终生效。",
                ),
                perm_option(
                    "auto_review",
                    UiIcon::ShieldCheck,
                    ink1,
                    p.bg_tint_hover,
                    "自动审批",
                    "需要确认的操作先由 AI 对照你的要求审查：明确该做的直接放行，明确不该做的拒绝，拿不准时再问你。",
                ),
                perm_option(
                    "full_access",
                    UiIcon::Bolt,
                    coral,
                    p.coral_soft,
                    "完全权限",
                    "不再询问，agent 自己运行命令和浏览器。适合说完就交给它、不想被打断的时候。",
                ),
            ]
            .spacing(5),
        )
        .padding(Padding::from([12, 14]))
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_solid, 18.0.into()));

        stack_col = stack_col.push(perm_card);
    }

    // 4. ModelSelect now renders as a floating top-level popover (`view_model_picker_overlay`)!

    // 4b. G08 Hero-mode workspace selector row + dropdown (exact React `Composer.tsx:485-531`)
    if app.hero_mode || app.active_task_id.is_none() {
        let active_ws = app.active_workspace();
        let ws_label = if active_ws.trim().is_empty() {
            "选择项目".to_string()
        } else {
            workspace_basename(&active_ws)
        };

        if app.workspace_menu_open {
            let mut wcol = column![
                row![
                    text("选择工作区")
                        .size(12.0)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                    space::horizontal(),
                    button(ui_icon(UiIcon::Close, 13.0, ink3))
                        .padding(3)
                        .style(ghost_button(ink3, ink1))
                        .on_press(Message::ToggleWorkspaceMenu),
                ]
                .align_y(Alignment::Center),
            ]
            .spacing(4);

            let mut list_col = column![].spacing(2);
            if app.projects.is_empty() {
                list_col = list_col.push(
                    container(
                        text("暂无已注册工作区，点击下方添加文件夹")
                            .size(11.5)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    )
                    .padding([6, 10]),
                );
            } else {
                for prj in &app.projects {
                    let is_cur = prj.path == active_ws;
                    let title = if prj.title.trim().is_empty() {
                        workspace_basename(&prj.path)
                    } else {
                        prj.title.clone()
                    };
                    let mut r = row![
                        ui_icon(UiIcon::Folder, 13.5, if is_cur { brand } else { ink3 }),
                        column![
                            text(title)
                                .size(12.5)
                                .font(if is_cur { semibold_font() } else { ui_font() })
                                .wrapping(text::Wrapping::None)
                                .shaping(text::Shaping::Advanced)
                                .color(if is_cur { ink1 } else { ink2 }),
                            text(truncate_single_line(&prj.path, 52))
                                .size(10.5)
                                .font(mono_font())
                                .wrapping(text::Wrapping::None)
                                .color(ink3),
                        ]
                        .spacing(1)
                        .width(Length::Fill),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center)
                    .width(Length::Fill);

                    if is_cur {
                        r = r.push(ui_icon(UiIcon::Check, 13.5, brand));
                    }

                    list_col = list_col.push(
                        button(r)
                            .width(Length::Fill)
                            .padding([6, 10])
                            .style(flat_button(
                                if is_cur {
                                    p.bg_paper
                                } else {
                                    Color::TRANSPARENT
                                },
                                p.bg_tint_hover,
                                ink1,
                                10.0.into(),
                            ))
                            .on_press(Message::SelectWorkspace(Some(prj.path.clone()))),
                    );
                }
            }

            wcol = wcol.push(
                container(paper_scroll(list_col, p))
                    .max_height(190.0)
                    .width(Length::Fill),
            );

            wcol = wcol.push(
                button(
                    row![
                        ui_icon(UiIcon::Plus, 13.5, brand_deep),
                        text("选择文件夹 / 添加工作区…")
                            .size(12.0)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    ]
                    .spacing(7)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([7, 10])
                .style(flat_button(
                    p.brand_soft,
                    p.bg_tint_hover,
                    brand_deep,
                    10.0.into(),
                ))
                .on_press(Message::OpenModal(ModalKind::Workspace)),
            );

            stack_col = stack_col.push(
                container(wcol)
                    .padding(Padding::from([12, 14]))
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_tint_solid, 18.0.into())),
            );
        }

        let ws_pill = button(
            row![
                ui_icon(UiIcon::Folder, 14.0, brand_deep),
                text(ws_label)
                    .size(12.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                ui_icon(UiIcon::ChevronDown, 11.5, ink3),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .padding([5, 11])
        .style(flat_button(
            if app.workspace_menu_open {
                p.brand_soft
            } else {
                p.bg_tint_solid
            },
            p.bg_tint_hover,
            ink1,
            capsule_cut_radius(),
        ))
        .on_press(Message::ToggleWorkspaceMenu);

        stack_col = stack_col.push(
            row![ws_pill, space::horizontal()]
                .padding(Padding {
                    left: 6.0,
                    ..Padding::ZERO
                })
                .align_y(Alignment::Center),
        );
    }

    // 5. Main Composer Card: AttachmentRail + Adaptive Multiline Editor + Exact React Left/Right Toolbar
    let running = app.is_active_running();
    let has_content = !app.draft.trim().is_empty() || !app.composer_attachments.is_empty();
    let mid_turn = running && app.active_task_id.is_some();
    let active_placeholder = if mid_turn {
        "补充或纠正方向，回车插话；Shift+Enter 换行"
    } else {
        placeholder
    };

    let mut card_inner = column![].spacing(10);

    // Rich AttachmentRail inside top of Composer card:
    // - Pasted/attached images display as crisp 58x58 thumbnail blocks (click -> full-screen Lightbox)
    // - PPT / Excel / Word / PDF / code files display as Material file-icon + filename + type blocks
    if !app.composer_attachments.is_empty() {
        let ws_opt = app.active_workspace();
        let ws_ref = (!ws_opt.is_empty()).then_some(ws_opt.as_str());
        let ring_border = app.tone.ring_track();

        let img_gallery: Vec<LightboxItem> = app
            .composer_attachments
            .iter()
            .filter_map(|path| {
                if matches!(classify_file_open_kind(path), FileOpenKind::Image { .. }) {
                    resolve_preview_image_path(ws_ref, path).map(|abs| LightboxItem {
                        title: workspace_basename(path),
                        subtitle: "输入框附件图片".into(),
                        path: abs,
                        task_id: None,
                    })
                } else {
                    None
                }
            })
            .collect();

        let mut arow = row![].spacing(8).align_y(Alignment::Center);
        for (idx, path) in app.composer_attachments.iter().enumerate() {
            let name = workspace_basename(path);
            let card: Element<'a, Message> = match classify_file_open_kind(path) {
                FileOpenKind::Image { is_svg } => {
                    let abs = resolve_preview_image_path(ws_ref, path);
                    let thumb: Element<'a, Message> = match &abs {
                        Some(pbuf) if is_svg => svg(svg::Handle::from_path(pbuf))
                            .width(Length::Fixed(50.0))
                            .height(Length::Fixed(50.0))
                            .content_fit(ContentFit::Contain)
                            .into(),
                        Some(pbuf) => image(image::Handle::from_path(pbuf))
                            .width(Length::Fixed(54.0))
                            .height(Length::Fixed(54.0))
                            .content_fit(ContentFit::Contain)
                            .into(),
                        None => material_file_icon(path, 26.0),
                    };
                    let lb_idx = abs
                        .as_ref()
                        .and_then(|pbuf| img_gallery.iter().position(|g| &g.path == pbuf))
                        .unwrap_or(0);

                    let mut thumb_btn = button(
                        container(thumb)
                            .width(Length::Fixed(58.0))
                            .height(Length::Fixed(58.0))
                            .align_x(Alignment::Center)
                            .align_y(Alignment::Center),
                    )
                    .padding(0)
                    .style(move |_theme, status| {
                        let bg = match status {
                            button::Status::Hovered | button::Status::Pressed => p.bg_tint_hover,
                            _ => p.bg_paper,
                        };
                        button::Style {
                            background: Some(Background::Color(bg)),
                            text_color: ink1,
                            border: Border {
                                color: ring_border,
                                width: 1.0,
                                radius: 10.0.into(),
                            },
                            ..button::Style::default()
                        }
                    });
                    if !img_gallery.is_empty() {
                        thumb_btn = thumb_btn.on_press(Message::OpenLightbox {
                            items: img_gallery.clone(),
                            index: lb_idx,
                        });
                    }

                    let close_btn = container(
                        button(
                            container(ui_icon(UiIcon::Close, 9.5, ink2))
                                .width(Length::Fill)
                                .height(Length::Fill)
                                .align_x(Alignment::Center)
                                .align_y(Alignment::Center),
                        )
                        .width(Length::Fixed(18.0))
                        .height(Length::Fixed(18.0))
                        .padding(0)
                        .style(move |_theme, status| {
                            let (bg, fg) = match status {
                                button::Status::Hovered | button::Status::Pressed => {
                                    (coral, Color::WHITE)
                                }
                                _ => (p.bg_paper, ink2),
                            };
                            button::Style {
                                background: Some(Background::Color(bg)),
                                text_color: fg,
                                border: Border {
                                    color: ring_border,
                                    width: 1.0,
                                    radius: 999.0.into(),
                                },
                                ..button::Style::default()
                            }
                        })
                        .on_press(Message::RemoveAttachment(idx)),
                    )
                    .width(Length::Fixed(64.0))
                    .height(Length::Fixed(64.0))
                    .align_x(Alignment::End)
                    .align_y(Alignment::Start);

                    let tile = stack![
                        container(composer_tip(thumb_btn, format!("点击放大查看 · {name}"), p))
                            .padding(Padding {
                                top: 5.0,
                                right: 5.0,
                                ..Padding::ZERO
                            }),
                        close_btn,
                    ];
                    tile.into()
                }
                _ => {
                    let type_label = attachment_type_label(path);
                    let short_name = truncate_single_line(&name, 22);
                    let open_btn = button(
                        row![
                            material_file_icon(path, 28.0),
                            column![
                                text(short_name)
                                    .size(12.0)
                                    .font(semibold_font())
                                    .wrapping(text::Wrapping::None)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink1),
                                text(type_label)
                                    .size(10.5)
                                    .shaping(text::Shaping::Advanced)
                                    .color(ink3),
                            ]
                            .spacing(2),
                        ]
                        .spacing(9)
                        .align_y(Alignment::Center),
                    )
                    .height(Length::Fixed(58.0))
                    .padding([6, 12])
                    .style(move |_theme, status| {
                        let bg = match status {
                            button::Status::Hovered | button::Status::Pressed => p.bg_tint_hover,
                            _ => p.bg_paper,
                        };
                        button::Style {
                            background: Some(Background::Color(bg)),
                            text_color: ink1,
                            border: Border {
                                color: ring_border,
                                width: 1.0,
                                radius: 10.0.into(),
                            },
                            ..button::Style::default()
                        }
                    })
                    .on_press(Message::PreviewFileAt {
                        path: path.clone(),
                        lines: None,
                    });

                    let remove_overlay = container(
                        button(
                            container(ui_icon(UiIcon::Close, 9.5, ink2))
                                .width(Length::Fill)
                                .height(Length::Fill)
                                .align_x(Alignment::Center)
                                .align_y(Alignment::Center),
                        )
                        .width(Length::Fixed(18.0))
                        .height(Length::Fixed(18.0))
                        .padding(0)
                        .style(move |_theme, status| {
                            let (bg, fg) = match status {
                                button::Status::Hovered | button::Status::Pressed => {
                                    (coral, Color::WHITE)
                                }
                                _ => (p.bg_paper, ink2),
                            };
                            button::Style {
                                background: Some(Background::Color(bg)),
                                text_color: fg,
                                border: Border {
                                    color: ring_border,
                                    width: 1.0,
                                    radius: 999.0.into(),
                                },
                                ..button::Style::default()
                            }
                        })
                        .on_press(Message::RemoveAttachment(idx)),
                    )
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_x(Alignment::End)
                    .align_y(Alignment::Start);

                    let file_card = stack![
                        container(composer_tip(open_btn, format!("点击预览/打开 · {name}"), p))
                            .padding(Padding {
                                top: 5.0,
                                right: 5.0,
                                ..Padding::ZERO
                            }),
                        remove_overlay,
                    ];
                    file_card.into()
                }
            };
            arow = arow.push(card);
        }
        card_inner = card_inner.push(paper_scroll_x(
            arow.padding(Padding {
                bottom: 4.0,
                ..Padding::ZERO
            }),
            p,
        ));
        card_inner = card_inner.push(
            container(space())
                .width(Length::Fill)
                .height(Length::Fixed(1.0))
                .style(move |_| flat_surface(ring_border, 0.0.into())),
        );
    }

    let editor_h = app.estimate_composer_height(app.center_content_width());
    let input = text_editor(&app.draft_editor)
        .placeholder(active_placeholder)
        .on_action(Message::DraftEditorAction)
        .font(ui_font())
        .size(14.0)
        .padding([4, 0])
        .height(Length::Fixed(editor_h))
        .key_binding(|key_press| {
            let mods = key_press.modifiers;
            if matches!(key_press.key, Key::Named(Named::Enter)) {
                if mods.shift() {
                    return Some(text_editor::Binding::Enter);
                }
                if !mods.command() && !mods.alt() && !mods.control() {
                    return Some(text_editor::Binding::Custom(Message::SendPrompt));
                }
            }
            let is_cmd_v = mods.command()
                && !mods.shift()
                && !mods.alt()
                && (key_press.key.to_latin(key_press.physical_key) == Some('v')
                    || matches!(&key_press.key, Key::Character(c) if c.eq_ignore_ascii_case("v")));
            let is_shift_insert = mods.shift()
                && !mods.command()
                && !mods.alt()
                && matches!(key_press.key, Key::Named(Named::Insert));
            if is_cmd_v || is_shift_insert {
                return Some(text_editor::Binding::Custom(Message::ComposerPaste));
            }
            text_editor::Binding::from_key_press(key_press)
        })
        .style(move |_theme, _status| text_editor::Style {
            background: Background::Color(Color::TRANSPARENT),
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: 0.0.into(),
            },
            placeholder: rgba(p.ink_3),
            value: rgba(p.ink_1),
            selection: p.brand_soft,
        });
    card_inner = card_inner.push(input);

    // Left controls: `+` Attach + `PermissionPicker` pill
    let attach_btn = composer_tip(
        button(
            container(ui_icon(UiIcon::Plus, 15.0, ink2))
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
            p.bg_tint_hover,
            ink1,
            999.0.into(),
        ))
        .on_press(Message::PickAttachment),
        "上传文件或添加本地附件".into(),
        p,
    );

    let (perm_icon, perm_bg, perm_fg) = match app.permission_mode.as_str() {
        "ask" => (UiIcon::ShieldAsk, p.brand_soft, brand_deep),
        "full_access" => (UiIcon::Bolt, p.coral_soft, coral),
        _ => (UiIcon::ShieldCheck, p.bg_paper, ink2),
    };

    let perm_btn = button(
        row![
            ui_icon(perm_icon, 13.5, perm_fg),
            text(perm_label(&app.permission_mode))
                .size(12.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(perm_fg),
            ui_icon(UiIcon::ChevronDown, 11.0, perm_fg),
        ]
        .spacing(5)
        .align_y(Alignment::Center),
    )
    .padding([5, 10])
    .style(flat_button(
        perm_bg,
        p.bg_tint_hover,
        perm_fg,
        capsule_cut_radius(),
    ))
    .on_press(Message::TogglePermMenu);

    let left_controls = row![attach_btn, perm_btn]
        .spacing(8)
        .align_y(Alignment::Center);

    // Right controls: ContextRing (only when usage exists!) + ModelSelect pill + Send/Stop/Queue+Interject
    let mut right_controls = row![].spacing(8).align_y(Alignment::Center);

    let narrow_composer = app.center_content_width() < 680.0;
    if !app.hero_mode
        && app.active_task_id.is_some()
        && let Some(ctx) = &app.cached_context
    {
        right_controls = right_controls.push(view_context_usage_pill(
            ctx,
            p,
            app.tone.ring_track(),
            narrow_composer,
        ));
    }

    let current_model = app
        .settings_summary
        .as_ref()
        .map(|s| s.orchestrator_model.as_str())
        .filter(|m| !m.is_empty())
        .unwrap_or("选择模型");

    let active_effort = app.resolved_main_effort();
    let mut model_row = row![
        leaf_dot(6.0, brand),
        text(if narrow_composer {
            truncate_single_line(current_model, 14)
        } else {
            current_model.to_string()
        })
        .size(if narrow_composer { 11.0 } else { 12.0 })
        .font(semibold_font())
        .wrapping(text::Wrapping::None)
        .shaping(text::Shaping::Advanced)
        .color(ink1),
    ]
    .spacing(if narrow_composer { 4 } else { 5 })
    .align_y(Alignment::Center);
    if !active_effort.is_empty() {
        model_row = model_row.push(
            text(crate::kernel::effort_word_zh(&active_effort).to_string())
                .size(if narrow_composer { 10.0 } else { 11.0 })
                .shaping(text::Shaping::Advanced)
                .wrapping(text::Wrapping::None)
                .color(ink3),
        );
    }
    if app.fast_mode
        && app
            .settings_summary
            .as_ref()
            .and_then(|s| s.active_model())
            .is_some_and(|m| m.fast_mode)
    {
        model_row = model_row.push(
            text("⚡")
                .size(10.5)
                .shaping(text::Shaping::Advanced)
                .color(ochre),
        );
    }
    model_row = model_row.push(ui_icon(UiIcon::ChevronDown, 10.5, ink3));

    let model_btn = button(model_row)
        .padding(if narrow_composer { [4, 7] } else { [5, 10] })
        .style(flat_button(
            if app.model_picker.target == Some(ModelPickerTarget::Main) {
                p.bg_paper
            } else {
                Color::TRANSPARENT
            },
            p.bg_tint_hover,
            ink1,
            capsule_cut_radius(),
        ))
        .on_press(Message::OpenModelPicker(ModelPickerTarget::Main));
    right_controls = right_controls.push(model_btn);

    // Mid-turn Queue + Interject vs Stop vs Send button (exact React `Composer.tsx`)
    if mid_turn && has_content {
        right_controls = right_controls.push(composer_tip(
            button(
                text("排队")
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            )
            .padding([6, 11])
            .style(flat_button(
                p.bg_paper,
                p.bg_tint_hover,
                ink1,
                capsule_cut_radius(),
            ))
            .on_press(Message::QueuePrompt),
            "等这一轮结束后再发".into(),
            p,
        ));
        right_controls = right_controls.push(composer_tip(
            button(
                container(ui_icon(UiIcon::ArrowUp, 14.5, p.brand_ink))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
            )
            .width(Length::Fixed(30.0))
            .height(Length::Fixed(30.0))
            .padding(0)
            .style(flat_button(brand, brand_deep, p.brand_ink, leaf_stamp_radius()))
            .on_press(Message::SendPrompt),
            "插话：送进正在进行的这一轮".into(),
            p,
        ));
    }

    if running {
        right_controls = right_controls.push(composer_tip(
            button(
                container(ui_icon(UiIcon::StopSquare, 14.0, Color::WHITE))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
            )
            .width(Length::Fixed(30.0))
            .height(Length::Fixed(30.0))
            .padding(0)
            .style(flat_button(coral, ink1, Color::WHITE, leaf_stamp_radius()))
            .on_press(Message::CancelRunningTask),
            "停止生成".into(),
            p,
        ));
    } else if has_content && !app.sending {
        right_controls = right_controls.push(composer_tip(
            button(
                container(ui_icon(UiIcon::ArrowUp, 14.5, p.brand_ink))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center),
            )
            .width(Length::Fixed(30.0))
            .height(Length::Fixed(30.0))
            .padding(0)
            .style(flat_button(brand, brand_deep, p.brand_ink, leaf_stamp_radius()))
            .on_press(Message::SendPrompt),
            "发送 (Enter)".into(),
            p,
        ));
    } else {
        right_controls = right_controls.push(
            container(ui_icon(UiIcon::ArrowUp, 14.5, ink3))
                .width(Length::Fixed(30.0))
                .height(Length::Fixed(30.0))
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .style(move |_| flat_surface(p.bg_tint_hover, leaf_stamp_radius())),
        );
    }

    let toolbar = row![left_controls, space::horizontal(), right_controls]
        .spacing(8)
        .align_y(Alignment::Center);
    card_inner = card_inner.push(toolbar);

    let composer_card = container(card_inner)
        .padding(Padding::from([14, 18]))
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_solid, composer_radius()));

    stack_col = stack_col.push(composer_card);
    stack_col.into()
}

/// Shared Context Usage + Cache Hit + Session Billing pill (used by Main Composer, Side CodeChatDock, and Observer).
pub fn view_context_usage_pill<'a>(
    ctx: &crate::kernel::ContextUsageSummary,
    p: Palette,
    ring_track: Color,
    compact: bool,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let brand = rgba(p.brand);
    let coral = rgba(p.coral);
    let ochre = rgba(p.ochre);

    let ratio = if ctx.budget > 0 {
        ctx.used as f32 / ctx.budget as f32
    } else {
        ctx.percent as f32 / 100.0
    };
    let ring_color = if ratio >= 0.85 {
        coral
    } else if ratio >= 0.60 {
        ochre
    } else {
        brand
    };
    let mut tip_parts = vec![format!(
        "{} {} / {} tokens ({}%)",
        if ratio >= 0.85 {
            "上下文快满了：已用"
        } else {
            "上下文已用"
        },
        format_tokens_k(ctx.used),
        format_tokens_k(ctx.budget),
        ctx.percent
    )];
    if let Some(hit) = ctx.cache_hit_rate {
        tip_parts.push(format!("缓存命中 {hit}%"));
    }
    if ctx.cache_read_tokens > 0 {
        tip_parts.push(format!("缓存读取 {}", format_tokens_k(ctx.cache_read_tokens)));
    }
    if ctx.cache_write_tokens > 0 {
        tip_parts.push(format!("缓存写入 {}", format_tokens_k(ctx.cache_write_tokens)));
    }
    if ctx.input_tokens > 0 || ctx.output_tokens > 0 {
        tip_parts.push(format!(
            "输入 {} / 输出 {}",
            format_tokens_k(ctx.input_tokens),
            format_tokens_k(ctx.output_tokens)
        ));
    }
    if let Some(cost_str) = ctx.formatted_session_cost() {
        tip_parts.push(format!("会话累计费用 {cost_str}"));
    }
    if let Some(latest_str) = ctx.formatted_latest_cost() {
        tip_parts.push(format!("最近一步费用 {latest_str}"));
    }

    let pill_bg = if ratio >= 0.85 {
        p.coral_soft
    } else if ratio >= 0.60 {
        p.ochre_soft
    } else {
        p.bg_paper
    };
    let pct_color = if ratio >= 0.85 {
        coral
    } else if ratio >= 0.60 {
        ochre
    } else {
        ink1
    };
    let pct_display = if ctx.budget > 0 {
        (ratio.clamp(0.0, 1.0) * 100.0).round() as u8
    } else {
        ctx.percent.min(100)
    };
    let font_sz = if compact { 10.5 } else { 11.5 };

    let mut ctx_row = row![context_ring(ratio, ring_track, ring_color)]
        .spacing(if compact { 4 } else { 6 })
        .align_y(Alignment::Center);

    if !compact && ctx.cache_hit_rate.is_none() && ctx.formatted_session_cost().is_none() {
        ctx_row = ctx_row.push(
            text("上下文")
                .size(font_sz)
                .shaping(text::Shaping::Advanced)
                .color(ink2),
        );
    }
    ctx_row = ctx_row.push(
        text(format!("{pct_display}%"))
            .size(font_sz)
            .font(mono_font())
            .color(pct_color),
    );
    if let Some(hit) = ctx.cache_hit_rate {
        ctx_row = ctx_row.push(text("·").size(font_sz).color(rgba(p.ink_4)));
        if compact {
            ctx_row = ctx_row.push(
                text(format!("{hit}%"))
                    .size(font_sz)
                    .font(mono_font())
                    .color(ink1),
            );
        } else {
            ctx_row = ctx_row.push(
                row![
                    text("缓存")
                        .size(font_sz)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                    text(format!("{hit}%"))
                        .size(font_sz)
                        .font(mono_font())
                        .color(ink1),
                ]
                .spacing(3)
                .align_y(Alignment::Center),
            );
        }
    }
    if let Some(cost_str) = ctx.formatted_session_cost() {
        ctx_row = ctx_row
            .push(text("·").size(font_sz).color(rgba(p.ink_4)))
            .push(
                text(cost_str)
                    .size(font_sz)
                    .font(mono_font())
                    .color(ink1),
            );
    }

    let ctx_pill = container(ctx_row)
        .padding(if compact { [3, 7] } else { [4, 9] })
        .style(move |_| flat_surface(pill_bg, capsule_cut_radius()));
    composer_tip(ctx_pill, tip_parts.join(" · "), p)
}

/// Floating Antigravity-style Model & Per-Model Thinking Level Popover Overlay.
/// Shared across Main Composer, Side Plugin AI Chat (`CodeChatDock`), and Blueprint Observer.
/// Clicking any model dynamically updates the attached right sub-card to show ONLY THAT model's
/// real declared `reasoning_efforts`; models with 0 thinking levels select immediately in 1 click.
pub fn view_model_picker_overlay<'a>(
    app: &'a AppRuntime,
    p: Palette,
) -> Option<Element<'a, Message>> {
    let target = app.model_picker.target?;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let dark = app.tone.is_dark();
    let floating_card_style = move |_: &iced::Theme| floating_picker_style(p, dark);
    let hairline = floating_picker_style(p, dark).border.color;

    let (active_prov, active_model, active_effort, active_fast, obs_follow_main) = match target {
        ModelPickerTarget::Main | ModelPickerTarget::CodeChat => {
            let (prov, mid) = app
                .settings_summary
                .as_ref()
                .map(|s| (s.orchestrator_provider.clone(), s.orchestrator_model.clone()))
                .unwrap_or_default();
            (prov, mid, app.resolved_main_effort(), app.fast_mode, false)
        }
        ModelPickerTarget::Observer => {
            let (prov, mid, follow, eff) = app.resolved_observer_model_and_effort();
            let fast = app
                .observer
                .state
                .as_ref()
                .map(|s| s.config.fast_mode)
                .unwrap_or(false);
            (prov, mid, eff, fast, follow)
        }
    };

    // Left Card: Model List
    let mut left_col = column![
        container(
            row![
                text(match target {
                    ModelPickerTarget::Observer => "观察者模型",
                    _ => "模型选择",
                })
                .size(11.5)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3),
                space::horizontal(),
                button(ui_icon(UiIcon::Close, 12.0, ink3))
                    .padding(2)
                    .style(ghost_button(ink3, ink1))
                    .on_press(Message::CloseModelPicker),
            ]
            .align_y(Alignment::Center),
        )
        .padding(Padding {
            top: 2.0,
            right: 4.0,
            bottom: 4.0,
            left: 8.0,
        }),
    ]
    .spacing(3);

    let mut list_col = column![].spacing(2);

    // Observer-specific "Follow Main Session Model" top option
    if target == ModelPickerTarget::Observer {
        let main_m = app
            .settings_summary
            .as_ref()
            .map(|s| s.orchestrator_model.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("未配置");
        let mut r = row![
            text("跟随主会话模型")
                .size(12.5)
                .font(if obs_follow_main { semibold_font() } else { ui_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if obs_follow_main { ink1 } else { ink2 }),
            text(truncate_single_line(main_m, 14))
                .size(11.0)
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
            space::horizontal(),
        ]
        .spacing(6)
        .align_y(Alignment::Center);
        if obs_follow_main {
            r = r.push(ui_icon(UiIcon::Check, 13.0, brand));
        }
        list_col = list_col.push(
            button(r)
                .width(Length::Fill)
                .padding([7, 10])
                .style(flat_button(
                    if obs_follow_main { p.brand_soft } else { Color::TRANSPARENT },
                    p.bg_tint_hover,
                    ink1,
                    10.0.into(),
                ))
                .on_press(Message::CommitModelSelection {
                    target: ModelPickerTarget::Observer,
                    provider: String::new(),
                    model: String::new(),
                    effort: String::new(),
                }),
        );
    }

    let mut focused_opt: Option<&crate::kernel::ModelOption> = None;

    if let Some(summary) = &app.settings_summary {
        let mut provider_order: Vec<&str> = Vec::new();
        for m in &summary.models {
            if !provider_order.contains(&m.provider_name.as_str()) {
                provider_order.push(m.provider_name.as_str());
            }
        }
        let multi_provider = provider_order.len() > 1;
        for prov in provider_order {
            if multi_provider {
                list_col = list_col.push(
                    container(
                        text(prov)
                            .size(10.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    )
                    .padding(Padding {
                        top: 6.0,
                        right: 8.0,
                        bottom: 2.0,
                        left: 10.0,
                    }),
                );
            }
            for m in summary.models.iter().filter(|m| m.provider_name == prov) {
                let is_cur = !obs_follow_main
                    && m.provider_id == active_prov
                    && m.model_id == active_model;
                let is_focused = app
                    .model_picker
                    .focused_model
                    .as_ref()
                    .is_some_and(|(fp, fm)| fp == &m.provider_id && fm == &m.model_id);
                if is_focused {
                    focused_opt = Some(m);
                }
                let model_efforts = crate::kernel::available_efforts(&m.reasoning_efforts);
                let has_efforts = !model_efforts.is_empty();

                // Show active effort on active model, or model's own default effort on other reasoning models
                let row_effort_tag = if is_cur {
                    if active_effort.is_empty() {
                        String::new()
                    } else {
                        crate::kernel::effort_word_zh(&active_effort).to_string()
                    }
                } else if has_efforts {
                    let def = crate::kernel::resolve_effort(
                        None,
                        &m.reasoning_efforts,
                        m.default_effort.as_deref(),
                    );
                    if def.is_empty() {
                        String::new()
                    } else {
                        crate::kernel::effort_word_zh(&def).to_string()
                    }
                } else {
                    String::new()
                };

                let mut r = row![
                    text(truncate_single_line(&m.model_id, 22))
                        .size(12.5)
                        .font(if is_cur || is_focused {
                            semibold_font()
                        } else {
                            ui_font()
                        })
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(if is_cur || is_focused { ink1 } else { ink2 }),
                ]
                .spacing(6)
                .align_y(Alignment::Center);

                if !row_effort_tag.is_empty() {
                    r = r.push(
                        text(row_effort_tag)
                            .size(11.0)
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(if is_cur { brand_deep } else { ink3 }),
                    );
                }
                if m.fast_mode {
                    r = r.push(
                        text("⚡")
                            .size(10.5)
                            .shaping(text::Shaping::Advanced)
                            .color(rgba(p.ochre)),
                    );
                }
                r = r.push(space::horizontal());
                if is_cur {
                    r = r.push(ui_icon(UiIcon::Check, 13.0, brand));
                }
                if has_efforts {
                    r = r.push(
                        text("›")
                            .size(15.0)
                            .font(semibold_font())
                            .color(if is_focused { brand_deep } else { ink3 }),
                    );
                }

                let row_msg = if has_efforts {
                    Message::FocusModelInPicker(m.provider_id.clone(), m.model_id.clone())
                } else {
                    Message::CommitModelSelection {
                        target,
                        provider: m.provider_id.clone(),
                        model: m.model_id.clone(),
                        effort: String::new(),
                    }
                };

                list_col = list_col.push(
                    button(r)
                        .width(Length::Fill)
                        .padding([7, 10])
                        .style(flat_button(
                            if is_focused {
                                p.brand_soft
                            } else if is_cur {
                                p.bg_tint_solid
                            } else {
                                Color::TRANSPARENT
                            },
                            p.bg_tint_hover,
                            ink1,
                            10.0.into(),
                        ))
                        .on_press(row_msg),
                );
            }
        }
    }

    left_col = left_col.push(
        container(paper_scroll(list_col, p))
            .max_height(310.0)
            .width(Length::Fill),
    );

    // Subtle hairline divider
    left_col = left_col.push(
        container(space())
            .width(Length::Fill)
            .height(Length::Fixed(1.0))
            .style(move |_| flat_surface(hairline, 0.0.into())),
    );

    // Fast mode toggle (when active/focused model supports `fast_mode`)
    let fast_supported = focused_opt
        .or_else(|| {
            app.settings_summary
                .as_ref()
                .and_then(|s| s.find_model(&active_prov, &active_model))
        })
        .is_some_and(|m| m.fast_mode);
    if fast_supported {
        let knob = container(space())
            .width(Length::Fixed(12.0))
            .height(Length::Fixed(12.0))
            .style(move |_| flat_surface(Color::WHITE, 999.0.into()));
        let track = container(knob)
            .width(Length::Fixed(28.0))
            .height(Length::Fixed(16.0))
            .padding(2)
            .align_x(if active_fast {
                Alignment::End
            } else {
                Alignment::Start
            })
            .align_y(Alignment::Center)
            .style(move |_| {
                flat_surface(
                    if active_fast { brand } else { p.bg_tint_hover },
                    999.0.into(),
                )
            });
        left_col = left_col.push(
            button(
                row![
                    text("⚡ 请求加速")
                        .size(12.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    space::horizontal(),
                    track,
                ]
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([6, 10])
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 10.0.into()))
            .on_press(Message::ToggleFastMode(target)),
        );
    }

    // Footer link to Model Provider Settings
    left_col = left_col.push(
        button(
            row![
                text("配置模型提供商…")
                    .size(12.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
                space::horizontal(),
                text("›").size(15.0).font(semibold_font()).color(ink3),
            ]
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([6, 10])
        .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 10.0.into()))
        .on_press(Message::OpenSettingsTab(SettingsTab::Models)),
    );

    let main_card = container(left_col)
        .width(Length::Fixed(286.0))
        .padding(Padding::from([10, 8]))
        .style(floating_card_style);

    // Attached Right Sub-Card: Exact Thinking Levels for the Focused Model
    let mut popover_pair = row![main_card].spacing(8).align_y(match target {
        ModelPickerTarget::Observer => Alignment::Start,
        _ => Alignment::End,
    });

    if let Some(m) = focused_opt {
        let efforts = crate::kernel::available_efforts(&m.reasoning_efforts);
        if !efforts.is_empty() {
            let is_same_as_active =
                !obs_follow_main && m.provider_id == active_prov && m.model_id == active_model;
            let resolved_for_focused = crate::kernel::resolve_effort(
                if is_same_as_active {
                    Some(active_effort.as_str())
                } else {
                    None
                },
                &m.reasoning_efforts,
                m.default_effort.as_deref(),
            );

            let mut eff_col = column![
                container(
                    column![
                        text(truncate_single_line(&m.model_id, 20))
                            .size(12.0)
                            .font(semibold_font())
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                        text(format!("思考等级（{} 档可选）", efforts.len()))
                            .size(10.5)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    ]
                    .spacing(1),
                )
                .padding(Padding {
                    top: 2.0,
                    right: 6.0,
                    bottom: 6.0,
                    left: 8.0,
                }),
            ]
            .spacing(3);

            for lvl in efforts {
                let is_picked = is_same_as_active && active_effort == lvl;
                let is_default = m.default_effort.as_deref() == Some(lvl.as_str())
                    || (m.default_effort.is_none() && resolved_for_focused == lvl);
                let mut r = row![
                    text(crate::kernel::effort_word_zh(&lvl).to_string())
                        .size(12.5)
                        .font(if is_picked { semibold_font() } else { ui_font() })
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(if is_picked { ink1 } else { ink2 }),
                    text(crate::kernel::effort_short_label(&lvl).to_string())
                        .size(11.0)
                        .font(mono_font())
                        .wrapping(text::Wrapping::None)
                        .color(ink3),
                    space::horizontal(),
                ]
                .spacing(6)
                .align_y(Alignment::Center);

                if is_picked {
                    r = r.push(ui_icon(UiIcon::Check, 13.0, brand));
                } else if is_default {
                    r = r.push(
                        text("默认")
                            .size(10.0)
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    );
                }

                eff_col = eff_col.push(
                    button(r)
                        .width(Length::Fill)
                        .padding([7, 10])
                        .style(flat_button(
                            if is_picked {
                                p.brand_soft
                            } else {
                                Color::TRANSPARENT
                            },
                            p.bg_tint_hover,
                            ink1,
                            10.0.into(),
                        ))
                        .on_press(Message::CommitModelSelection {
                            target,
                            provider: m.provider_id.clone(),
                            model: m.model_id.clone(),
                            effort: lvl,
                        }),
                );
            }

            let sub_card = container(eff_col)
                .width(Length::Fixed(204.0))
                .padding(Padding::from([10, 8]))
                .style(floating_card_style);
            popover_pair = popover_pair.push(sub_card);
        }
    }

    // Position the floating popover cleanly over the triggering composer/panel without shifting layout
    let positioned: Element<'a, Message> = match target {
        ModelPickerTarget::Main => {
            let left_offset = 48.0
                + if app.sidebar_collapsed {
                    40.0
                } else {
                    app.sidebar_width + 10.0
                };
            let right_offset = if !app.hero_mode && app.right_open {
                app.right_panel_width + 18.0
            } else {
                24.0
            };
            container(popover_pair)
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::End)
                .padding(Padding {
                    top: 20.0,
                    right: right_offset,
                    bottom: 84.0,
                    left: left_offset,
                })
                .into()
        }
        ModelPickerTarget::CodeChat => container(popover_pair)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::End)
            .align_y(Alignment::End)
            .padding(Padding {
                top: 20.0,
                right: 18.0,
                bottom: 86.0,
                left: 20.0,
            })
            .into(),
        ModelPickerTarget::Observer => container(popover_pair)
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(Alignment::End)
            .align_y(Alignment::Start)
            .padding(Padding {
                top: 152.0,
                right: 18.0,
                bottom: 20.0,
                left: 20.0,
            })
            .into(),
    };

    // Click-outside transparent backdrop
    let backdrop = button(space().width(Length::Fill).height(Length::Fill))
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(0)
        .style(|_, _| button::Style {
            background: Some(Background::Color(Color::TRANSPARENT)),
            ..button::Style::default()
        })
        .on_press(Message::CloseModelPicker);

    Some(
        stack![backdrop, positioned]
            .width(Length::Fill)
            .height(Length::Fill)
            .into(),
    )
}

/// Exact React `RiskConfirmation` dialog when switching permission mode to `full_access`.
pub fn view_risk_confirm_overlay<'a>(
    app: &'a AppRuntime,
    p: Palette,
) -> Option<Element<'a, Message>> {
    if !app.risk_confirm_open {
        return None;
    }
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let coral = rgba(p.coral);
    let brand = rgba(p.brand);

    let ack = app.risk_acknowledged;
    let check_box = button(
        row![
            container(if ack {
                ui_icon(UiIcon::Check, 12.0, Color::WHITE)
            } else {
                space().into()
            })
            .width(Length::Fixed(18.0))
            .height(Length::Fixed(18.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(move |_| {
                flat_surface(
                    if ack { brand } else { p.bg_tint_hover },
                    6.0.into(),
                )
            }),
            text("我了解，之后不用再问")
                .size(12.5)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        ]
        .spacing(9)
        .align_y(Alignment::Center),
    )
    .padding([6, 2])
    .style(ghost_button(ink1, ink1))
    .on_press(Message::ToggleRiskAcknowledge);

    let confirm_btn: Element<'a, Message> = if ack {
        button(
            text("切换")
                .size(12.5)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(Color::WHITE),
        )
        .padding([8, 18])
        .style(flat_button(coral, ink1, Color::WHITE, leaf_dual_radius()))
        .on_press(Message::ConfirmFullAccess)
        .into()
    } else {
        container(
            text("切换")
                .size(12.5)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        )
        .padding([8, 18])
        .style(move |_| flat_surface(p.bg_tint_hover, leaf_dual_radius()))
        .into()
    };

    let card = container(
        column![
            row![
                container(ui_icon(UiIcon::Bolt, 16.0, coral))
                    .width(Length::Fixed(32.0))
                    .height(Length::Fixed(32.0))
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center)
                    .style(move |_| flat_surface(p.coral_soft, leaf_stamp_radius())),
                text("切换到完全权限？")
                    .size(16.0)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                space::horizontal(),
                button(ui_icon(UiIcon::Close, 15.0, ink3))
                    .padding(4)
                    .style(ghost_button(ink3, ink1))
                    .on_press(Message::CancelRiskConfirm),
            ]
            .spacing(10)
            .align_y(Alignment::Center),
            text("之后 agent 会直接运行命令、打开浏览器，不再逐条询问。命令以你的系统账户运行；敏感凭据与宿主保护规则仍然生效。只需要确认这一次。")
                .size(13.0)
                .shaping(text::Shaping::Advanced)
                .color(ink2),
            check_box,
            row![
                space::horizontal(),
                button(
                    text("取消")
                        .size(12.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                )
                .padding([8, 16])
                .style(flat_button(
                    p.bg_tint_solid,
                    p.bg_tint_hover,
                    ink1,
                    capsule_cut_radius(),
                ))
                .on_press(Message::CancelRiskConfirm),
                confirm_btn,
            ]
            .spacing(10)
            .align_y(Alignment::Center),
        ]
        .spacing(14),
    )
    .width(Length::Fixed(430.0))
    .padding(Padding::from([20, 24]))
    .style(move |_| flat_surface(p.bg_paper, 22.0.into()));

    let scrim = Color::from_rgba8(14, 24, 21, 0.36);
    Some(
        mouse_area(
            container(card)
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .style(move |_| flat_surface(scrim, 0.0.into())),
        )
        .on_press(Message::CancelRiskConfirm)
        .into(),
    )
}

fn approval_tool_label(tool: &str) -> &'static str {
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

fn view_visual_evidence_strip<'a>(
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
    for (idx, it) in items.iter().take(8).enumerate() {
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
                text("加载图片…")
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

        let short_name = truncate_single_line(&workspace_basename(&it.artifact_id), 16);
        let badge_row = row![
            container(
                text(truncate_single_line(&it.tool, 12))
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
        ]
        .spacing(5)
        .align_y(Alignment::Center);

        let card_content = column![thumb_body, badge_row].spacing(6);

        let lb_idx = local_path
            .as_ref()
            .and_then(|pth| gallery.iter().position(|g| &g.path == pth))
            .unwrap_or(idx.min(gallery.len().saturating_sub(1)));

        let mut card_btn = button(card_content)
            .padding(8)
            .style(flat_button(
                p.bg_tint_solid,
                p.bg_tint_hover,
                ink1,
                14.0.into(),
            ));
        if !gallery.is_empty() {
            card_btn = card_btn.on_press(Message::OpenLightbox {
                items: gallery.clone(),
                index: lb_idx,
            });
        }

        strip = strip.push(card_btn);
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

fn attachment_type_label(path: &str) -> String {
    let clean = path.split('#').next().unwrap_or(path);
    let ext = clean
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "pptx" | "ppt" | "odp" => "PowerPoint".into(),
        "xlsx" | "xls" | "ods" | "csv" => "Excel".into(),
        "docx" | "doc" | "odt" | "rtf" => "Word".into(),
        "pdf" => "PDF 文档".into(),
        "db" | "sqlite" | "sqlite3" => "SQLite".into(),
        "md" | "mdx" => "Markdown".into(),
        "rs" => "Rust".into(),
        "ts" | "tsx" => "TypeScript".into(),
        "js" | "jsx" | "mjs" | "cjs" => "JavaScript".into(),
        "py" => "Python".into(),
        "go" => "Go".into(),
        "json" => "JSON".into(),
        "yaml" | "yml" => "YAML".into(),
        "toml" => "TOML".into(),
        "html" | "htm" => "HTML".into(),
        "css" | "scss" => "CSS".into(),
        "sql" => "SQL".into(),
        "zip" | "tar" | "gz" | "7z" | "rar" => "压缩包".into(),
        "" => "文件".into(),
        other => other.to_ascii_uppercase(),
    }
}

fn perm_label(mode: &str) -> &'static str {
    match mode {
        "ask" => "执行前询问",
        "auto_review" => "自动审批",
        "full_access" => "完全权限",
        "read_only" => "仅可查看",
        "workspace_write" => "工作区内修改",
        _ => "执行前询问",
    }
}
