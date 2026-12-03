use super::{control, selected};
use crate::state::{
    DbConnectionDraft, DbConnectionField, DbMessage, DbStudioState, DbTabKind, DbTarget, Message,
};
use crate::theme::{Palette, flat_surface, paper_scroll, rgba};
use crate::views::semibold_font;
use iced::widget::{checkbox, column, container, pick_list, row, text, text_input};
use iced::{Element, Length};

pub(super) fn view(db: &DbStudioState, p: Palette) -> Element<'_, Message> {
    use DbMessage::*;
    let label = |s| {
        text(s)
            .size(12)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
    };
    let mut objects = column![
        label("连接"),
        control("+ 新建连接", Some(Drawer(true)), p).width(Length::Fill)
    ]
    .spacing(6);
    for c in &db.connections {
        let target = DbTarget::Saved(c.id.clone());
        let lock = if c.read_only { " · 只读" } else { "" };
        let title = format!("{} · {}{lock}", c.env.to_uppercase(), c.name);
        let btn = if db.target.as_ref() == Some(&target) {
            selected(title, Target(target), p)
        } else {
            control(title, Some(Target(target)), p)
        };
        objects = objects.push(btn.width(Length::Fill));
        if db.target.as_ref() == Some(&DbTarget::Saved(c.id.clone())) && !c.database.is_empty() {
            objects = objects.push(text(&c.database).size(11).color(rgba(p.ink_2)));
        }
    }
    if let Some(DbTarget::File(path)) = &db.target {
        objects = objects
            .push(label("SQLite 文件"))
            .push(text(crate::kernel::workspace_basename(path)).size(12));
    }
    if let Some(draft) = &db.drawer {
        objects = objects.push(drawer(draft, db.connection_busy, p));
    }
    objects = objects.push(label("对象浏览器"));
    if !db.schemas.is_empty() {
        objects = objects.push(
            pick_list(db.schemas.clone(), Some(db.selected_schema.clone()), |s| {
                Message::Db(Schema(s))
            })
            .style(super::pick_style(p))
            .width(Length::Fill)
            .text_size(12),
        );
    }
    objects = objects.push(
        text_input("搜索表…", &db.search)
            .style(super::input_style(p))
            .size(12)
            .on_input(|s| Message::Db(Search(s))),
    );
    let needle = db.search.to_lowercase();
    for name in db
        .tables
        .iter()
        .filter(|s| s.to_lowercase().contains(&needle))
    {
        objects = objects.push(
            row![
                control(name, Some(Open(name.clone(), DbTabKind::Table)), p).width(Length::Fill),
                control("结构", Some(Open(name.clone(), DbTabKind::Structure)), p),
            ]
            .spacing(3),
        );
    }
    container(
        paper_scroll(objects.padding(10), p)
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fixed(204.0))
    .height(Length::Fill)
    .style(move |_| flat_surface(p.bg_tint_solid, 0.0.into()))
    .into()
}

fn drawer(draft: &DbConnectionDraft, busy: bool, p: Palette) -> Element<'_, Message> {
    use DbConnectionField::*;
    use DbMessage::*;
    fn input<'a>(
        hint: &str,
        value: &str,
        field: DbConnectionField,
        secret: bool,
    ) -> Element<'a, Message> {
        text_input(hint, value)
            .size(12)
            .secure(secret)
            .on_input(move |s| Message::Db(Field(field, s)))
            .into()
    }
    let mut form = column![
        input("连接名称", &draft.name, Name, false),
        pick_list(
            ["sqlite", "mysql", "postgres"],
            Some(draft.driver.as_str()),
            |s| Message::Db(Field(Driver, s.into()))
        )
        .text_size(12)
        .width(Length::Fill),
        pick_list(["dev", "staging", "prod"], Some(draft.env.as_str()), |s| {
            Message::Db(Field(Env, s.into()))
        })
        .text_size(12)
        .width(Length::Fill),
    ]
    .spacing(5);
    if draft.driver == "sqlite" {
        form = form.push(input("SQLite 文件路径", &draft.file, File, false));
    } else {
        form = form
            .push(input("主机", &draft.host, Host, false))
            .push(input("端口", &draft.port, Port, false))
            .push(input("数据库", &draft.database, Database, false))
            .push(input("用户名", &draft.user, User, false))
            .push(input("密码", &draft.password, Password, true));
    }
    form.push(
        row![
            checkbox(draft.read_only)
                .label("只读")
                .size(15)
                .text_size(12)
                .on_toggle(|b| Message::Db(ReadOnly(b))),
            control("取消", (!busy).then_some(Drawer(false)), p)
        ]
        .spacing(4),
    )
    .push(
        row![
            control("测试连接", (!busy).then_some(SaveConnection(false)), p),
            control("保存连接", (!busy).then_some(SaveConnection(true)), p)
        ]
        .spacing(5),
    )
    .into()
}
