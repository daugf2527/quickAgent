//! VS Code-style right-click context menu for the code editor canvas.

use crate::state::{AppRuntime, EditorMessage, Message};
use crate::theme::{Palette, flat_button, flat_surface, rgba};
use crate::views::{mono_font, ui_font};
use iced::widget::{button, column, container, mouse_area, pin, row, space, text};
use iced::{Alignment, Border, Color, Element, Length, Point, Shadow, Vector, mouse};
use qa_editor_core::CodeEditorAction;

const MENU_WIDTH: f32 = 236.0;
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

pub fn view_code_context_menu<'a>(
    app: &'a AppRuntime,
    p: Palette,
) -> Option<Element<'a, Message>> {
    let ctx = app.editor.code_context_menu.as_ref()?;
    let pane = ctx.pane;
    let (ink1, ink3, brand_deep) = (rgba(p.ink_1), rgba(p.ink_3), rgba(p.brand_deep));
    let div_c = rgba(p.ink_4).scale_alpha(0.18);

    let item = |label: &'static str, hint: &'static str, accent: bool, msg: Message| -> Element<'a, Message> {
        let fg = if accent { brand_deep } else { ink1 };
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
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, fg, 6.0.into()))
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

    let act = |action: CodeEditorAction| {
        Message::Editor(EditorMessage::CodeAction { pane, action })
    };

    let rows: Vec<Element<'a, Message>> = vec![
        item("转到定义", "F12", false, Message::Editor(EditorMessage::LspGotoDefinition)),
        item("查找所有引用", "Shift+F12", false, Message::Editor(EditorMessage::LspFindReferences)),
        item("查看类型与文档", "", false, Message::Editor(EditorMessage::LspHoverAtCursor)),
        divider(),
        item("选中所有匹配项", "Ctrl+Shift+L", false, act(CodeEditorAction::SelectAllOccurrences)),
        item("切换行注释", "Ctrl+/", false, act(CodeEditorAction::ToggleLineComment)),
        item("格式化文档", "Shift+Alt+F", false, Message::Editor(EditorMessage::LspFormatDocument)),
        divider(),
        item("折叠当前代码块", "Ctrl+Shift+[", false, act(CodeEditorAction::FoldAtCursor)),
        item("展开全部代码块", "", false, Message::Editor(EditorMessage::UnfoldAll)),
        divider(),
        item("发送到 AI 对话", "Ctrl+L", true, Message::Editor(EditorMessage::AskAiAboutSelection)),
    ];

    let est_h = 8.0 * ROW_H + 3.0 * DIV_H + PAD * 2.0 + 4.0;
    let anchor = if app.image_menu_anchor != Point::ORIGIN {
        app.image_menu_anchor
    } else {
        Point::new(ctx.x, ctx.y)
    };
    let at = menu_position(anchor, est_h, app.window_width, app.window_height);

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
            .on_press(Message::Editor(EditorMessage::CloseCodeContextMenu))
            .on_right_press(Message::Editor(EditorMessage::CloseCodeContextMenu))
            .on_scroll(|_| Message::Editor(EditorMessage::CloseCodeContextMenu))
            .interaction(mouse::Interaction::Idle)
            .into(),
    )
}
