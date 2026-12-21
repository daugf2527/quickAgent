//! VS Code-style floating right-click context menu for Editor Tabs.

use crate::state::{AppRuntime, EditorMessage, Message};
use crate::theme::{Palette, flat_button, flat_surface, rgba};
use crate::views::{mono_font, ui_font};
use iced::widget::{button, column, container, mouse_area, pin, row, space, text};
use iced::{Alignment, Border, Color, Element, Length, Point, Shadow, Vector, mouse};

const MENU_WIDTH: f32 = 228.0;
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

pub fn view_tab_context_menu<'a>(
    app: &'a AppRuntime,
    p: Palette,
) -> Option<Element<'a, Message>> {
    let menu_state = app.editor.tab_context_menu?;
    let tab = app.open_preview_tabs.get(menu_state.tab_idx)?;
    let idx = menu_state.tab_idx;
    let path = tab.path.clone();
    let is_preview = tab.is_preview;
    let (ink1, ink3) = (rgba(p.ink_1), rgba(p.ink_3));
    let div_c = rgba(p.ink_4).scale_alpha(0.18);

    let item = |label: &'static str, hint: &'static str, msg: Message| -> Element<'a, Message> {
        let mut r = row![
            text(label)
                .size(12.0)
                .font(ui_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink1),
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
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 6.0.into()))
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

    let mut rows: Vec<Element<'a, Message>> = vec![
        item("关闭", "Ctrl+W", Message::ClosePreviewTab(idx)),
        item("关闭其他", "", Message::Editor(EditorMessage::CloseOtherTabs(idx))),
        item("关闭右侧", "", Message::Editor(EditorMessage::CloseTabsToRight(idx))),
        item("关闭已保存", "", Message::Editor(EditorMessage::CloseSavedTabs)),
        item("关闭全部", "", Message::Editor(EditorMessage::CloseAllTabs)),
        divider(),
    ];
    let mut row_count = 5usize;
    let mut div_count = 1usize;

    if is_preview {
        rows.push(item("保持打开（固定标签）", "", Message::Editor(EditorMessage::PinTab(idx))));
        row_count += 1;
    }
    rows.push(item("在侧边分屏打开", "Ctrl+\\", Message::Editor(EditorMessage::OpenFileToSide(path.clone()))));
    rows.push(divider());
    rows.push(item("复制路径", "", Message::Editor(EditorMessage::CopyTreePath { path: path.clone(), relative: false })));
    rows.push(item("复制相对路径", "", Message::Editor(EditorMessage::CopyTreePath { path: path.clone(), relative: true })));
    rows.push(item("在资源管理器中定位", "", Message::Editor(EditorMessage::RevealPathInTree(path.clone()))));
    rows.push(item("在系统文件管理器中显示", "", Message::Editor(EditorMessage::RevealInSystemExplorer(path))));
    row_count += 5;
    div_count += 1;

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
            .on_press(Message::Editor(EditorMessage::CloseTabContextMenu))
            .on_right_press(Message::Editor(EditorMessage::CloseTabContextMenu))
            .on_scroll(|_| Message::Editor(EditorMessage::CloseTabContextMenu))
            .interaction(mouse::Interaction::Idle)
            .into(),
    )
}
