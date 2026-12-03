mod editor;
mod grid;
mod modals;
mod sidebar;

use crate::state::{AppRuntime, DbMessage, DbTabKind, Message};
use crate::theme::{Palette, flat_button, flat_surface, rgba};
use crate::views::semibold_font;
use iced::widget::{Id, button, column, container, row, space, stack, text};
use iced::{Alignment, Element, Length};

pub(crate) fn horizontal_id(tab: u64) -> Id {
    Id::from(format!("db-horizontal-{tab}"))
}
pub(crate) fn vertical_id(tab: u64) -> Id {
    Id::from(format!("db-vertical-{tab}"))
}

fn control<'a>(
    label: impl Into<String>,
    action: Option<DbMessage>,
    p: Palette,
) -> button::Button<'a, Message> {
    button(text(label.into()).size(12).shaping(text::Shaping::Advanced))
        .on_press_maybe(action.map(Message::Db))
        .padding([5, 8])
        .style(flat_button(
            p.bg_paper,
            p.bg_tint_hover,
            rgba(p.ink_1),
            5.0.into(),
        ))
}

fn selected<'a>(
    label: impl Into<String>,
    action: DbMessage,
    p: Palette,
) -> button::Button<'a, Message> {
    control(label, Some(action), p).style(flat_button(
        p.brand_soft,
        p.bg_tint_hover,
        rgba(p.brand_deep),
        5.0.into(),
    ))
}

fn input_style(
    p: Palette,
) -> impl Fn(&iced::Theme, iced::widget::text_input::Status) -> iced::widget::text_input::Style {
    use iced::widget::text_input::{Status, Style};
    move |_, status| Style {
        background: p.bg_paper.into(),
        border: iced::Border {
            color: if matches!(status, Status::Focused { .. }) {
                rgba(p.brand)
            } else {
                rgba(p.ink_4)
            },
            width: 1.0,
            radius: 5.0.into(),
        },
        icon: rgba(p.ink_2),
        placeholder: rgba(p.ink_2),
        value: rgba(p.ink_1),
        selection: p.brand_soft,
    }
}

fn pick_style(
    p: Palette,
) -> impl Fn(&iced::Theme, iced::widget::pick_list::Status) -> iced::widget::pick_list::Style {
    use iced::widget::pick_list::{Status, Style};
    move |_, status| Style {
        background: if status == Status::Active {
            p.bg_paper
        } else {
            p.bg_tint_hover
        }
        .into(),
        border: iced::Border {
            color: rgba(p.ink_4),
            width: 1.0,
            radius: 5.0.into(),
        },
        text_color: rgba(p.ink_1),
        placeholder_color: rgba(p.ink_2),
        handle_color: rgba(p.ink_2),
    }
}

pub fn view_db(app: &AppRuntime, p: Palette) -> Element<'_, Message> {
    use DbMessage::*;
    let db = &app.db;
    let mut tabs = row![].spacing(6).align_y(Alignment::Center);
    for tab in &db.tabs {
        let title = format!(
            "{}{}",
            tab.title,
            if tab.grid.changes() > 0 { " ●" } else { "" }
        );
        let tab_button = if db.active_tab == Some(tab.id) {
            selected(title, Activate(tab.id), p)
        } else {
            control(title, Some(Activate(tab.id)), p)
        };
        tabs = tabs.push(row![tab_button, control("×", Some(Close(tab.id)), p)]);
    }
    let tabbar = row![
        crate::theme::paper_scroll_x(tabs, p).width(Length::Fill),
        selected("+ 新建 SQL 查询", NewSql, p)
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    let header = row![
        button(text("← 返回创作台").size(12).shaping(text::Shaping::Advanced))
            .on_press(Message::SelectDock(crate::state::ActiveDock::Office))
            .padding([5, 8])
            .style(flat_button(
                p.bg_paper,
                p.bg_tint_hover,
                rgba(p.ink_2),
                5.0.into()
            )),
        text("数据库工作台")
            .font(semibold_font())
            .size(19)
            .shaping(text::Shaping::Advanced),
        space::horizontal(),
        control("刷新连接", Some(Connections), p),
        button(text("独立窗口 ↗").size(11).shaping(text::Shaping::Advanced))
            .on_press(Message::OpenPluginNativeUi {
                owner: "db".into(),
                page: "studio-iced".into(),
                file: None
            })
            .style(flat_button(
                p.bg_paper,
                p.bg_tint_hover,
                rgba(p.ink_2),
                5.0.into()
            )),
    ]
    .spacing(8)
    .align_y(Alignment::Center);
    let mut center = column![header, tabbar]
        .spacing(10)
        .padding(12)
        .width(Length::Fill)
        .height(Length::Fill);
    if let Some(error) = db.error.as_ref().or_else(|| db.tab()?.error.as_ref()) {
        center = center.push(
            text(error)
                .size(12)
                .color(rgba(p.coral))
                .shaping(text::Shaping::Advanced),
        );
    } else if let Some(notice) = &db.notice {
        center = center.push(
            text(notice)
                .size(12)
                .color(rgba(p.brand_deep))
                .shaping(text::Shaping::Advanced),
        );
    }
    if let Some(tab) = db.tab() {
        center = center.push(match tab.kind {
            DbTabKind::Sql | DbTabKind::Ai => editor::view(db, tab, app.tone.is_dark(), p),
            DbTabKind::Table => grid::table_view(db, tab, p),
            DbTabKind::Structure => modals::structure(tab, p),
        });
    } else {
        center = center.push(
            text("未打开标签")
                .size(13)
                .color(rgba(p.ink_2))
                .shaping(text::Shaping::Advanced),
        );
    }
    let base = row![sidebar::view(db, p), center].height(Length::Fill);
    if let Some(dialog) = modals::dialog(db, p) {
        stack![
            base,
            iced::widget::opaque(
                container(dialog)
                    .center(Length::Fill)
                    .style(|_| flat_surface(
                        iced::Color::from_rgba(0.0, 0.0, 0.0, 0.32),
                        0.0.into()
                    ))
            )
        ]
        .into()
    } else {
        base.into()
    }
}
