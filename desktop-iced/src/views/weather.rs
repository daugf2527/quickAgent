//! Forecast details live in the modal, never above the conversation.
pub mod ambience;
pub(crate) mod glass;
use crate::state::{AppRuntime, Message, ModalKind};
use crate::theme::*;
use crate::views::{semibold_font, ui_font};
use crate::weather::{Action, Forecast, INTERVAL, Lookup, Scene, now};
use iced::widget::{button, column, container, row, space, svg, text, text_input};
use iced::{Alignment, Color, Element, Length};

type El<'a> = Element<'a, Message>;

fn label<'a>(value: impl Into<String>, size: f32, color: Color) -> iced::widget::Text<'a> {
    text(value.into())
        .font(ui_font())
        .shaping(text::Shaping::Advanced)
        .size(size)
        .color(color)
}
fn chip<'a>(caption: impl Into<String>, action: Action, active: bool, p: Palette) -> El<'a> {
    let ink = if active {
        rgba(p.brand_deep)
    } else {
        rgba(p.ink_1)
    };
    button(label(caption, 12., ink))
        .padding([6, 10])
        .style(flat_button(
            if active {
                p.brand_soft
            } else {
                p.bg_tint_solid
            },
            p.bg_tint_hover,
            ink,
            9.0.into(),
        ))
        .on_press(Message::Weather(action))
        .into()
}
fn symbol<'a>(scene: Scene, size: f32, dark: bool, night: bool) -> El<'a> {
    if scene == Scene::Snow {
        return super::snow_effect::snowflake_rail_icon(
            size,
            if dark {
                Color::from_rgb8(154, 205, 255)
            } else {
                Color::from_rgb8(70, 135, 195)
            },
        );
    }
    let ink = if dark { "#b6d6eb" } else { "#597b94" };
    let sky = if dark { "#8bb9d8" } else { "#79aed2" };
    let cloud = r#"<path d="M7 19a5 5 0 0 1-1-9.9A7 7 0 0 1 19.5 10a4.5 4.5 0 0 1-.5 9Z" fill="currentColor" fill-opacity=".14" stroke="currentColor"/>"#;
    let sun = r##"<g stroke="#e2a039"><circle cx="12" cy="12" r="5" fill="#ffc76b" fill-opacity=".53"/><path d="M12 1v2M12 21v2M1 12h2M21 12h2M4 4l1.6 1.6M18.4 18.4 20 20M4 20l1.6-1.6M18.4 5.6 20 4"/></g>"##;
    let body = match scene {
        Scene::Clear if night => format!(
            r#"<path d="M18 17A9 9 0 0 1 8 4a9 9 0 1 0 10 13Z" fill="{sky}" fill-opacity=".45" stroke="{ink}"/><path d="M17 3v6m-3-3h6" stroke="{sky}"/>"#
        ),
        Scene::Clear => sun.to_string(),
        Scene::Rain => format!(
            r#"<g transform="translate(0 -2)">{cloud}</g><path stroke="{sky}" d="M7 19l-1 2M13 19l-2 4M19 19l-1 2"/>"#
        ),
        Scene::Mist => format!(r#"<path stroke="{ink}" d="M3 6h14M8 10h14M2 14h12M6 18h15"/>"#),
        Scene::Cloud => cloud.to_string(),
        _ => format!(
            r#"<g transform="translate(9 0) scale(.62)">{sun}</g><g transform="translate(0 4) scale(.86)">{cloud}</g>"#
        ),
    };
    let data = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" stroke-linecap="round" stroke-width="1.65" fill="none" color="{ink}">{body}</svg>"#
    );
    svg(svg::Handle::from_memory(data.into_bytes()))
        .width(size)
        .height(size)
        .into()
}

pub fn rail(app: &AppRuntime, p: Palette) -> El<'static> {
    let w = &app.weather;
    let light = w.lighting();
    let mut icon = w.effect();
    let mut temp = None;
    if let Some(r) = &w.report {
        if now().saturating_sub(r.fetched) < INTERVAL * 2 {
            icon = Scene::from_text(r.description(light));
            temp = Some(r.temperature);
        }
    } else if app.snow.enabled {
        icon = Scene::Snow;
    }
    let mut contents =
        column![symbol(icon, 19., app.tone.is_dark(), light.is_night)].align_x(Alignment::Center);
    if let Some(t) = temp {
        contents = contents.push(label(format!("{t:.0}°"), 11., rgba(p.ink_1)));
    }
    button(container(contents).center(34))
        .padding(0)
        .style(flat_button(
            Color::TRANSPARENT,
            p.bg_tint_solid,
            rgba(p.ink_1),
            leaf_stamp_radius(),
        ))
        .on_press(Message::OpenModal(ModalKind::Weather))
        .into()
}

fn report<'a>(r: &Forecast, app: &AppRuntime, p: Palette) -> El<'a> {
    let ink = rgba(p.ink_1);
    let soft = rgba(p.ink_2);
    let dark = app.tone.is_dark();
    let cache = if app.weather.ui.error.is_some() || now().saturating_sub(r.fetched) >= INTERVAL {
        "缓存 · "
    } else {
        ""
    };
    let light = app.weather.lighting();
    let condition = r.description(light);
    let cond = if r.estimated {
        format!("{} · 预报", condition)
    } else {
        condition.to_owned()
    };
    let header = row![
        symbol(Scene::from_text(condition), 42., dark, light.is_night),
        label(format!("{:.1}°", r.temperature), 32., ink).font(semibold_font()),
        column![
            label(cond, 15., ink).font(semibold_font()),
            label(&r.daylight, 11., soft)
        ]
        .spacing(3),
        space::horizontal(),
        chip(
            if app.weather.ui.loading {
                "更新中"
            } else {
                "刷新"
            },
            Action::Refresh,
            false,
            p
        )
    ]
    .align_y(Alignment::Center)
    .spacing(12);
    let hero = container(
        column![
            header,
            label(&r.detail, 12., soft),
            label(
                format!("{cache}实况时间  {}  ·  北京时间", r.published),
                11.,
                soft
            )
        ]
        .spacing(7),
    )
    .padding([12, 16])
    .width(Length::Fill)
    .style(move |_| flat_surface(p.brand_mist, 15.0.into()));
    let mut col = column![hero].spacing(10);
    if !r.hours.is_empty() {
        let mut hours = row![].spacing(4);
        for (at, t) in &r.hours {
            hours = hours.push(
                column![
                    label(at, 11., soft),
                    label(format!("{t:.0}°"), 14., ink).font(semibold_font())
                ]
                .width(Length::Fill)
                .align_x(Alignment::Center)
                .spacing(3),
            );
        }
        col = col.push(label("近几小时实况", 12., soft)).push(hours);
    }
    if !r.days.is_empty() {
        let mut days = column![row![
            label("日期", 11., soft).width(82),
            label("天气预报", 11., soft),
            space::horizontal(),
            label("白天 / 夜间", 11., soft)
        ]]
        .spacing(7);
        for (date, info, range) in &r.days {
            days = days.push(
                row![
                    label(date, 12., ink).width(82),
                    symbol(Scene::from_text(info), 16., dark, false),
                    space::horizontal().width(9),
                    label(info, 12., ink),
                    space::horizontal(),
                    label(range, 12., ink)
                ]
                .align_y(Alignment::Center),
            );
        }
        col = col.push(
            container(days)
                .width(Length::Fill)
                .padding([10, 14])
                .style(move |_| flat_surface(p.bg_tint_solid, 12.0.into())),
        );
    }
    col.into()
}

pub fn card(app: &AppRuntime, p: Palette) -> El<'_> {
    let w = &app.weather;
    let ui = &w.ui;
    let ink = rgba(p.ink_1);
    let soft = rgba(p.ink_2);
    let city = w
        .station
        .as_ref()
        .map(|c| format!("{} · {}", c.province, c.city))
        .unwrap_or("选择城市".to_string());
    let header = row![
        label("四时", 19., ink).font(semibold_font()),
        label(city, 13., soft),
        space::horizontal(),
        chip(
            if ui.editing { "返回" } else { "天气接口" },
            Action::EditSource,
            false,
            p
        ),
        button(label("关闭", 12., soft))
            .padding([6, 8])
            .style(ghost_button(soft, ink))
            .on_press(Message::CloseModal)
    ]
    .spacing(10)
    .align_y(Alignment::Center);
    let mut body = column![].spacing(12).width(Length::Fill);
    if ui.editing {
        body = body
            .push(label("天气服务地址", 14., ink).font(semibold_font()))
            .push(label(
                "留空使用中央气象台。可填写自建 HTTPS 服务根地址，需兼容以下接口：",
                12.,
                soft,
            ))
            .push(label(
                "/rest/weather?stationid=…   ·   /rest/position\n/essearch/api/autocomplete?q=…",
                12.,
                soft,
            ))
            .push(
                container(
                    text_input(crate::weather::NMC, &ui.draft)
                        .size(13)
                        .font(ui_font())
                        .on_input(|q| Message::Weather(Action::EditUrl(q)))
                        .on_submit(Message::Weather(Action::SaveSource))
                        .style(borderless_input(p)),
                )
                .padding(6)
                .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into())),
            )
            .push(label(
                "更换接口会清除原城市与缓存，不会向新服务自动发送原城市。",
                12.,
                soft,
            ))
            .push(row![
                chip("恢复默认地址", Action::EditUrl(String::new()), false, p),
                space::horizontal(),
                chip("保存接口", Action::SaveSource, true, p)
            ]);
    } else {
        let search = text_input("输入城市或区县名称", &ui.query)
            .size(13)
            .font(ui_font())
            .on_input(|q| Message::Weather(Action::Query(q)))
            .on_submit(Message::Weather(Action::Search))
            .style(borderless_input(p));
        let bar = row![
            container(search)
                .width(Length::Fill)
                .padding([3, 8])
                .style(move |_| flat_surface(p.bg_tint_solid, 9.0.into())),
            chip(
                if ui.searching == Some(Lookup::Search) {
                    "查询中"
                } else {
                    "搜索"
                },
                Action::Search,
                false,
                p
            ),
            chip(
                if ui.searching == Some(Lookup::Locate) {
                    "定位中…"
                } else if w.station.is_none() {
                    "IP 定位并启用"
                } else {
                    "IP 定位"
                },
                Action::Locate,
                false,
                p
            )
        ]
        .spacing(7)
        .align_y(Alignment::Center);
        body = body.push(bar);
        if w.station.is_none() || !ui.cities.is_empty() {
            body = body.push(label(
                if !ui.cities.is_empty() {
                    "点选下方城市后，才会使用该城市的天气。"
                } else {
                    "IP 定位会按网络出口选择城市并每 30 分钟更新天气。也可以手动搜索。"
                },
                12.,
                soft,
            ));
        }
        for pair in ui.cities.chunks(2) {
            let mut results = row![].spacing(6);
            for city in pair {
                results = results.push(chip(
                    format!("{} · {}", city.province, city.city),
                    Action::Select(city.clone()),
                    false,
                    p,
                ));
            }
            body = body.push(results);
        }
        if let Some(e) = &ui.error {
            body = body.push(label(e, 12., rgba(p.coral)));
        }
        if let Some(r) = &w.report {
            body = body.push(report(r, app, p));
        } else if w.station.is_some() {
            body = body.push(chip(
                if ui.loading {
                    "正在获取天气…"
                } else {
                    "重新获取"
                },
                Action::Refresh,
                false,
                p,
            ));
        }
        let light = w.lighting();
        let timing = if w.station_sun().is_some() {
            "随日出日落"
        } else {
            "默认日出 06:00 / 日落 18:00（北京时间）"
        };
        body = body.push(
            row![
                label("聊天背景", 13., ink).font(semibold_font()),
                space::horizontal(),
                label(format!("{} · {timing}", light.name()), 11., soft)
            ]
            .align_y(Alignment::Center),
        );
        if w.station.is_some() && w.scene != Scene::Auto {
            body = body.push(label(
                if w.scene == Scene::Off {
                    "聊天背景已关闭。选择「跟随天气」可恢复自动背景。"
                } else {
                    "当前使用手动背景。选择「跟随天气」可按城市天气切换。"
                },
                12.,
                soft,
            ));
        }
        let mut choices = row![].spacing(6);
        for (name, scene) in [
            ("跟随天气", Scene::Auto),
            ("飘雪", Scene::Snow),
            ("细雨", Scene::Rain),
            ("晴光", Scene::Clear),
            ("多云", Scene::Cloud),
            ("薄雾", Scene::Mist),
            ("关闭", Scene::Off),
        ] {
            choices = choices.push(chip(name, Action::SetScene(scene), w.scene == scene, p));
        }
        let source = if w.custom.is_empty() {
            "中央气象台"
        } else {
            "自定义接口"
        };
        let mut footer = row![
            label(
                if w.station.is_some() {
                    format!("{source}  ·  每 30 分钟更新")
                } else {
                    format!("{source}  ·  未开启自动更新")
                },
                12.,
                soft
            ),
            space::horizontal()
        ]
        .align_y(Alignment::Center);
        if w.station.is_some() {
            footer = footer.push(chip("停用并清除城市", Action::Forget, false, p));
        }
        body = body.push(choices.wrap()).push(footer);
    }
    if let Some(e) = &ui.search_error {
        body = body.push(label(e, 12., rgba(p.coral)));
    }
    if ui.save_failed {
        body = body.push(label(
            "本地保存失败，重启后请检查设置。",
            12.,
            rgba(p.coral),
        ));
    }
    container(column![header, paper_scroll(body.padding([0, 5]), p)].spacing(16))
        .max_width(528.)
        .max_height((app.window_height - 40.).clamp(240., 800.))
        .width(Length::Fill)
        .padding(20)
        .style(move |_| flat_surface(p.bg_paper, 20.0.into()))
        .into()
}
