use crate::icons::{
    UiIcon, material_file_icon, ui_icon,
};
use crate::kernel::{
    FileOpenKind, classify_file_open_kind, resolve_preview_image_path, workspace_basename,
};
use crate::markdown_view::MarkdownMedia;
use crate::state::*;
use crate::text_cache::MacTextCache;
use crate::theme::*;
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use crate::widgets::{context_ring, leaf_dot};
use iced::keyboard::{Key, key::Named};
use iced::widget::{
    Id, button, column, container, image, row, space, stack, svg, text, text_editor,
    tooltip,
};
use iced::{Alignment, Background, Border, Color, ContentFit, Element, Length, Padding};

use super::{truncate_single_line, view_copied_file_link, view_user_attachments};
use crate::views::ui::{view_model_trigger, view_permission_button, view_permission_popover};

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

pub(super) fn composer_tip<'a, M: 'a>(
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

pub(crate) fn view_user_text<'a>(
    body: &str, width: f32, p: Palette, cache: &MacTextCache, workspace: &str,
) -> iced::widget::Column<'a, Message> {
    let (message, links) = crate::kernel::split_copied_file_links(body);
    let mut content = column![].spacing(5);
    for token in links {
        if let Some(chip) = view_copied_file_link(&token, None, p) {
            content = content.push(chip);
        }
    }
    if !message.trim().is_empty() {
        content = content.push(crate::markdown_view::render_user_message(
            &message, width, p, cache, MarkdownMedia { workspace: workspace, document: None, visual_cache: None, task_id: None },
            |code| Message::CopyToClipboard(code, "已复制代码块".into()), Message::OpenLink,
        ));
    }
    content
}

pub(crate) fn view_prompt_queue<'a>(
    app: &AppRuntime, target: PermissionTarget, width: f32, p: Palette, cache: &MacTextCache,
) -> Option<Element<'a, Message>> {
    let queue = app.prompt_queue(target)?;
    if queue.items.is_empty() {
        return None;
    }
    let ink = rgba(p.ink_1);
    let muted = rgba(p.ink_3);
    let action = |icon, label: &str, msg, id: String| -> Element<'a, Message> {
        container(composer_tip(
            button(ui_icon(icon, 14.0, muted)).width(26).height(26).padding(5)
                .style(ghost_button(muted, ink)).on_press_maybe(msg),
            label.to_owned(), p,
        )).id(Id::from(id)).into()
    };
    let toggle = Message::QueueAction(target, QueueAction::Toggle);
    let title = button(row![
        text(format!("排队消息 {}", queue.items.len())).size(12).font(semibold_font()).shaping(text::Shaping::Advanced),
        text(if queue.paused { "等待手动发送" } else { "本轮结束后发送" })
            .size(10.5).color(muted).shaping(text::Shaping::Advanced),
        space::horizontal(),
        ui_icon(if queue.collapsed { UiIcon::ArrowRight } else { UiIcon::ChevronDown }, 12.0, muted),
    ].spacing(8).align_y(Alignment::Center)).padding([3, 7]).width(Length::Fill)
        .style(ghost_button(ink, ink)).on_press(toggle);
    let mut panel = column![title].spacing(6);
    if !queue.collapsed {
        let mut entries = column![].spacing(6).width(Length::Fill);
        let is_busy = match target {
            PermissionTarget::Main => app.sending || app.loading_task,
            PermissionTarget::CodeChat => app.code_chat.sending,
        } || app.permission_saving(target);
        for (index, item) in queue.items.iter().enumerate() {
            let body_width = (width - 120.0).max(110.0);
            let mut message = column![].spacing(6).width(Length::Fill);
            let mut paths = Vec::new();
            for path in &item.attachments {
                if let Some(chip) = view_copied_file_link(path, None, p) {
                    message = message.push(chip);
                } else {
                    paths.push(crate::kernel::UserAttachmentInfo {
                        name: workspace_basename(path),
                        is_image: matches!(classify_file_open_kind(path), FileOpenKind::Image { .. }),
                        attachment_id: String::new(), local_path: Some(path.into()),
                    });
                }
            }
            if !paths.is_empty() {
                message = message.push(view_user_attachments(app, app.permission_task(target), &paths, body_width, p));
            }
            let workspace = app.composer_task(target).and_then(|task| task.workspace.clone())
                .unwrap_or_else(|| app.active_workspace());
            message = message.push(view_user_text(&item.text, body_width, p, cache, &workspace));
            let controls = row![
                action(UiIcon::ArrowRight, "立即发送 / 插话", (!is_busy).then_some(Message::QueueAction(target, QueueAction::Send(index))), format!("queue-send-{index}")),
                action(UiIcon::Pencil, "撤回编辑", Some(Message::QueueAction(target, QueueAction::Edit(index))), format!("queue-edit-{index}")),
                action(UiIcon::Trash, "删除排队消息", Some(Message::QueueAction(target, QueueAction::Delete(index))), format!("queue-delete-{index}")),
            ].spacing(2);
            entries = entries.push(container(row![message, controls].spacing(6).align_y(Alignment::Start))
                .id(Id::from(format!("queued-message-{index}")))
                .padding([8, 10]).width(Length::Fill).style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())));
        }
        panel = panel.push(container(paper_scroll(entries, p).height(Length::Shrink)).max_height(230));
    }
    Some(container(panel).padding([6, 9]).width(Length::Fill).style(move |_| container::Style {
        background: Some(Background::Color(p.bg_paper)),
        border: Border { color: p.bg_tint_hover, width: 1.0, radius: 12.0.into() },
        ..Default::default()
    }).into())
}

pub(super) fn view_composer<'a>(
    app: &'a AppRuntime,
    p: Palette,
    placeholder: &'a str,
    cache: &MacTextCache,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let ochre = rgba(p.ochre);

    let mut stack_col = column![].spacing(8);

    if let Some(queue) = view_prompt_queue(app, PermissionTarget::Main, app.center_content_width(), p, cache) {
        stack_col = stack_col.push(queue);
    }

    if !app.is_active_running()
        && !app.sending
        && app
            .active_task()
            .is_some_and(|t| t.status == "interrupted")
    {
        stack_col = stack_col.push(
            container(
                row![
                    leaf_dot(7.0, ochre),
                    text("任务已中断（进程重启或连接中断）· 可直接发送消息继续，或点击右侧一键续跑")
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    space::horizontal(),
                    button(
                        text("继续执行")
                            .size(11.0)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(Color::WHITE),
                    )
                    .padding([4, 12])
                    .style(flat_button(brand, brand_deep, Color::WHITE, 999.0.into()))
                    .on_press(Message::ResumeInterruptedTask),
                ]
                .spacing(8)
                .align_y(Alignment::Center)
                .width(Length::Fill),
            )
            .width(Length::Fill)
            .padding([8, 12])
            .style(move |_| flat_surface(p.ochre_soft, 14.0.into())),
        );
    }

    if let Some(ext) = app.visible_external_studio_context() {
        let plugin_id = ext.plugin_id.clone();
        stack_col = stack_col.push(
            container(
                row![
                    container(
                        text(ext.badge.clone())
                            .size(10.5)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    )
                    .padding([2, 8])
                    .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
                    text(truncate_single_line(&ext.detail, 56))
                        .size(11.5)
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    space::horizontal(),
                    text("将随消息附带")
                        .size(10.5)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                    button(
                        text("×")
                            .size(12.0)
                            .font(semibold_font())
                            .color(ink2),
                    )
                    .padding([1, 6])
                    .style(flat_button(
                        Color::TRANSPARENT,
                        p.bg_tint_hover,
                        ink1,
                        999.0.into(),
                    ))
                    .on_press(Message::DismissExternalStudioContext(plugin_id)),
                ]
                .spacing(8)
                .align_y(Alignment::Center)
                .width(Length::Fill),
            )
            .width(Length::Fill)
            .padding([6, 10])
            .style(move |_| flat_surface(p.bg_tint_solid, 12.0.into())),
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

    // 3. Shared 3-mode PermissionPicker popover (`工作区操作权限`: ask / auto_review / full_access)
    if app.perm_menu_open {
        stack_col = stack_col.push(view_permission_popover(
            app,
            PermissionTarget::Main,
            Message::TogglePermMenu,
            false,
            p,
        ));
    }

    // 4. ModelSelect now renders as a floating top-level popover (`view_model_picker_overlay`)!

    // 4b. G08 Hero-mode workspace selector row + dropdown (exact React `Composer.tsx:485-531`)
    if app.sidebar_mode == SidebarMode::Code && (app.hero_mode || app.active_task_id.is_none()) {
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
            if let Some(chip) = view_copied_file_link(path, Some(Message::RemoveAttachment(idx)), p) {
                arow = arow.push(chip);
                continue;
            }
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

    let perm_btn = view_permission_button(
        app,
        PermissionTarget::Main,
        Message::TogglePermMenu,
        false,
        p,
    );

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

    let model_btn = view_model_trigger(
        app,
        PermissionTarget::Main,
        ModelPickerTarget::Main,
        if narrow_composer { 14 } else { 40 },
        false,
        narrow_composer,
        p,
    );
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

pub(super) fn attachment_type_label(path: &str) -> String {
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

