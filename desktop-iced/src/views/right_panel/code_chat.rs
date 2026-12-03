//! Right Tonal Inspector (`预览 | 变更` — exact React `CodexRightPanel.tsx`),
//! interactive `FlowView` canvas, and detachable `BlueprintObserver` drawer —
//! all in Pure Paper Flat style.

use crate::icons::{UiIcon, brand_mark, material_file_icon, tool_icon_badge, ui_icon};
use crate::kernel::{
    FileOpenKind, classify_file_open_kind, compact_relative_time, workspace_basename,
};
use crate::markdown_view::{MarkdownMedia, render_markdown};
use crate::state::*;
use crate::text_cache::MacTextCache;
use crate::theme::*;
use crate::views::{
    bold_font, mono_font, semibold_font, ui_font,
};
use crate::widgets::leaf_dot;
use crate::workspace_columns::MIN_COMPANION_WIDTH;
use iced::widget::{
    button, column, container, image, row, scrollable, space, svg, text,
    text_editor, text_input, tooltip,
};
use iced::{Alignment, Background, Border, Color, ContentFit, Element, Length, Padding};

use crate::views::ui::{
    truncate_label as truncate_tab_label, view_model_trigger, view_permission_button,
    view_permission_popover, view_queue_interject_btns, view_send_or_stop_btn,
    view_studio_context_chip,
};

// =========================================================================

/// Floating bottom-right emerald launcher button shown when `CodeChatDock` is collapsed
/// on Git / SSH / Office / Plugins pages (matches React `CodeChatDock.tsx:482`).
pub fn view_code_chat_launcher<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let brand = rgba(p.brand);
    let ink1 = rgba(p.ink_1);
    let hover = Color::from_rgb8(
        p.brand_deep[0],
        p.brand_deep[1],
        p.brand_deep[2],
    );
    let tip_text = if let Some(ctx) = app.active_studio_context() {
        format!("代码问答：问 AI（{}）", ctx.badge)
    } else {
        "代码问答：问 AI 当前页面".into()
    };

    let btn = tooltip(
        button(
            container(ui_icon(UiIcon::Chat, 19.0, p.brand_ink))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
        )
        .width(Length::Fixed(44.0))
        .height(Length::Fixed(44.0))
        .padding(0)
        .style(flat_button(brand, hover, p.brand_ink, leaf_stamp_radius()))
        .on_press(Message::OpenCodeChatDock),
        container(
            text(tip_text)
                .size(11.5)
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        )
        .padding([6, 10])
        .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())),
        tooltip::Position::Left,
    )
    .gap(8);

    container(btn)
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::End)
        .align_y(Alignment::End)
        .padding(Padding {
            top: 0.0,
            right: 22.0,
            bottom: 22.0,
            left: 0.0,
        })
        .into()
}

/// Full-height collapsible, drag-resizable companion AI chat dock for non-chat workbenches
/// (matches React `CodeChatDock.tsx`: session switcher, Code/Chat mode toggle, live
/// `StudioViewContext` badge, jump to main chat, compact transcript & composer).
fn view_companion_user<'a>(
    app: &AppRuntime,
    body: &str,
    studio_badge: Option<&str>,
    attachments: &[crate::kernel::UserAttachmentInfo],
    content_w: f32,
    p: Palette,
    cache: &MacTextCache,
) -> Element<'a, Message> {
    let (parsed_ctx, parsed_body) = if studio_badge.is_none() {
        crate::kernel::split_studio_view_context(body)
    } else {
        (None, body.to_owned())
    };
    let effective_badge: Option<String> = studio_badge
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .or_else(|| parsed_ctx.map(|c| c.label));
    let clean_body = parsed_body;

    let mut bubble = column![].spacing(6);
    let width = (content_w - 24.0).max(160.0);
    let ws = app
        .composer_task(PermissionTarget::CodeChat)
        .and_then(|task| task.workspace.clone())
        .unwrap_or_else(|| app.active_workspace());
    if !attachments.is_empty() {
        bubble = bubble.push(crate::views::chat::view_user_attachments(
            app,
            app.code_chat.task_id.as_deref(),
            attachments,
            width,
            p,
        ));
    }
    if !clean_body.trim().is_empty() || attachments.is_empty() {
        bubble = bubble.push(crate::views::chat::view_user_text(&clean_body, width, p, cache, &ws));
    }
    let user_card = container(bubble)
        .padding([9, 12])
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_user, 14.0.into()));

    if let Some(badge) = effective_badge {
        column![view_studio_context_chip(&badge, p), user_card]
            .spacing(4)
            .width(Length::Fill)
            .into()
    } else {
        user_card.into()
    }
}

pub fn view_code_chat_dock<'a>(
    app: &'a AppRuntime,
    p: Palette,
    cache: &MacTextCache,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let ink4 = rgba(p.ink_4);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);

    let panel_w = app.workspace_columns().right.max(MIN_COMPANION_WIDTH);
    let content_w = (panel_w - 44.0).max(240.0);
    let mode = app.code_chat.mode.unwrap_or(SidebarMode::Code);
    let running = app.code_chat_is_running();
    let dock_task = app
        .code_chat
        .task_id
        .as_deref()
        .and_then(|tid| app.tasks.iter().find(|t| t.task_id == tid));
    let ws = app.composer_task(PermissionTarget::CodeChat).and_then(|task| task.workspace.clone())
        .unwrap_or_else(|| app.active_workspace());
    let ws_name = workspace_basename(&ws);

    // 1. 52px Header: [Session Switcher] [Logo] [代码问答 / AI 聊天]  ...  [主界面打开] [×]
    let mut header_row = row![
        button(
            container(ui_icon(
                UiIcon::SidebarToggle,
                14.5,
                if app.code_chat.sessions_open { brand_deep } else { ink2 },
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
            if app.code_chat.sessions_open {
                p.brand_soft
            } else {
                Color::TRANSPARENT
            },
            p.bg_tint_hover,
            ink1,
            8.0.into(),
        ))
        .on_press(Message::CodeChatToggleSessions),
        brand_mark(16.0, app.tone.is_dark()),
        text(if mode == SidebarMode::Chat {
            "AI 聊天"
        } else {
            "代码问答"
        })
        .size(13.5)
        .font(bold_font())
        .shaping(text::Shaping::Advanced)
        .color(ink1),
        space::horizontal(),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    if let Some(tid) = app.code_chat.task_id.clone() {
        header_row = header_row.push(
            button(
                text("主界面打开 ↗")
                    .size(11.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([4, 9])
            .style(flat_button(
                p.brand_soft,
                p.bg_tint_hover,
                brand_deep,
                999.0.into(),
            ))
            .on_press(Message::CodeChatOpenInMain(tid)),
        );
    }

    header_row = header_row.push(
        button(
            container(ui_icon(UiIcon::Close, 14.0, ink2))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
        )
        .width(Length::Fixed(26.0))
        .height(Length::Fixed(26.0))
        .padding(0)
        .style(flat_button(
            Color::TRANSPARENT,
            p.bg_tint_hover,
            ink1,
            8.0.into(),
        ))
        .on_press(Message::ToggleCodeChatDock),
    );

    let header = container(header_row)
        .height(Length::Fixed(52.0))
        .width(Length::Fill)
        .padding(Padding::from([0, 14]))
        .align_y(Alignment::Center);

    // 2. Mode Switcher (`代码 | 聊天`) + Active Session / Repo Pill
    let mode_btn = |label: &'static str, target: SidebarMode| {
        let active = mode == target;
        button(
            text(label)
                .size(11.5)
                .font(if active { bold_font() } else { semibold_font() })
                .shaping(text::Shaping::Advanced)
                .color(if active { ink1 } else { ink3 }),
        )
        .padding([4, 10])
        .style(flat_button(
            if active { p.bg_paper } else { Color::TRANSPARENT },
            p.bg_tint_hover,
            ink1,
            999.0.into(),
        ))
        .on_press(Message::CodeChatSetMode(target))
    };

    let mode_switch = container(
        row![
            mode_btn("代码", SidebarMode::Code),
            mode_btn("聊天", SidebarMode::Chat),
        ]
        .spacing(2),
    )
    .padding(2)
    .style(move |_| flat_surface(p.bg_tint_hover, 999.0.into()));

    let has_usage_pill =
        app.code_chat.task_id.is_some() && app.code_chat.cached_context.is_some();
    let max_pill_chars = if has_usage_pill { 13 } else { 18 };
    let active_label: String = if let Some(t) = dock_task {
        let raw = t
            .title
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(t.prompt.as_str());
        let stripped = crate::kernel::strip_studio_view_context(raw);
        let cleaned: String = stripped.split_whitespace().collect::<Vec<_>>().join(" ");
        if cleaned.chars().count() > max_pill_chars {
            format!(
                "{}…",
                cleaned.chars().take(max_pill_chars.saturating_sub(1)).collect::<String>()
            )
        } else if cleaned.is_empty() {
            "未命名会话".into()
        } else {
            cleaned
        }
    } else if mode == SidebarMode::Code {
        ws_name.clone()
    } else {
        "新聊天".into()
    };

    let session_pill = button(
        row![
            ui_icon(
                if mode == SidebarMode::Chat {
                    UiIcon::Chat
                } else {
                    UiIcon::Folder
                },
                12.5,
                brand_deep,
            ),
            text(active_label)
                .size(11.5)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink2),
            crate::icons::chevron_icon(app.code_chat.sessions_open, app.tone.is_dark()),
        ]
        .spacing(5)
        .align_y(Alignment::Center),
    )
    .padding([4, 10])
    .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 999.0.into()))
    .on_press(Message::CodeChatToggleSessions);

    let mut sub_row = row![mode_switch, session_pill, space::horizontal()]
        .spacing(6)
        .align_y(Alignment::Center);
    if app.code_chat.task_id.is_some()
        && let Some(ctx) = &app.code_chat.cached_context
    {
        sub_row = sub_row.push(crate::views::chat::view_context_usage_pill(
            ctx,
            p,
            app.tone.ring_track(),
            true,
        ));
    }
    let sub_bar = container(sub_row)
        .width(Length::Fill)
        .padding(Padding::from([0, 14]));

    // 3. Body: Either Inline Session Switcher Drawer OR Live Compact Transcript / Greeting
    let center_body: Element<'a, Message> = if app.code_chat.sessions_open {
        let q = app.code_chat.session_query.trim().to_lowercase();
        let scope = app.code_chat.session_scope;

        let scope_btn = |label: &'static str, target: CodeChatScope| {
            let active = scope == target;
            button(
                text(label)
                    .size(11.0)
                    .font(if active { bold_font() } else { semibold_font() })
                    .shaping(text::Shaping::Advanced)
                    .color(if active { brand_deep } else { ink3 }),
            )
            .padding([3, 9])
            .style(flat_button(
                if active { p.brand_soft } else { Color::TRANSPARENT },
                p.bg_tint_hover,
                ink1,
                999.0.into(),
            ))
            .on_press(Message::CodeChatSessionScopeChanged(target))
        };

        let mut list = column![].spacing(4).width(Length::Fill);
        let filtered: Vec<&crate::kernel::TaskItem> = app
            .tasks
            .iter()
            .filter(|t| !t.archived)
            .filter(|t| match scope {
                CodeChatScope::All => true,
                CodeChatScope::Workspace => t.workspace.as_deref() == Some(ws.as_str()),
                CodeChatScope::Chat => t
                    .workspace
                    .as_deref()
                    .map(|w| w.trim().is_empty())
                    .unwrap_or(true),
            })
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
            })
            .take(40)
            .collect();

        if filtered.is_empty() {
            list = list.push(
                container(
                    text("没有找到匹配的历史会话")
                        .size(12.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                )
                .padding([16, 8]),
            );
        } else {
            for t in filtered {
                let is_cur = app.code_chat.task_id.as_deref() == Some(t.task_id.as_str());
                let raw = t
                    .title
                    .as_deref()
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(t.prompt.as_str());
                let stripped = crate::kernel::strip_studio_view_context(raw);
                let clean: String = stripped.split_whitespace().collect::<Vec<_>>().join(" ");
                let short: String = if clean.chars().count() > 26 {
                    format!("{}…", clean.chars().take(25).collect::<String>())
                } else if clean.is_empty() {
                    "未命名会话".into()
                } else {
                    clean
                };
                let rel = compact_relative_time(t.updated_at.max(t.created_at));
                let is_chat_item = t
                    .workspace
                    .as_deref()
                    .map(|w| w.trim().is_empty())
                    .unwrap_or(true);
                let ws_tag = if is_chat_item {
                    "聊天".to_string()
                } else {
                    t.workspace
                        .as_deref()
                        .map(workspace_basename)
                        .unwrap_or_else(|| "代码".into())
                };
                list = list.push(
                    button(
                        column![
                            row![
                                leaf_dot(5.5, if is_cur { brand } else { ink4 }),
                                text(short)
                                    .size(12.0)
                                    .font(if is_cur { bold_font() } else { ui_font() })
                                    .shaping(text::Shaping::Advanced)
                                    .color(if is_cur { ink1 } else { ink2 }),
                            ]
                            .spacing(6)
                            .align_y(Alignment::Center),
                            text(format!("{rel} · {ws_tag}"))
                                .size(10.5)
                                .shaping(text::Shaping::Advanced)
                                .color(ink4),
                        ]
                        .spacing(2),
                    )
                    .width(Length::Fill)
                    .padding([7, 10])
                    .style(flat_button(
                        if is_cur { p.brand_mist } else { p.bg_paper },
                        p.bg_tint_hover,
                        ink1,
                        10.0.into(),
                    ))
                    .on_press(Message::CodeChatSelectTask(t.task_id.clone())),
                );
            }
        }

        container(
            column![
                row![
                    container(
                        text_input("搜索会话…", &app.code_chat.session_query)
                            .on_input(Message::CodeChatSessionQueryChanged)
                            .size(12.0)
                            .padding([6, 10])
                            .style(borderless_input(p)),
                    )
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_paper, 10.0.into())),
                    button(
                        text("+ 新建")
                            .size(11.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    )
                    .padding([6, 10])
                    .style(flat_button(
                        p.brand_soft,
                        p.bg_tint_hover,
                        brand_deep,
                        10.0.into(),
                    ))
                    .on_press(Message::CodeChatNewSession),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
                row![
                    scope_btn("全部", CodeChatScope::All),
                    scope_btn("当前项目", CodeChatScope::Workspace),
                    scope_btn("聊天", CodeChatScope::Chat),
                ]
                .spacing(4),
                paper_scroll(list, p).height(Length::Fill).width(Length::Fill),
            ]
            .spacing(8)
            .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding::from([8, 14]))
        .into()
    } else if app.code_chat.blocks.is_empty() && !running
        && app.visible_pending(PermissionTarget::CodeChat).next().is_none()
    {
        let (title, desc) = if mode == SidebarMode::Chat {
            (
                "你好！我是 QuickAgent 助手",
                "当前为通用聊天模式，不绑定代码仓库。可以直接围绕左侧工作台（日报、文档、插件等）提问，或自由交流。",
            )
        } else {
            (
                "你好！我是 QuickAgent 代码助手",
                "我可以阅读并解释当前工作台与仓库代码，自动附带右侧上下文标签，回答开发、Git 差异与运维问题。",
            )
        };
        container(
            container(
                column![
                    brand_mark(26.0, app.tone.is_dark()),
                    text(title)
                        .size(14.0)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    text(desc)
                        .size(12.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(8),
            )
            .width(Length::Fill)
            .padding(16)
            .style(move |_| flat_surface(p.bg_paper, 16.0.into())),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding::from([12, 14]))
        .into()
    } else {
        let mut stream = column![].spacing(10).width(Length::Fill);
        let start = app.code_chat.blocks.len().saturating_sub(36);
        for blk in &app.code_chat.blocks[start..] {
            match blk {
                TranscriptBlock::User {
                    text: body,
                    studio_badge,
                    attachments,
                    ..
                } => {
                    stream = stream.push(view_companion_user(
                        app,
                        body,
                        studio_badge.as_deref(),
                        attachments,
                        content_w,
                        p,
                        cache,
                    ));
                }
                TranscriptBlock::Tool {
                    meta,
                    status,
                    ..
                } => {
                    let is_err = status == "error";
                    let short_sum: String = if meta.summary.chars().count() > 28 {
                        format!("{}…", meta.summary.chars().take(27).collect::<String>())
                    } else {
                        meta.summary.clone()
                    };
                    stream = stream.push(
                        container(
                            row![
                                tool_icon_badge(meta.icon, app.tone.is_dark(), is_err),
                                text(meta.title.clone())
                                    .size(11.5)
                                    .font(semibold_font())
                                    .shaping(text::Shaping::Advanced)
                                    .color(if is_err { coral } else { ink1 }),
                                text(short_sum)
                                    .size(11.0)
                                    .font(mono_font())
                                    .color(ink3),
                            ]
                            .spacing(6)
                            .align_y(Alignment::Center),
                        )
                        .padding([5, 8])
                        .width(Length::Fill)
                        .style(move |_| flat_surface(p.bg_paper, 10.0.into())),
                    );
                }
                TranscriptBlock::Assistant { seq, question: Some(question), .. } => {
                    stream = stream.push(crate::views::chat::view_user_question(app, PermissionTarget::CodeChat, *seq, question, p));
                }
                TranscriptBlock::Assistant { text: body, .. } if !body.trim().is_empty() => {
                    stream = stream.push(render_markdown(
                        body,
                        content_w,
                        p,
                        cache,
                        MarkdownMedia { workspace: &ws, document: None, visual_cache: Some(&app.visual_cache_paths), task_id: app.code_chat.task_id.as_deref() },
                        |code| Message::CopyToClipboard(code, "已复制代码".into()),
                        Message::OpenLink,
                    ));
                }
                _ => {}
            }
        }
        for pending in app.visible_pending(PermissionTarget::CodeChat) {
            stream = stream.push(view_companion_user(
                app,
                &pending.body,
                pending.badge.as_deref(),
                &pending.attachments,
                content_w,
                p,
                cache,
            ));
        }
        if running {
            stream = stream.push(
                row![
                    leaf_dot(6.0, brand),
                    text("AI 正在思考并执行…")
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        }
        container(paper_scroll(stream, p).anchor_bottom().height(Length::Fill).width(Length::Fill))
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(Padding::from([8, 14]))
            .into()
    };

    // 4. Footer: Full Main-Composer Capabilities (shared `views::ui` components!)
    let mut footer_col = column![].spacing(7).width(Length::Fill);
    if let Some(queue) = crate::views::chat::view_prompt_queue(app, PermissionTarget::CodeChat, content_w, p, cache) {
        footer_col = footer_col.push(queue);
    }

    if let Some(ctx) = app.active_studio_context() {
        let ctx_id = ctx.id.clone();
        let detail_short: String = if ctx.detail.chars().count() > 26 {
            format!("{}…", ctx.detail.chars().take(25).collect::<String>())
        } else {
            ctx.detail.clone()
        };
        footer_col = footer_col.push(
            container(
                row![
                    leaf_dot(5.5, brand),
                    text(format!("{} · {}", ctx.badge, detail_short))
                        .size(11.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                    space::horizontal(),
                    button(ui_icon(UiIcon::Close, 11.5, brand_deep))
                        .padding([2, 4])
                        .style(ghost_button(brand_deep, ink1))
                        .on_press(Message::CodeChatDismissContext(ctx_id)),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([5, 10])
            .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
        );
    }

    // Popover A: Shared 3-Mode Permission Picker (single source of truth with Main Composer)
    if app.code_chat.perm_menu_open {
        footer_col = footer_col.push(view_permission_popover(
            app,
            PermissionTarget::CodeChat,
            Message::CodeChatTogglePermMenu,
            true,
            p,
        ));
    }

    // Popover B: Model & Per-Model Reasoning Effort now renders as floating top-level popover (`view_model_picker_overlay`)!

    // Composer card inner column
    let mut comp_inner = column![].spacing(7);

    // Rich attachments strip (clickable image thumbnails -> ImageLightbox + file chips)
    if !app.code_chat.attachments.is_empty() {
        let ws_root = app.active_workspace();
        let img_gallery: Vec<LightboxItem> = app
            .code_chat
            .attachments
            .iter()
            .filter_map(|ap| {
                if matches!(classify_file_open_kind(ap), FileOpenKind::Image { .. }) {
                    let pbuf = {
                        let raw = std::path::PathBuf::from(ap);
                        if raw.is_file() {
                            raw
                        } else {
                            std::path::PathBuf::from(&ws_root).join(ap)
                        }
                    };
                    if pbuf.is_file() {
                        Some(LightboxItem {
                            title: workspace_basename(ap),
                            subtitle: ap.clone(),
                            path: pbuf,
                            task_id: None,
                        })
                    } else {
                        None
                    }
                } else {
                    None
                }
            })
            .collect();

        let mut arow = row![].spacing(6).align_y(Alignment::Center);
        for (idx, path) in app.code_chat.attachments.iter().enumerate() {
            if let Some(chip) = crate::views::chat::view_copied_file_link(path, Some(Message::CodeChatRemoveAttachment(idx)), p) {
                arow = arow.push(chip);
                continue;
            }
            let name = workspace_basename(path);
            let chip: Element<'a, Message> = match classify_file_open_kind(path) {
                FileOpenKind::Image { is_svg } => {
                    let pbuf = {
                        let raw = std::path::PathBuf::from(path);
                        if raw.is_file() {
                            Some(raw)
                        } else {
                            let j = std::path::PathBuf::from(&ws_root).join(path);
                            j.is_file().then_some(j)
                        }
                    };
                    let thumb: Element<'a, Message> = match &pbuf {
                        Some(pb) if is_svg => svg(svg::Handle::from_path(pb))
                            .width(Length::Fixed(40.0))
                            .height(Length::Fixed(40.0))
                            .content_fit(ContentFit::Contain)
                            .into(),
                        Some(pb) => image(image::Handle::from_path(pb))
                            .width(Length::Fixed(42.0))
                            .height(Length::Fixed(42.0))
                            .content_fit(ContentFit::Contain)
                            .into(),
                        None => material_file_icon(path, 22.0),
                    };
                    let lb_idx = pbuf
                        .as_ref()
                        .and_then(|pb| img_gallery.iter().position(|g| &g.path == pb))
                        .unwrap_or(0);
                    let mut img_btn = button(
                        container(thumb)
                            .width(Length::Fixed(44.0))
                            .height(Length::Fixed(44.0))
                            .align_x(Alignment::Center)
                            .align_y(Alignment::Center),
                    )
                    .padding(0)
                    .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 8.0.into()));
                    if !img_gallery.is_empty() {
                        img_btn = img_btn.on_press(Message::OpenLightbox {
                            items: img_gallery.clone(),
                            index: lb_idx,
                        });
                    }
                    row![
                        img_btn,
                        button(ui_icon(UiIcon::Close, 10.0, ink3))
                            .padding(2)
                            .style(ghost_button(ink3, coral))
                            .on_press(Message::CodeChatRemoveAttachment(idx)),
                    ]
                    .spacing(2)
                    .align_y(Alignment::Start)
                    .into()
                }
                _ => container(
                    row![
                        material_file_icon(path, 16.0),
                        text(truncate_tab_label(&name, 16))
                            .size(11.0)
                            .font(semibold_font())
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(ink1),
                        button(ui_icon(UiIcon::Close, 10.0, ink3))
                            .padding(2)
                            .style(ghost_button(ink3, coral))
                            .on_press(Message::CodeChatRemoveAttachment(idx)),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .padding([5, 8])
                .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into()))
                .into(),
            };
            arow = arow.push(chip);
        }
        comp_inner = comp_inner.push(
            scrollable(arow)
                .direction(scrollable::Direction::Horizontal(
                    scrollable::Scrollbar::new().width(3.0).scroller_width(3.0),
                ))
                .width(Length::Fill),
        );
    }

    // Multi-line `text_editor` (Enter = Send, Shift+Enter = Newline, Ctrl+V = Paste images/files/text)
    let line_count = app.code_chat.draft.lines().count().max(1);
    let editor_h = (22.0 + (line_count as f32).min(4.5) * 19.0).clamp(42.0, 108.0);
    let has_content =
        !app.code_chat.draft.trim().is_empty() || !app.code_chat.attachments.is_empty();
    let placeholder = if app.active_studio_context().is_some() {
        "围绕当前视图上下文提问，Shift+Enter 换行，Enter 发送…"
    } else {
        "输入需求或粘贴图片/文件，Shift+Enter 换行，Enter 发送…"
    };

    let side_editor = text_editor(&app.code_chat.draft_editor)
        .placeholder(placeholder)
        .on_action(Message::CodeChatEditorAction)
        .key_binding(move |kp| {
            if matches!(
                kp.key.as_ref(),
                iced::keyboard::Key::Named(iced::keyboard::key::Named::Enter)
            ) && !kp.modifiers.shift()
                && !kp.modifiers.control()
                && !kp.modifiers.alt()
                && !kp.modifiers.logo()
            {
                return Some(text_editor::Binding::Custom(if running && has_content {
                    Message::CodeChatInterjectPrompt
                } else {
                    Message::CodeChatSend
                }));
            }
            if matches!(
                kp.key.as_ref(),
                iced::keyboard::Key::Character("v" | "V")
            ) && (kp.modifiers.control() || kp.modifiers.logo())
                && !kp.modifiers.alt()
            {
                return Some(text_editor::Binding::Custom(Message::ComposerPaste));
            }
            text_editor::Binding::from_key_press(kp)
        })
        .height(Length::Fixed(editor_h))
        .size(12.5)
        .font(ui_font())
        .padding([4, 2])
        .style(move |_theme, _status| text_editor::Style {
            background: Background::Color(Color::TRANSPARENT),
            border: Border {
                color: Color::TRANSPARENT,
                width: 0.0,
                radius: 0.0.into(),
            },
            placeholder: ink3,
            value: ink1,
            selection: p.brand_soft,
        });
    comp_inner = comp_inner.push(side_editor);

    // Single-Row Footer Toolbar using shared `views::ui` components
    let attach_btn = button(ui_icon(UiIcon::Plus, 13.5, ink2))
        .padding([4, 6])
        .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 8.0.into()))
        .on_press(Message::CodeChatPickAttachment);

    let perm_btn = view_permission_button(
        app,
        PermissionTarget::CodeChat,
        Message::CodeChatTogglePermMenu,
        true,
        p,
    );

    let model_max_chars = if running && has_content {
        9
    } else if panel_w < 400.0 {
        11
    } else {
        15
    };
    let model_btn = view_model_trigger(
        app,
        PermissionTarget::CodeChat,
        ModelPickerTarget::CodeChat,
        model_max_chars,
        running && has_content,
        true,
        p,
    );

    let send_enabled = has_content && !app.code_chat.sending;
    let mut toolbar_row = row![attach_btn, perm_btn, model_btn, space::horizontal()]
        .spacing(5)
        .align_y(Alignment::Center);

    if running && has_content {
        toolbar_row = toolbar_row.push(view_queue_interject_btns(
            Message::CodeChatQueuePrompt,
            Message::CodeChatInterjectPrompt,
            p,
        ));
    }

    toolbar_row = toolbar_row.push(view_send_or_stop_btn(
        running,
        send_enabled,
        Message::CodeChatStop,
        Message::CodeChatSend,
        28.0,
        p,
    ));
    comp_inner = comp_inner.push(toolbar_row);

    let composer_card = container(comp_inner)
        .width(Length::Fill)
        .padding(Padding::from([10, 12]))
        .style(move |_| flat_surface(p.bg_paper, composer_radius()));

    footer_col = footer_col.push(composer_card);

    let footer = container(footer_col)
        .width(Length::Fill)
        .padding(Padding {
            top: 4.0,
            right: 14.0,
            bottom: 14.0,
            left: 14.0,
        });

    container(
        column![header, sub_bar, center_body, footer]
            .spacing(4)
            .height(Length::Fill),
    )
    .width(Length::Fixed(panel_w))
    .height(Length::Fill)
    .style(move |_| flat_surface(p.bg_tint_panel, 0.0.into()))
    .into()
}

