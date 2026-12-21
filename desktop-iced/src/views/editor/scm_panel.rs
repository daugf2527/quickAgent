//! Lightweight VS Code-style Source Control (Git) view inside the Editor left sidebar.
//! Reuses `app.git` snapshot & `Message::Git*` handlers while linking to the full Git Dock.

use crate::icons::{UiIcon, material_file_icon, ui_icon};
use crate::kernel::workspace_basename;
use crate::state::{ActiveDock, AppRuntime, EditorMessage, Message};
use crate::theme::{Palette, borderless_input, flat_button, flat_surface, paper_scroll, rgba};
use crate::views::{mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, row, space, text, text_input};
use iced::{Alignment, Color, Element, Length};

fn scm_badge(code: &str, p: Palette) -> (&str, Color) {
    let c = code.trim();
    if c.contains('?') {
        ("U", Color::from_rgb8(37, 99, 235))
    } else if c.contains('A') {
        ("A", rgba(p.brand))
    } else if c.contains('D') {
        ("D", rgba(p.coral))
    } else if c.contains('R') {
        ("R", rgba(p.brand_deep))
    } else {
        ("M", rgba(p.ochre))
    }
}

fn view_scm_file_row<'a>(
    entry: &'a crate::kernel::GitStatusEntry,
    staged: bool,
    p: Palette,
) -> Element<'a, Message> {
    let (ink1, ink2, ink3, brand_deep) = (
        rgba(p.ink_1),
        rgba(p.ink_2),
        rgba(p.ink_3),
        rgba(p.brand_deep),
    );
    let (badge, color) = scm_badge(&entry.code, p);
    let name = workspace_basename(&entry.path);
    let dir = entry.path.rsplit_once('/').map_or("", |(d, _)| d);

    let mut r = row![
        button(
            row![
                material_file_icon(&entry.path, 14.0),
                container(
                    row![
                        text(name)
                            .size(11.5)
                            .font(ui_font())
                            .wrapping(text::Wrapping::None)
                            .color(ink1),
                        text(dir)
                            .size(9.8)
                            .font(mono_font())
                            .wrapping(text::Wrapping::None)
                            .color(ink3),
                    ]
                    .spacing(5)
                    .align_y(Alignment::Center),
                )
                .width(Length::Fill)
                .clip(true),
                text(badge).size(10.0).font(mono_font()).color(color),
            ]
            .spacing(5)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        )
        .width(Length::Fill)
        .padding([4, 6])
        .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 5.0.into()))
        .on_press(Message::Editor(EditorMessage::OpenGitDiffTab {
            path: entry.path.clone(),
            staged,
        })),
    ]
    .spacing(2)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    if !staged {
        r = r.push(
            button(text("↗").size(10.5).font(mono_font()).color(ink3))
                .padding([2, 5])
                .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 5.0.into()))
                .on_press(Message::PreviewFile(entry.path.clone())),
        );
    }

    r.push(
        button(
            text(if staged { "−" } else { "+" })
                .size(12.0)
                .font(mono_font())
                .color(if staged { ink2 } else { brand_deep }),
        )
        .padding([2, 6])
        .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 5.0.into()))
        .on_press(if staged {
            Message::GitUnstageFile(entry.path.clone())
        } else {
            Message::GitStageFile(entry.path.clone())
        }),
    )
    .into()
}

pub fn view_scm_sidebar_tab<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let (ink1, ink2, ink3) = (rgba(p.ink_1), rgba(p.ink_2), rgba(p.ink_3));
    let (brand, brand_deep) = (rgba(p.brand), rgba(p.brand_deep));

    let snap = app.git.snapshot.as_ref();
    let branch_text = snap
        .map(|s| {
            if s.ahead > 0 || s.behind > 0 {
                format!("⎇ {}  ↑{} ↓{}", s.branch, s.ahead, s.behind)
            } else {
                format!("⎇ {}", s.branch)
            }
        })
        .or_else(|| app.editor.git_branch.as_ref().map(|b| format!("⎇ {b}")))
        .unwrap_or_else(|| "⎇ 未加载仓库".into());

    let top_bar = row![
        text(branch_text)
            .size(11.0)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(ink1),
        space::horizontal(),
        button(ui_icon(UiIcon::Rewind, 12.0, ink2))
            .padding([3, 5])
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 5.0.into()))
            .on_press(Message::LoadGit),
        button(
            text("图谱 ↗")
                .size(10.2)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(brand_deep),
        )
        .padding([3, 6])
        .style(flat_button(p.brand_soft, p.bg_tint_hover, ink1, 5.0.into()))
        .on_press(Message::SelectDock(ActiveDock::Git)),
    ]
    .spacing(4)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let commit_box = column![
        text_input("输入提交说明，按 Enter 提交…", &app.git.commit_message)
            .size(11.5)
            .padding([5, 8])
            .style(borderless_input(p))
            .on_input(Message::GitCommitMsgChanged)
            .on_submit(Message::GitCommitSubmit),
        row![
            button(
                text("提交 (Commit)")
                    .size(11.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(p.brand_ink),
            )
            .width(Length::Fill)
            .padding([5, 10])
            .style(flat_button(brand, brand_deep, p.brand_ink, 6.0.into()))
            .on_press(Message::GitCommitSubmit),
            button(
                text("全部暂存")
                    .size(10.5)
                    .font(ui_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding([5, 8])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 6.0.into()))
            .on_press(Message::GitStageAll),
        ]
        .spacing(4)
        .align_y(Alignment::Center),
    ]
    .spacing(5)
    .width(Length::Fill);

    let mut list = column![].spacing(4).width(Length::Fill);
    if app.git.loading && snap.is_none() {
        list = list.push(
            container(
                text("正在加载 Git 变更…")
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .padding([8, 6]),
        );
    } else if let Some(s) = snap {
        let staged: Vec<_> = s.status.iter().filter(|e| e.staged).collect();
        let unstaged: Vec<_> = s.status.iter().filter(|e| e.unstaged).collect();

        if staged.is_empty() && unstaged.is_empty() {
            list = list.push(
                container(
                    text("工作树干净，暂无未提交变更")
                        .size(11.2)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                )
                .padding([12, 8]),
            );
        } else {
            if !staged.is_empty() {
                list = list.push(
                    text(format!("已暂存的更改 ({})", staged.len()))
                        .size(10.2)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                );
                for entry in staged {
                    list = list.push(view_scm_file_row(entry, true, p));
                }
            }

            if !unstaged.is_empty() {
                list = list.push(
                    text(format!("更改 ({})", unstaged.len()))
                        .size(10.2)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                );
                for entry in unstaged {
                    list = list.push(view_scm_file_row(entry, false, p));
                }
            }
        }
    } else {
        list = list.push(
            container(
                button(
                    text("加载 Git 状态")
                        .size(11.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                )
                .padding([5, 10])
                .style(flat_button(p.brand_soft, p.bg_tint_hover, ink1, 6.0.into()))
                .on_press(Message::LoadGit),
            )
            .padding([10, 6]),
        );
    }

    column![
        top_bar,
        commit_box,
        container(paper_scroll(list, p).width(Length::Fill).height(Length::Fill))
            .padding([4, 2])
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid.scale_alpha(0.35), 8.0.into())),
    ]
    .spacing(7)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}
