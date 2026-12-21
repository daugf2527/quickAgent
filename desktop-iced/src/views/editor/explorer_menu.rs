//! VS Code / Cursor-style floating right-click context menu for the Workspace File Explorer.

use crate::state::{AppRuntime, EditorMessage, Message, TreeContextMenuTarget};
use crate::theme::{Palette, flat_button, flat_surface, rgba};
use crate::views::{mono_font, ui_font};
use iced::widget::{button, column, container, mouse_area, pin, row, space, text};
use iced::{Alignment, Border, Color, Element, Length, Point, Shadow, Vector, mouse};

const MENU_WIDTH: f32 = 222.0;
const ROW_H: f32 = 28.0;
const DIV_H: f32 = 9.0;
const PAD: f32 = 5.0;

fn menu_position(anchor: Point, est_height: f32, win_w: f32, win_h: f32) -> Point {
    let fit = |at: f32, size: f32, limit: f32| {
        let pos = if at + size + 10.0 <= limit {
            at + 4.0
        } else {
            at - size - 4.0
        };
        pos.clamp(6.0, (limit - size - 6.0).max(6.0))
    };
    Point::new(
        fit(anchor.x, MENU_WIDTH, win_w),
        fit(anchor.y, est_height, win_h),
    )
}

fn parent_dir_of(path: &str, is_dir: bool) -> String {
    if is_dir {
        path.to_owned()
    } else {
        path.rsplit_once('/').map_or(String::new(), |(d, _)| d.to_owned())
    }
}

pub fn view_tree_context_menu<'a>(
    app: &'a AppRuntime,
    p: Palette,
) -> Option<Element<'a, Message>> {
    let target: &TreeContextMenuTarget = app.editor.tree_context_menu.as_ref()?;
    let (ink1, ink3, coral) = (rgba(p.ink_1), rgba(p.ink_3), rgba(p.coral));
    let div_c = rgba(p.ink_4).scale_alpha(0.18);
    let path = target.path.clone();
    let is_dir = target.is_dir;
    let parent_dir = parent_dir_of(&path, is_dir);

    let item = |label: &'static str,
                hint: &'static str,
                danger: bool,
                msg: Message|
     -> Element<'a, Message> {
        let fg = if danger { coral } else { ink1 };
        let hover_bg = if danger { p.coral_soft } else { p.bg_tint_hover };
        let mut r = row![
            text(label)
                .size(12.0)
                .font(ui_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(fg),
            space::horizontal(),
        ]
        .spacing(12)
        .align_y(Alignment::Center)
        .width(Length::Fill);
        if !hint.is_empty() {
            r = r.push(
                text(hint)
                    .size(10.5)
                    .font(mono_font())
                    .wrapping(text::Wrapping::None)
                    .color(ink3),
            );
        }
        button(r)
            .width(Length::Fill)
            .height(Length::Fixed(ROW_H))
            .padding([4, 10])
            .style(flat_button(Color::TRANSPARENT, hover_bg, fg, 6.0.into()))
            .on_press(msg)
            .into()
    };

    let divider = || -> Element<'a, Message> {
        container(
            container(space())
                .width(Length::Fill)
                .height(Length::Fixed(1.0))
                .style(move |_| flat_surface(div_c, 0.0.into())),
        )
        .padding([4, 6])
        .width(Length::Fill)
        .into()
    };

    let mut rows: Vec<Element<'a, Message>> = Vec::new();
    let mut row_count = 0usize;
    let mut div_count = 0usize;

    if is_dir {
        rows.push(item(
            "新建文件…",
            "",
            false,
            Message::Editor(EditorMessage::StartNewFile(parent_dir.clone())),
        ));
        rows.push(item(
            "新建文件夹…",
            "",
            false,
            Message::Editor(EditorMessage::StartNewFolder(parent_dir.clone())),
        ));
        rows.push(item(
            "在文件管理器中定位",
            "",
            false,
            Message::Editor(EditorMessage::RevealInSystemExplorer(path.clone())),
        ));
        row_count += 3;
    } else {
        rows.push(item(
            "在侧边分屏打开",
            "Ctrl+\\",
            false,
            Message::Editor(EditorMessage::OpenFileToSide(path.clone())),
        ));
        rows.push(item(
            "添加到 AI 对话",
            "Ctrl+L",
            false,
            Message::Editor(EditorMessage::AddFileToAiChat(path.clone())),
        ));
        rows.push(item(
            "在文件管理器中定位",
            "",
            false,
            Message::Editor(EditorMessage::RevealInSystemExplorer(path.clone())),
        ));
        row_count += 3;
    }

    rows.push(divider());
    div_count += 1;

    rows.push(item(
        "复制路径",
        "",
        false,
        Message::Editor(EditorMessage::CopyTreePath {
            path: path.clone(),
            relative: false,
        }),
    ));
    rows.push(item(
        "复制相对路径",
        "",
        false,
        Message::Editor(EditorMessage::CopyTreePath {
            path: path.clone(),
            relative: true,
        }),
    ));
    row_count += 2;

    if !is_dir {
        rows.push(divider());
        div_count += 1;
        rows.push(item(
            "在此目录新建文件…",
            "",
            false,
            Message::Editor(EditorMessage::StartNewFile(parent_dir.clone())),
        ));
        rows.push(item(
            "在此目录新建文件夹…",
            "",
            false,
            Message::Editor(EditorMessage::StartNewFolder(parent_dir)),
        ));
        row_count += 2;
    }

    rows.push(divider());
    div_count += 1;

    rows.push(item(
        "重命名…",
        "F2",
        false,
        Message::Editor(EditorMessage::StartRename(path.clone())),
    ));
    rows.push(item(
        "删除",
        "Del",
        true,
        Message::Editor(EditorMessage::RequestDeleteEntry(path, is_dir)),
    ));
    row_count += 2;

    let est_h = row_count as f32 * ROW_H + div_count as f32 * DIV_H + PAD * 2.0 + 4.0;
    let at = menu_position(app.image_menu_anchor, est_h, app.window_width, app.window_height);

    let menu = container(column(rows).spacing(1))
        .padding(PAD)
        .width(Length::Fixed(MENU_WIDTH))
        .style(move |_| container::Style {
            background: Some(p.bg_paper.into()),
            border: Border {
                color: rgba(p.ink_4).scale_alpha(0.28),
                width: 1.0,
                radius: 10.0.into(),
            },
            shadow: Shadow {
                color: Color::BLACK.scale_alpha(0.16),
                offset: Vector::new(0.0, 6.0),
                blur_radius: 18.0,
            },
            ..Default::default()
        });

    Some(
        mouse_area(pin(menu).x(at.x).y(at.y))
            .on_press(Message::Editor(EditorMessage::CloseTreeContextMenu))
            .on_right_press(Message::Editor(EditorMessage::CloseTreeContextMenu))
            .on_scroll(|_| Message::Editor(EditorMessage::CloseTreeContextMenu))
            .interaction(mouse::Interaction::Idle)
            .into(),
    )
}
