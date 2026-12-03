use crate::state::{EditableProvider, Message, ModelDiscovery};
use crate::theme::{Palette, borderless_input, flat_button, flat_surface, rgba};
use crate::views::{mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, row, space, text, text_input};
use iced::{Alignment, Color, Element, Length};

const PAGE_SIZE: usize = 8;

pub(super) fn model_directory<'a>(
    provider: &'a EditableProvider,
    idx: usize,
    default_model: Option<&str>,
    saving: bool,
    p: Palette,
) -> Element<'a, Message> {
    let busy = matches!(provider.model_discovery, ModelDiscovery::Loading(_));
    let pull_label = match provider.model_discovery {
        ModelDiscovery::Loading(_) => "正在拉取…",
        ModelDiscovery::Ready(_) => "重新拉取",
        _ => "从端点拉取",
    };
    let title = format!("模型目录 · 已选 {} 个", provider.models.len());
    let mut content = column![
        row![
            text(title)
                .font(semibold_font())
                .size(13)
                .color(rgba(p.ink_1)),
            space::horizontal(),
            action(
                pull_label,
                (!busy && !saving).then_some(Message::SettingsDiscoverModels(idx)),
                p
            ),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(8);

    let discovered = match &provider.model_discovery {
        ModelDiscovery::Ready(models) => models.as_slice(),
        _ => &[],
    };
    let notice = match &provider.model_discovery {
        ModelDiscovery::Ready(models) if models.is_empty() => {
            Some(("端点未返回模型，可手动添加。".into(), rgba(p.ink_2)))
        }
        ModelDiscovery::Ready(models) => {
            Some((format!("发现 {} 个模型", models.len()), rgba(p.ink_2)))
        }
        ModelDiscovery::Failed(error) => Some((format!("拉取失败：{error}"), rgba(p.coral))),
        _ => None,
    };
    if let Some((message, color)) = notice {
        content = content.push(text(message).font(ui_font()).size(12).color(color));
    }

    let has_cards = !provider.models.is_empty() || !discovered.is_empty();
    let mut manual = text_input("手动输入模型 ID", &provider.manual_model)
        .on_input(move |v| Message::SettingsManualModel(idx, v));
    let can_add = !saving && !provider.manual_model.trim().is_empty();
    if can_add {
        manual = manual.on_submit(Message::SettingsAddManualModel(idx));
    }
    let mut controls = row![].spacing(8).align_y(Alignment::Center);
    if has_cards {
        let search = text_input("筛选模型 ID", &provider.model_filter)
            .on_input(move |v| Message::SettingsModelFilter(idx, v));
        controls = controls.push(field(search, p));
    }
    content = content.push(controls.push(field(manual, p)).push(action(
        "添加模型",
        can_add.then_some(Message::SettingsAddManualModel(idx)),
        p,
    )));

    if has_cards {
        let needle = provider.model_filter.trim().to_lowercase();
        let selected: std::collections::HashSet<&str> =
            provider.models.iter().map(String::as_str).collect();
        let mut filtered: Vec<_> = provider
            .models
            .iter()
            .map(|id| (id, true))
            .chain(
                discovered
                    .iter()
                    .filter(|id| !selected.contains(id.as_str()))
                    .map(|id| (id, false)),
            )
            .filter(|(id, _)| needle.is_empty() || id.to_lowercase().contains(&needle))
            .collect();
        filtered.sort_unstable_by(|a, b| a.0.cmp(b.0));
        let pages = filtered.len().div_ceil(PAGE_SIZE).max(1);
        let page = provider.model_page.min(pages - 1);
        if filtered.is_empty() {
            content = content.push(
                text("没有匹配的模型")
                    .font(ui_font())
                    .size(12)
                    .color(rgba(p.ink_2)),
            );
        }
        let start = page * PAGE_SIZE;
        let end = (start + PAGE_SIZE).min(filtered.len());
        for pair in filtered[start..end].chunks(2) {
            let mut cards = row![].spacing(8);
            for &(id, active) in pair {
                let is_default = default_model == Some(id);
                cards = cards.push(model_card(id, active, is_default, idx, saving, p));
            }
            if pair.len() == 1 {
                cards = cards.push(space::horizontal());
            }
            content = content.push(cards);
        }
        if pages > 1 {
            content = content.push(
                row![
                    action(
                        "上一页",
                        page.checked_sub(1)
                            .map(|n| Message::SettingsModelPage(idx, n)),
                        p
                    ),
                    text(format!("{} / {pages}", page + 1))
                        .font(mono_font())
                        .size(11)
                        .color(rgba(p.ink_2)),
                    action(
                        "下一页",
                        (page + 1 < pages).then_some(Message::SettingsModelPage(idx, page + 1)),
                        p
                    ),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
    }

    content.into()
}

fn field<'a>(input: iced::widget::TextInput<'a, Message>, p: Palette) -> Element<'a, Message> {
    container(
        input
            .size(12)
            .font(ui_font())
            .padding([7, 9])
            .style(borderless_input(p)),
    )
    .width(Length::Fill)
    .style(move |_| flat_surface(p.bg_paper, 8.0.into()))
    .into()
}

fn action(label: &'static str, message: Option<Message>, p: Palette) -> Element<'static, Message> {
    let color = if message.is_some() {
        rgba(p.brand_deep)
    } else {
        rgba(p.ink_2)
    };
    button(text(label).size(12).font(semibold_font()).color(color))
        .padding([6, 10])
        .style(flat_button(p.bg_paper, p.bg_tint_hover, color, 8.0.into()))
        .on_press_maybe(message)
        .into()
}

fn model_card<'a>(
    id: &'a str,
    active: bool,
    is_default: bool,
    idx: usize,
    saving: bool,
    p: Palette,
) -> Element<'a, Message> {
    let status = if is_default {
        "默认模型"
    } else if active {
        "已选中"
    } else {
        "未选中"
    };
    let bg = if active { p.brand_soft } else { p.bg_paper };
    let mark = if active {
        crate::icons::ui_icon(crate::icons::UiIcon::Check, 12.0, rgba(p.brand_deep))
    } else {
        space::horizontal().width(12).into()
    };
    button(
        row![
            mark,
            column![
                text(id)
                    .font(mono_font())
                    .size(12)
                    .color(rgba(p.ink_1))
                    .wrapping(text::Wrapping::Glyph),
                text(status).font(ui_font()).size(11).color(rgba(p.ink_2)),
            ]
            .spacing(3)
            .width(Length::Fill),
        ]
        .spacing(7)
        .align_y(Alignment::Center),
    )
    .width(Length::Fill)
    .padding([7, 9])
    .style(flat_button(
        bg,
        p.bg_tint_hover,
        Color::TRANSPARENT,
        8.0.into(),
    ))
    .on_press_maybe(
        (!saving && !is_default).then(|| Message::SettingsToggleModel(idx, id.to_owned())),
    )
    .into()
}
