use crate::icons::{UiIcon, ui_icon};
use crate::kernel::{same_workspace_path, strip_verbatim_prefix, workspace_basename};
use crate::state::{AppRuntime, ConfirmAction, ConfirmDialogState, Message, ModalKind, PermissionTarget, SessionSwitch};
use crate::theme::{Palette, capsule_cut_radius, flat_button, flat_surface, ghost_button, paper_scroll, rgba};
use crate::views::ui::{view_permission_button, view_permission_popover};
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, row, space, text};
use iced::{Alignment, Color, Element, Length, Padding};

use super::truncate_single_line;

// Vertical @ / / autocomplete listbox (matching React `Composer.tsx`).
pub(super) fn view_composer_completion<'a>(
    draft: &str,
    slash_commands: &[(String, String)],
    file_suggestions: &[String],
    target: PermissionTarget,
    p: Palette,
) -> Option<Element<'a, Message>> {
    if draft.ends_with(char::is_whitespace) {
        return None;
    }
    let last_word = draft.split_whitespace().last()?;
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);

    let mut lcol = column![].spacing(2);
    if let Some(prefix) = last_word.strip_prefix('/') {
        let matches: Vec<&(String, String)> = slash_commands
            .iter()
            .filter(|(cmd, _)| prefix.is_empty() || cmd.contains(prefix))
            .take(6)
            .collect();
        if matches.is_empty() {
            return None;
        }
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
                .on_press(Message::CompleteComposer(target, insert)),
            );
        }
    } else if last_word.starts_with('@') && !file_suggestions.is_empty() {
        for path in file_suggestions.iter().take(6) {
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
                .on_press(Message::CompleteComposer(target, insert)),
            );
        }
    } else {
        return None;
    }

    Some(
        container(lcol)
            .padding(6)
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 16.0.into()))
            .into(),
    )
}

pub(super) fn view_composer_permissions<'a>(
    app: &AppRuntime,
    target: PermissionTarget,
    menu_open: bool,
    p: Palette,
) -> (Option<Element<'a, Message>>, Element<'a, Message>) {
    let compact = target == PermissionTarget::CodeChat;
    let toggle = match target {
        PermissionTarget::Main => Message::TogglePermMenu,
        PermissionTarget::CodeChat => Message::CodeChatTogglePermMenu,
    };
    let popover = menu_open.then(|| view_permission_popover(app, target, toggle.clone(), compact, p));
    let trigger = view_permission_button(app, target, toggle, compact, p);
    (popover, trigger)
}

// New sessions pick a default; existing sessions must explicitly confirm a rebind.
pub(super) fn view_composer_workspace_picker<'a>(
    app: &AppRuntime,
    p: Palette,
) -> (Option<Element<'a, Message>>, Element<'a, Message>) {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let active_ws = app.active_workspace();
    let projects = &app.projects;
    let session = app.switchable_session();
    let blocked = session.is_some() && app.switch_blocked();
    let menu_open = app.workspace_menu_open && !blocked;
    let ws_label = if session.is_some() {
        let name = truncate_single_line(&workspace_basename(&active_ws), 28);
        if app.switching_project.is_some() {
            format!("正在切换项目 · {name}")
        } else if blocked {
            format!("切换项目 · {name}（会话忙碌）")
        } else {
            format!("切换项目 · {name}")
        }
    } else if active_ws.trim().is_empty() {
        "选择项目".to_string()
    } else {
        workspace_basename(&active_ws)
    };

    let dropdown = if menu_open {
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
        if projects.is_empty() {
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
            for prj in projects {
                let is_cur = same_workspace_path(&prj.path, &active_ws);
                let select = if let Some(task) = session {
                    (!is_cur).then(|| Message::RequestConfirm(ConfirmDialogState {
                        title: "切换当前会话的项目？".into(),
                        body: format!("目标路径：{}\n\n保留会话历史，不移动任何文件。后续操作将在新项目中进行。",
                            strip_verbatim_prefix(&prj.path)),
                        confirm_label: "切换项目".into(),
                        action: ConfirmAction::SwitchProject(SessionSwitch {
                            task_id: task.task_id.clone(),
                            old_path: active_ws.clone(),
                            target_path: prj.path.clone(),
                        }),
                    }))
                } else {
                    Some(Message::SelectWorkspace(Some(prj.path.clone())))
                };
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
                        .on_press_maybe(select),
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

        Some(
            container(wcol)
                .padding(Padding::from([12, 14]))
                .width(Length::Fill)
                .style(move |_| flat_surface(p.bg_tint_solid, 18.0.into()))
                .into(),
        )
    } else {
        None
    };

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
        if menu_open {
            p.brand_soft
        } else {
            p.bg_tint_solid
        },
        p.bg_tint_hover,
        ink1,
        capsule_cut_radius(),
    ))
    .on_press_maybe((!blocked).then_some(Message::ToggleWorkspaceMenu));

    let selector = row![ws_pill, space::horizontal()]
        .padding(Padding {
            left: 6.0,
            ..Padding::ZERO
        })
        .align_y(Alignment::Center);
    (dropdown, selector.into())
}
