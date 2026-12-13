use crate::icons::{UiIcon, ui_icon};
use crate::state::{
    DbConnection, DbConnectionDraft, DbConnectionField, DbMessage, DbStudioState, DbTabKind,
    DbTarget, Message,
};
use crate::theme::{
    Palette, borderless_input, flat_button, flat_surface, ghost_button, paper_scroll, rgba,
};
use crate::views::ui::truncate_display_units;
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use crate::widgets::leaf_dot;
use iced::widget::{button, column, container, row, space, text, text_input, tooltip};
use iced::{Alignment, Border, Color, Element, Length, Padding};

const SIDEBAR_WIDTH: f32 = 272.0;

fn maybe_tooltip<'a>(
    target: impl Into<Element<'a, Message>>,
    full_text: String,
    truncated: bool,
    p: Palette,
) -> Element<'a, Message> {
    if !truncated {
        return target.into();
    }
    let fg = rgba(p.ink_1);
    tooltip(
        target,
        container(
            text(full_text)
                .size(11.5)
                .shaping(text::Shaping::Advanced)
                .color(fg),
        )
        .padding([5, 10])
        .style(move |_| {
            flat_surface(p.bg_paper, 8.0.into()).border(Border {
                color: rgba(p.ink_4).scale_alpha(0.32),
                width: 1.0,
                radius: 8.0.into(),
            })
        }),
        tooltip::Position::Right,
    )
    .gap(6)
    .into()
}

fn env_badge<'a>(env: &str, active: bool, p: Palette) -> Element<'a, Message> {
    let upper = env.trim().to_ascii_uppercase();
    let (fg, bg) = match upper.as_str() {
        "PROD" => (rgba(p.coral), p.coral_soft),
        "STAGING" | "STAGE" => (rgba(p.ochre), p.ochre_soft),
        _ => (
            if active {
                rgba(p.brand_deep)
            } else {
                rgba(p.ink_3)
            },
            if active { p.bg_paper } else { p.bg_tint_hover },
        ),
    };
    container(
        text(if upper.is_empty() { "DEV".into() } else { upper })
            .size(9.5)
            .font(mono_font())
            .wrapping(text::Wrapping::None)
            .color(fg),
    )
    .padding([2, 6])
    .style(move |_| flat_surface(bg, 999.0.into()))
    .into()
}

fn driver_badge_label(driver: &str) -> &'static str {
    match driver.to_ascii_lowercase().as_str() {
        "postgres" | "postgresql" | "pg" => "PostgreSQL",
        "mysql" => "MySQL",
        "sqlite" | "sqlite3" => "SQLite",
        _ => "SQL",
    }
}

fn connection_row<'a>(c: &'a DbConnection, active: bool, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let ink4 = rgba(p.ink_4);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let target = DbTarget::Saved(c.id.clone());

    let mut meta_parts: Vec<String> = vec![driver_badge_label(&c.driver).to_owned()];
    if !c.database.trim().is_empty() {
        meta_parts.push(c.database.trim().to_owned());
    }
    let meta = meta_parts.join(" · ");

    let env_upper = c.env.trim().to_ascii_uppercase();
    let name_budget = match env_upper.as_str() {
        "STAGING" | "STAGE" => 17,
        "PROD" => 19,
        _ => 20,
    };
    let display_name = truncate_display_units(&c.name, name_budget);
    let name_truncated = display_name != c.name;

    let meta_budget = if c.read_only { 21 } else { 27 };
    let display_meta = truncate_display_units(&meta, meta_budget);
    let meta_truncated = display_meta != meta;

    let top = row![
        leaf_dot(6.0, if active { brand } else { ink4 }),
        container(
            text(display_name)
                .size(12.5)
                .font(if active { bold_font() } else { semibold_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if active { brand_deep } else { ink1 }),
        )
        .width(Length::Fill)
        .clip(true),
        env_badge(&c.env, active, p),
    ]
    .spacing(7)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let mut sub = row![
        space().width(Length::Fixed(13.0)),
        container(
            text(display_meta)
                .size(10.8)
                .font(ui_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        )
        .width(Length::Fill)
        .clip(true),
    ]
    .spacing(5)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    if c.read_only {
        let ro_bg = if active { p.bg_paper } else { p.bg_tint_hover };
        sub = sub.push(
            container(
                text("只读")
                    .size(9.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .padding([1, 5])
            .style(move |_| flat_surface(ro_bg, 999.0.into())),
        );
    }

    let btn = button(column![top, sub].spacing(3).width(Length::Fill))
        .width(Length::Fill)
        .padding([8, 10])
        .style(flat_button(
            if active {
                p.brand_soft
            } else {
                Color::TRANSPARENT
            },
            if active {
                p.brand_soft
            } else {
                p.bg_tint_hover
            },
            ink1,
            10.0.into(),
        ))
        .on_press(Message::Db(DbMessage::Target(target)));

    let tip = format!("{}  ({meta})", c.name);
    maybe_tooltip(btn, tip, name_truncated || meta_truncated, p)
}

fn sqlite_file_row<'a>(
    path: &str,
    active: bool,
    label: &'static str,
    p: Palette,
) -> Element<'a, Message> {
    let name = crate::kernel::workspace_basename(path);
    let ink = rgba(if active { p.brand_deep } else { p.ink_1 });
    let item = button(
        row![
            ui_icon(UiIcon::Database, 14.0, rgba(p.brand)),
            column![
                text(truncate_display_units(&name, 24))
                    .size(12.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink),
                text(label)
                    .size(10.5)
                    .shaping(text::Shaping::Advanced)
                    .color(rgba(p.ink_3)),
            ]
            .spacing(2)
            .width(Length::Fill),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    )
    .padding([8, 10])
    .width(Length::Fill)
    .style(flat_button(
        if active { p.brand_soft } else { Color::TRANSPARENT },
        p.bg_tint_hover,
        ink,
        8.0.into(),
    ))
    .on_press(Message::Db(DbMessage::Target(DbTarget::File(path.to_owned()))));
    maybe_tooltip(item, path.to_owned(), true, p)
}

pub(super) fn view(db: &DbStudioState, p: Palette) -> Element<'_, Message> {
    use DbMessage::*;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let drawer_open = db.drawer.is_some();

    // 1. Top Sidebar Header (brand stamp + Connections title + compact CTA)
    let new_btn_label = if drawer_open { "收起" } else { "+ 新建连接" };
    let header = row![
        container(ui_icon(UiIcon::Database, 14.0, brand))
            .width(Length::Fixed(26.0))
            .height(Length::Fixed(26.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(move |_| flat_surface(p.brand_soft, 8.0.into())),
        text("连接")
            .size(13.0)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink1),
        container(
            text(format!("{}", db.connections.len()))
                .size(10.5)
                .font(mono_font())
                .color(ink3),
        )
        .padding([1, 6])
        .style(move |_| flat_surface(p.bg_paper, 999.0.into())),
        space::horizontal(),
        button(
            text(new_btn_label)
                .size(11.0)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if drawer_open { ink2 } else { brand_deep }),
        )
        .padding([5, 9])
        .style(flat_button(
            if drawer_open { p.bg_paper } else { p.brand_soft },
            p.bg_tint_hover,
            brand_deep,
            8.0.into(),
        ))
        .on_press_maybe((!db.connection_busy).then_some(Message::Db(Drawer(!drawer_open)))),
    ]
    .spacing(7)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let mut content = column![header].spacing(8).width(Length::Fill);

    // 2. Saved Connections + Local SQLite File
    let mut conn_col = column![].spacing(4).width(Length::Fill);
    if db.connections.is_empty()
        && db.workspace_sqlite.is_empty()
        && !matches!(db.target, Some(DbTarget::File(_)))
    {
        conn_col = conn_col.push(
            container(
                column![
                    text("暂无数据库连接")
                        .size(12.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                    text("点击右上角「+ 新建连接」接入 SQLite、MySQL 或 PostgreSQL")
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                ]
                .spacing(3),
            )
            .padding([10, 11])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_paper, 10.0.into())),
        );
    }
    for c in &db.connections {
        let active = db.target.as_ref() == Some(&DbTarget::Saved(c.id.clone()));
        conn_col = conn_col.push(connection_row(c, active, p));
    }
    for path in &db.workspace_sqlite {
        let active = matches!(&db.target, Some(DbTarget::File(selected)) if selected == path);
        conn_col = conn_col.push(sqlite_file_row(path, active, "工作区 SQLite", p));
    }
    if let Some(DbTarget::File(path)) = &db.target
        && !db.workspace_sqlite.contains(path)
    {
        conn_col = conn_col.push(sqlite_file_row(path, true, "本地 SQLite 文件", p));
    }
    content = content.push(conn_col);

    // 3. Inline New Connection Card (Pure-Paper styled)
    if let Some(draft) = &db.drawer {
        content = content.push(drawer(draft, &db.detected_profiles, db.connection_busy, p));
    }

    // Subtle hairline separator between Connections and Object Explorer
    content = content.push(
        container(space())
            .width(Length::Fill)
            .height(Length::Fixed(1.0))
            .style(move |_| flat_surface(p.bg_tint_hover, 0.0.into())),
    );

    // 4. Object Explorer Section
    let needle = db.search.trim().to_lowercase();
    let filtered_tables: Vec<&String> = db
        .tables
        .iter()
        .filter(|s| needle.is_empty() || s.to_lowercase().contains(&needle))
        .collect();

    let explorer_header = row![
        ui_icon(UiIcon::Layers, 13.0, ink3),
        text("对象浏览器")
            .size(11.5)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink3),
        space::horizontal(),
        text(format!("{} 个对象", filtered_tables.len()))
            .size(10.5)
            .font(mono_font())
            .color(ink3),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    content = content.push(explorer_header);

    // 4a. Pure-Paper Custom Schema Selector (no ugly native pick_list triangle!)
    if !db.schemas.is_empty() {
        let open = db.schema_menu_open;
        let current_schema = if db.selected_schema.is_empty() {
            "选择模式…".to_owned()
        } else {
            truncate_display_units(&db.selected_schema, 23)
        };
        let trigger = button(
            row![
                ui_icon(UiIcon::Folder, 13.5, brand),
                container(
                    text(current_schema)
                        .size(12.0)
                        .font(mono_font())
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                )
                .width(Length::Fill)
                .clip(true),
                ui_icon(UiIcon::ChevronDown, 11.0, if open { brand } else { ink3 }),
            ]
            .spacing(7)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        )
        .width(Length::Fill)
        .padding([7, 10])
        .style(move |_, status| {
            let hover = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(
                    if open {
                        p.brand_mist
                    } else if hover {
                        p.bg_tint_hover
                    } else {
                        p.bg_paper
                    }
                    .into(),
                ),
                text_color: ink1,
                border: Border {
                    color: if open {
                        rgba(p.brand)
                    } else if hover {
                        rgba(p.ink_4).scale_alpha(0.55)
                    } else {
                        rgba(p.ink_4).scale_alpha(0.30)
                    },
                    width: 1.0,
                    radius: 9.0.into(),
                },
                ..button::Style::default()
            }
        })
        .on_press(Message::Db(ToggleSchemaMenu));

        content = content.push(trigger);

        if open {
            let mut menu = column![].spacing(2).width(Length::Fill);
            for s in &db.schemas {
                let is_cur = s == &db.selected_schema;
                let mut item = row![
                    container(
                        text(truncate_display_units(s, 24))
                            .size(12.0)
                            .font(mono_font())
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(if is_cur { brand_deep } else { ink1 }),
                    )
                    .width(Length::Fill)
                    .clip(true),
                ]
                .spacing(6)
                .align_y(Alignment::Center)
                .width(Length::Fill);
                if is_cur {
                    item = item.push(ui_icon(UiIcon::Check, 12.5, brand));
                }
                menu = menu.push(
                    button(item)
                        .width(Length::Fill)
                        .padding([6, 9])
                        .style(flat_button(
                            if is_cur {
                                p.brand_soft
                            } else {
                                Color::TRANSPARENT
                            },
                            p.bg_tint_hover,
                            ink1,
                            7.0.into(),
                        ))
                        .on_press(Message::Db(Schema(s.clone()))),
                );
            }
            content = content.push(
                container(menu)
                    .width(Length::Fill)
                    .padding(4)
                    .style(move |_| {
                        flat_surface(p.bg_paper, 10.0.into()).border(Border {
                            color: p.bg_tint_hover,
                            width: 1.0,
                            radius: 10.0.into(),
                        })
                    }),
            );
        }
    }

    // 4b. Pure-Paper Search Box
    let mut search_bar = row![
        ui_icon(UiIcon::Search, 13.0, ink3),
        text_input("搜索对象…", &db.search)
            .style(borderless_input(p))
            .size(12.0)
            .padding([5, 2])
            .width(Length::Fill)
            .on_input(|s| Message::Db(Search(s))),
    ]
    .spacing(6)
    .align_y(Alignment::Center);
    if !db.search.is_empty() {
        search_bar = search_bar.push(
            button(ui_icon(UiIcon::Close, 11.5, ink3))
                .padding([3, 4])
                .style(ghost_button(ink3, ink1))
                .on_press(Message::Db(Search(String::new()))),
        );
    }
    content = content.push(
        container(search_bar)
            .width(Length::Fill)
            .padding([2, 9])
            .style(move |_| flat_surface(p.bg_paper, 9.0.into())),
    );

    // 4c. Table List with Active State & Subtle Integrated Structure Pill
    let active_tab_info = db
        .tab()
        .filter(|t| {
            t.target == db.target && t.workspace == db.workspace && t.schema == db.selected_schema
        })
        .map(|t| (t.table.as_str(), t.kind));
    let mut tables_col = column![].spacing(3).width(Length::Fill);

    if filtered_tables.is_empty() {
        let hint = if db.tables.is_empty() {
            "当前模式暂无对象"
        } else {
            "没有匹配的对象"
        };
        tables_col = tables_col.push(
            container(
                text(hint)
                    .size(11.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .padding([12, 8])
            .width(Length::Fill),
        );
    } else {
        for name in filtered_tables {
            let is_table_active = active_tab_info == Some((name.as_str(), DbTabKind::Table));
            let is_struct_active = active_tab_info == Some((name.as_str(), DbTabKind::Structure));
            let is_row_active = is_table_active || is_struct_active;

            let object = db.table_objects.get(name);
            let kind = object
                .and_then(|object| object.kind.as_deref())
                .map(|kind| match kind {
                    "table" => "表",
                    "view" => "视图",
                    "foreign_table" => "外部表",
                    other => other,
                });
            let estimate = object.and_then(|object| object.estimated_rows);
            let details = match (kind, estimate) {
                (Some(kind), Some(count)) => Some(format!("{kind} · 约 {count} 行")),
                (Some(kind), None) => Some(kind.to_owned()),
                (None, Some(count)) => Some(format!("约 {count} 行")),
                (None, None) => None,
            };
            let display_table = truncate_display_units(name, 20);
            let table_truncated = display_table != *name;
            let mut name_label = column![text(display_table)
                .size(12.0)
                .font(if is_row_active { semibold_font() } else { ui_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if is_row_active { brand_deep } else { ink1 })]
            .spacing(1);
            if let Some(details) = &details {
                name_label = name_label.push(
                    text(truncate_display_units(details, 24))
                        .size(10.5)
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                );
            }
            let open_table = button(
                row![
                    ui_icon(
                        UiIcon::Table,
                        13.0,
                        if is_row_active { brand } else { ink3 },
                    ),
                    container(name_label).width(Length::Fill).clip(true),
                ]
                .spacing(7)
                .align_y(Alignment::Center)
                .width(Length::Fill),
            )
            .width(Length::Fill)
            .padding([6, 8])
            .style(flat_button(
                Color::TRANSPARENT,
                if is_table_active {
                    p.brand_soft
                } else {
                    p.bg_tint_hover
                },
                ink1,
                8.0.into(),
            ))
            .on_press(Message::Db(Open(name.clone(), DbTabKind::Table)));

            let open_struct = button(
                text("结构")
                    .size(10.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(if is_struct_active { brand_deep } else { ink3 }),
            )
            .padding([4, 7])
            .style(flat_button(
                if is_struct_active {
                    p.brand_soft
                } else {
                    p.bg_paper
                },
                p.bg_tint_hover,
                brand_deep,
                6.0.into(),
            ))
            .on_press(Message::Db(Open(name.clone(), DbTabKind::Structure)));

            let row_card = container(
                row![open_table, open_struct]
                    .spacing(4)
                    .align_y(Alignment::Center)
                    .width(Length::Fill),
            )
            .padding([2, 3])
            .width(Length::Fill)
            .style(move |_| {
                flat_surface(
                    if is_table_active {
                        p.brand_soft
                    } else if is_struct_active {
                        p.brand_mist
                    } else {
                        Color::TRANSPARENT
                    },
                    9.0.into(),
                )
            });

            let tooltip =
                details.map_or_else(|| name.clone(), |details| format!("{name}\n{details}"));
            tables_col = tables_col.push(maybe_tooltip(
                row_card,
                tooltip,
                table_truncated || object.is_some(),
                p,
            ));
        }
    }
    content = content.push(tables_col);

    // Wrap sidebar with subtle 1px right divider hairline separating from bg_paper main canvas
    let panel = container(
        paper_scroll(content.padding(Padding::from([12, 12])), p)
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fixed(SIDEBAR_WIDTH))
    .height(Length::Fill)
    .style(move |_| flat_surface(p.bg_tint_solid, 0.0.into()));

    let right_hairline = container(space())
        .width(Length::Fixed(1.0))
        .height(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_hover, 0.0.into()));

    row![panel, right_hairline].height(Length::Fill).into()
}

fn drawer_field<'a>(
    label: &'static str,
    hint: &'static str,
    value: &str,
    field: DbConnectionField,
    secret: bool,
    p: Palette,
) -> Element<'a, Message> {
    let ink3 = rgba(p.ink_3);
    column![
        text(label)
            .size(10.5)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink3),
        container(
            text_input(hint, value)
                .size(12.0)
                .padding([5, 8])
                .secure(secret)
                .style(borderless_input(p))
                .on_input(move |s| Message::Db(DbMessage::Field(field, s))),
        )
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())),
    ]
    .spacing(3)
    .width(Length::Fill)
    .into()
}

fn drawer<'a>(
    draft: &'a DbConnectionDraft,
    detected: &'a [crate::kernel::DetectedDbProfile],
    busy: bool,
    p: Palette,
) -> Element<'a, Message> {
    use DbConnectionField::*;
    use DbMessage::*;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let title_bar = row![
        ui_icon(UiIcon::Plus, 12.5, brand),
        text("新建连接")
            .size(12.0)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink1),
        space::horizontal(),
        button(ui_icon(UiIcon::Close, 12.0, ink3))
            .padding(2)
            .style(ghost_button(ink3, ink1))
            .on_press_maybe((!busy).then_some(Message::Db(Drawer(false)))),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    // Driver 3-way segmented control
    let mut driver_seg = row![].spacing(2).width(Length::Fill);
    for (val, label) in [("sqlite", "SQLite"), ("mysql", "MySQL"), ("postgres", "PG")] {
        let active = draft.driver == val;
        driver_seg = driver_seg.push(
            button(
                container(
                    text(label)
                        .size(11.0)
                        .font(if active { semibold_font() } else { ui_font() })
                        .wrapping(text::Wrapping::None)
                        .color(if active { brand_deep } else { ink2 }),
                )
                .width(Length::Fill)
                .align_x(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([5, 4])
            .style(flat_button(
                if active { p.bg_paper } else { Color::TRANSPARENT },
                p.bg_tint_hover,
                ink1,
                6.0.into(),
            ))
            .on_press(Message::Db(Field(Driver, val.into()))),
        );
    }

    // Env 3-way segmented control
    let mut env_seg = row![].spacing(2).width(Length::Fill);
    for (val, label) in [("dev", "DEV"), ("staging", "STG"), ("prod", "PROD")] {
        let active = draft.env == val;
        let (active_bg, active_fg) = match val {
            "prod" => (p.coral_soft, rgba(p.coral)),
            "staging" => (p.ochre_soft, rgba(p.ochre)),
            _ => (p.brand_soft, brand_deep),
        };
        env_seg = env_seg.push(
            button(
                container(
                    text(label)
                        .size(10.5)
                        .font(mono_font())
                        .wrapping(text::Wrapping::None)
                        .color(if active { active_fg } else { ink2 }),
                )
                .width(Length::Fill)
                .align_x(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([5, 4])
            .style(flat_button(
                if active { active_bg } else { Color::TRANSPARENT },
                p.bg_tint_hover,
                ink1,
                6.0.into(),
            ))
            .on_press(Message::Db(Field(Env, val.into()))),
        );
    }

    let mut form = column![
        title_bar,
        row![
            text("工作区配置嗅探")
                .size(10.5)
                .font(semibold_font())
                .color(ink3)
                .shaping(text::Shaping::Advanced),
            space::horizontal(),
            button(
                text("扫描 .env / yml")
                    .size(10.5)
                    .font(semibold_font())
                    .color(brand_deep)
                    .shaping(text::Shaping::Advanced),
            )
            .padding([3, 7])
            .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 6.0.into()))
            .on_press(Message::Db(DetectWorkspaceConfigs)),
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(8);
    if !detected.is_empty() {
        let mut chips = column![].spacing(4).width(Length::Fill);
        for (idx, prof) in detected.iter().take(4).enumerate() {
            chips = chips.push(
                button(
                    text(format!("⚡ {} · {}:{}", prof.name, prof.host, prof.port))
                        .size(10.5)
                        .font(mono_font())
                        .color(brand_deep)
                        .shaping(text::Shaping::Advanced),
                )
                .width(Length::Fill)
                .padding([4, 7])
                .style(flat_button(p.brand_mist, p.brand_soft, brand_deep, 6.0.into()))
                .on_press(Message::Db(ApplyDetectedProfile(idx))),
            );
        }
        form = form.push(chips);
    }
    form = form.push(drawer_field("连接名称", "例如：业务主库", &draft.name, Name, false, p))
        .push(
            column![
                text("数据库类型")
                    .size(10.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
                container(driver_seg)
                    .padding(2)
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())),
            ]
            .spacing(3),
        )
        .push(
            column![
                text("环境标识")
                    .size(10.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
                container(env_seg)
                    .padding(2)
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.bg_tint_solid, 8.0.into())),
            ]
            .spacing(3),
        );

    if draft.driver == "sqlite" {
        form = form.push(drawer_field(
            "SQLite 文件路径",
            "例如：./data/app.db",
            &draft.file,
            File,
            false,
            p,
        ));
    } else {
        form = form
            .push(
                row![
                    container(drawer_field("主机", "127.0.0.1", &draft.host, Host, false, p))
                        .width(Length::FillPortion(7)),
                    container(drawer_field("端口", "5432", &draft.port, Port, false, p))
                        .width(Length::FillPortion(3)),
                ]
                .spacing(6)
                .width(Length::Fill),
            )
            .push(drawer_field("数据库", "postgres", &draft.database, Database, false, p))
            .push(drawer_field("用户名", "postgres", &draft.user, User, false, p))
            .push(drawer_field("密码", "••••••", &draft.password, Password, true, p));
    }

    // Pure-Paper sliding switch for read-only mode
    let knob = container(space())
        .width(Length::Fixed(12.0))
        .height(Length::Fixed(12.0))
        .style(|_| flat_surface(Color::WHITE, 999.0.into()));
    let switch_track = container(knob)
        .width(Length::Fixed(28.0))
        .height(Length::Fixed(16.0))
        .padding(2)
        .align_x(if draft.read_only {
            Alignment::End
        } else {
            Alignment::Start
        })
        .align_y(Alignment::Center)
        .style(move |_| {
            flat_surface(
                if draft.read_only {
                    brand
                } else {
                    rgba(p.ink_4)
                },
                999.0.into(),
            )
        });

    let read_only_row = button(
        row![
            text("只读模式")
                .size(11.5)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink2),
            space::horizontal(),
            switch_track,
        ]
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding([5, 6])
    .style(flat_button(
        p.bg_tint_solid,
        p.bg_tint_hover,
        ink2,
        8.0.into(),
    ))
    .on_press(Message::Db(ReadOnly(!draft.read_only)));

    let actions = row![
        button(
            container(
                text("测试连接")
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            )
            .width(Length::Fill)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([6, 8])
        .style(flat_button(
            p.bg_tint_solid,
            p.bg_tint_hover,
            ink1,
            8.0.into(),
        ))
        .on_press_maybe((!busy).then_some(Message::Db(SaveConnection(false)))),
        button(
            container(
                text(if busy { "保存中…" } else { "保存连接" })
                    .size(11.5)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(p.brand_ink),
            )
            .width(Length::Fill)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([6, 8])
        .style(flat_button(brand, brand_deep, p.brand_ink, 8.0.into()))
        .on_press_maybe((!busy).then_some(Message::Db(SaveConnection(true)))),
    ]
    .spacing(6)
    .width(Length::Fill);

    form = form.push(read_only_row).push(actions);

    container(form)
        .width(Length::Fill)
        .padding(11)
        .style(move |_| {
            flat_surface(p.bg_paper, 12.0.into()).border(Border {
                color: p.bg_tint_hover,
                width: 1.0,
                radius: 12.0.into(),
            })
        })
        .into()
}
