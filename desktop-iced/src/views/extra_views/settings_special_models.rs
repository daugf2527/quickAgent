//! Redesigned `专用模型` (Special Models & Web Search) settings tab.
//!
//! Replaces the old truncated horizontal pill strip (`take(12)`) and hardcoded
//! unsupported web-search chips with:
//! - Clear two-mode toggle (`跟随主模型（默认）` vs `指定专用模型`)
//! - Cascading `服务提供商` + `模型` dropdowns showing *all* configured providers & models
//! - Real official DeepSeek (`https://api.deepseek.com`) credential picker matching
//!   `src/server/ai_proxy.rs::web_provider_route`, plus clear missing-key guidance.

use crate::state::*;
use crate::theme::*;
use crate::views::typography::{self as typo, TitleLevel};
use crate::views::{bold_font, mono_font, semibold_font};
use iced::widget::{button, column, container, pick_list, row, text};
use iced::{Alignment, Border, Color, Element, Length, Padding};
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
struct ProviderChoice {
    id: String,
    label: String,
}

impl fmt::Display for ProviderChoice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.label)
    }
}

/// Matches `src/server/ai_proxy.rs::web_provider_route`:
/// official DeepSeek HTTPS endpoint on default port 443 with no userinfo.
pub(crate) fn is_official_deepseek_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    let Some(rest) = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("HTTPS://"))
    else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return false;
    }
    let (host, port) = match authority.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (authority, None),
    };
    host.eq_ignore_ascii_case("api.deepseek.com") && matches!(port, None | Some("443"))
}

fn provider_choices(providers: &[EditableProvider], current_id: &str) -> Vec<ProviderChoice> {
    let mut out: Vec<ProviderChoice> = providers
        .iter()
        .filter(|pr| !pr.id.trim().is_empty())
        .map(|pr| {
            let name = pr.display_name.trim();
            let label = if name.is_empty() {
                pr.id.clone()
            } else if name.eq_ignore_ascii_case(&pr.id) {
                name.to_owned()
            } else {
                format!("{name} ({})", pr.id)
            };
            ProviderChoice {
                id: pr.id.clone(),
                label,
            }
        })
        .collect();
    if !current_id.is_empty() && !out.iter().any(|c| c.id == current_id) {
        out.push(ProviderChoice {
            id: current_id.to_owned(),
            label: format!("{current_id}（未在列表）"),
        });
    }
    out
}

fn models_for_provider(
    providers: &[EditableProvider],
    provider_id: &str,
    current_model: &str,
) -> Vec<String> {
    let mut models: Vec<String> = providers
        .iter()
        .find(|pr| pr.id == provider_id)
        .map(|pr| pr.models.clone())
        .unwrap_or_default();
    if !current_model.is_empty() && !models.iter().any(|m| m == current_model) {
        models.insert(0, current_model.to_owned());
    }
    models
}

fn first_available_pair(providers: &[EditableProvider]) -> Option<(String, String)> {
    providers.iter().find_map(|pr| {
        pr.models
            .first()
            .filter(|m| !m.trim().is_empty())
            .map(|m| (pr.id.clone(), m.clone()))
    })
}

fn provider_display_label(providers: &[EditableProvider], provider_id: &str) -> String {
    providers
        .iter()
        .find(|pr| pr.id == provider_id)
        .map(|pr| {
            let name = pr.display_name.trim();
            if name.is_empty() {
                pr.id.clone()
            } else {
                name.to_owned()
            }
        })
        .unwrap_or_else(|| provider_id.to_owned())
}

fn dropdown_style(
    p: Palette,
) -> impl Fn(&iced::Theme, pick_list::Status) -> pick_list::Style {
    move |_, status| pick_list::Style {
        background: match status {
            pick_list::Status::Hovered | pick_list::Status::Opened { .. } => p.bg_tint_hover,
            pick_list::Status::Active => p.bg_paper,
        }
        .into(),
        border: Border {
            color: match status {
                pick_list::Status::Opened { .. } => rgba(p.brand),
                pick_list::Status::Hovered => rgba(p.ink_3),
                pick_list::Status::Active => rgba(p.ink_4),
            },
            width: 1.0,
            radius: 10.0.into(),
        },
        text_color: rgba(p.ink_1),
        placeholder_color: rgba(p.ink_3),
        handle_color: rgba(p.ink_2),
    }
}

fn dropdown_menu_style(p: Palette) -> impl Fn(&iced::Theme) -> iced::overlay::menu::Style {
    move |_| iced::overlay::menu::Style {
        background: p.bg_paper.into(),
        border: Border {
            color: rgba(p.ink_4),
            width: 1.0,
            radius: 10.0.into(),
        },
        text_color: rgba(p.ink_1),
        selected_text_color: rgba(p.brand_deep),
        selected_background: p.brand_soft.into(),
        shadow: iced::Shadow::default(),
    }
}

fn status_badge<'a>(label: String, fg: Color, bg: Color) -> Element<'a, Message> {
    container(
        text(label)
            .size(11.0)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(fg),
    )
    .padding([3, 10])
    .style(move |_| flat_surface(bg, 999.0.into()))
    .into()
}

pub(super) fn view_special_models_tab<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);

    let mut scol = column![
        column![
            typo::title("专用模型与联网", TitleLevel::H2, p),
            typo::secondary(
                "给看图、子代理并发与联网检索单独指定通道；不指定时默认复用当前对话的主模型。",
                p,
            ),
        ]
        .spacing(4),
    ]
    .spacing(14);

    if app.full_settings.is_none() {
        scol = scol.push(
            text("正在读取专用模型配置…")
                .size(12.5)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        );
        return paper_scroll(scol, p).height(Length::Fill).into();
    }

    let providers = &app.settings_draft.providers;
    let fallback_pair = first_available_pair(providers);

    let render_role_card = |title: &'static str,
                            desc: &'static str,
                            tip: &'static str,
                            role: SpecialModelRole,
                            cur_prov: &str,
                            cur_model: &str|
     -> Element<'a, Message> {
        let is_follow = cur_model.trim().is_empty();
        let pill = if is_follow {
            status_badge("跟随主模型".into(), ink3, p.bg_paper)
        } else {
            let prov_label = provider_display_label(providers, cur_prov);
            status_badge(
                format!("已指定 · {prov_label} / {cur_model}"),
                brand_deep,
                p.brand_soft,
            )
        };

        let follow_btn = button(
            text("跟随主模型（默认）")
                .size(11.5)
                .font(if is_follow { bold_font() } else { semibold_font() })
                .shaping(text::Shaping::Advanced)
                .color(if is_follow { p.brand_ink } else { ink2 }),
        )
        .padding([6, 12])
        .style(flat_button(
            if is_follow { brand } else { p.bg_paper },
            if is_follow { brand } else { p.bg_tint_hover },
            ink1,
            8.0.into(),
        ))
        .on_press(Message::SettingsSetSpecialModel(
            role,
            String::new(),
            String::new(),
        ));

        let custom_btn = {
            let btn = button(
                text("指定专用模型")
                    .size(11.5)
                    .font(if !is_follow { bold_font() } else { semibold_font() })
                    .shaping(text::Shaping::Advanced)
                    .color(if !is_follow { p.brand_ink } else { ink2 }),
            )
            .padding([6, 12])
            .style(flat_button(
                if !is_follow { brand } else { p.bg_paper },
                if !is_follow { brand } else { p.bg_tint_hover },
                ink1,
                8.0.into(),
            ));
            if !is_follow {
                btn
            } else if let Some((fp, fm)) = fallback_pair.clone() {
                btn.on_press(Message::SettingsSetSpecialModel(role, fp, fm))
            } else {
                btn
            }
        };

        let mode_row = row![follow_btn, custom_btn]
            .spacing(6)
            .align_y(Alignment::Center);

        let mut card = column![
            row![
                column![
                    typo::title(title, TitleLevel::H4, p),
                    typo::secondary(desc, p),
                ]
                .spacing(2)
                .width(Length::Fill),
                pill,
            ]
            .spacing(10)
            .align_y(Alignment::Center),
            mode_row,
        ]
        .spacing(10);

        if !is_follow {
            let p_choices = provider_choices(providers, cur_prov);
            let selected_p = p_choices.iter().find(|c| c.id == cur_prov).cloned();
            let first_models: Vec<(String, String)> = providers
                .iter()
                .map(|pr| (pr.id.clone(), pr.models.first().cloned().unwrap_or_default()))
                .collect();
            let prov_picker = pick_list(p_choices, selected_p, move |choice: ProviderChoice| {
                let next_model = first_models
                    .iter()
                    .find(|(id, _)| id == &choice.id)
                    .map(|(_, m)| m.clone())
                    .unwrap_or_default();
                Message::SettingsSetSpecialModel(role, choice.id, next_model)
            })
            .placeholder("选择提供商…")
            .text_size(12.0)
            .padding([7, 10])
            .width(Length::Fill)
            .style(dropdown_style(p))
            .menu_style(dropdown_menu_style(p));

            let m_choices = models_for_provider(providers, cur_prov, cur_model);
            let selected_m = (!cur_model.is_empty()).then(|| cur_model.to_owned());
            let cur_prov_owned = cur_prov.to_owned();
            let model_picker = pick_list(m_choices, selected_m, move |model: String| {
                Message::SettingsSetSpecialModel(role, cur_prov_owned.clone(), model)
            })
            .placeholder("选择模型…")
            .text_size(12.0)
            .padding([7, 10])
            .width(Length::Fill)
            .style(dropdown_style(p))
            .menu_style(dropdown_menu_style(p));

            let selectors = row![
                column![
                    text("1. 服务提供商")
                        .size(11.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                    prov_picker,
                ]
                .spacing(5)
                .width(Length::FillPortion(4)),
                column![
                    text("2. 模型")
                        .size(11.0)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                    model_picker,
                ]
                .spacing(5)
                .width(Length::FillPortion(6)),
            ]
            .spacing(12)
            .width(Length::Fill);

            card = card.push(selectors);
        } else if fallback_pair.is_none() {
            card = card.push(
                text("尚未配置可用提供商模型，请先在「模型与提供商」中添加。")
                    .size(11.5)
                    .shaping(text::Shaping::Advanced)
                    .color(coral),
            );
        }

        card = card.push(
            text(tip)
                .size(11.2)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        );

        container(card)
            .padding(Padding::from([14, 16]))
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 14.0.into()))
            .into()
    };

    scol = scol
        .push(render_role_card(
            "视觉理解模型",
            "Agent 分析截图、UI 渲染图与图片附件时调用",
            "提示：建议选择支持图片输入的多模态模型（如 GPT / Claude / Gemini / VL）；主对话即使选纯文本模型也能正常看图。",
            SpecialModelRole::Visual,
            &app.settings_draft.visual_provider,
            &app.settings_draft.visual_model,
        ))
        .push(render_role_card(
            "子代理委派模型",
            "主 Agent 通过 host.delegate / @virtual 并发派发子任务时调用",
            "提示：想兼顾速度与成本可指定轻量快模型（如 Flash 系列），实现「强主模型编排 + 快模型并发探路」。",
            SpecialModelRole::Delegate,
            &app.settings_draft.delegate_provider,
            &app.settings_draft.delegate_model,
        ));

    // Card 3 · Real Web Search Credential Selector (official DeepSeek providers only)
    let cur_ws = app.settings_draft.web_search_provider.trim();
    let eligible_ds: Vec<&EditableProvider> = providers
        .iter()
        .filter(|pr| !pr.id.trim().is_empty() && is_official_deepseek_url(&pr.url))
        .collect();
    let matched_ds = eligible_ds.iter().copied().find(|pr| pr.id == cur_ws);
    let has_invalid_saved_ws = !cur_ws.is_empty() && matched_ds.is_none();

    let ws_pill = if cur_ws.is_empty() {
        status_badge("已关闭".into(), ink3, p.bg_paper)
    } else if let Some(pr) = matched_ds {
        let key_ready = pr.has_api_key || !pr.api_key_input.trim().is_empty();
        if key_ready {
            status_badge(
                format!("已启用 · {}", provider_display_label(providers, &pr.id)),
                brand_deep,
                p.brand_soft,
            )
        } else {
            status_badge(
                format!("缺少 API Key · {}", pr.id),
                coral,
                p.coral_soft,
            )
        }
    } else {
        status_badge(format!("配置无效 · {cur_ws}"), coral, p.coral_soft)
    };

    let mut ws_options = row![
        button(
            text("关闭联网搜索")
                .size(11.5)
                .font(if cur_ws.is_empty() { bold_font() } else { semibold_font() })
                .shaping(text::Shaping::Advanced)
                .color(if cur_ws.is_empty() { p.brand_ink } else { ink2 }),
        )
        .padding([6, 12])
        .style(flat_button(
            if cur_ws.is_empty() { brand } else { p.bg_paper },
            if cur_ws.is_empty() { brand } else { p.bg_tint_hover },
            ink1,
            8.0.into(),
        ))
        .on_press(Message::SettingsSetWebSearch(String::new())),
    ]
    .spacing(8)
    .align_y(Alignment::Center);

    for pr in &eligible_ds {
        let active = cur_ws == pr.id;
        let key_ready = pr.has_api_key || !pr.api_key_input.trim().is_empty();
        let label = format!(
            "{} ({}) · {}",
            provider_display_label(providers, &pr.id),
            pr.id,
            if key_ready { "已配 Key" } else { "未填 Key" }
        );
        ws_options = ws_options.push(
            button(
                text(label)
                    .size(11.5)
                    .font(if active { bold_font() } else { mono_font() })
                    .shaping(text::Shaping::Advanced)
                    .color(if active {
                        p.brand_ink
                    } else if key_ready {
                        ink1
                    } else {
                        coral
                    }),
            )
            .padding([6, 12])
            .style(flat_button(
                if active { brand } else { p.bg_paper },
                if active { brand } else { p.bg_tint_hover },
                ink1,
                8.0.into(),
            ))
            .on_press(Message::SettingsSetWebSearch(pr.id.clone())),
        );
    }

    let mut ws_card = column![
        row![
            column![
                typo::title("联网搜索凭据", TitleLevel::H4, p),
                typo::secondary(
                    "Agent 联网检索实时网页与外部文档时，复用下方所选的官方 DeepSeek 凭据（api.deepseek.com）",
                    p,
                ),
            ]
            .spacing(2)
            .width(Length::Fill),
            ws_pill,
        ]
        .spacing(10)
        .align_y(Alignment::Center),
        paper_scroll_x(ws_options, p),
    ]
    .spacing(10);

    if has_invalid_saved_ws {
        ws_card = ws_card.push(
            text(format!(
                "当前保存的「{cur_ws}」不是有效的官方 DeepSeek 提供商，联网搜索将无法调用；请选择上方有效凭据或关闭。"
            ))
            .size(11.5)
            .shaping(text::Shaping::Advanced)
            .color(coral),
        );
    }

    if eligible_ds.is_empty()
        || matched_ds.is_some_and(|pr| !pr.has_api_key && pr.api_key_input.trim().is_empty())
    {
        let hint = if eligible_ds.is_empty() {
            "未检测到官方 DeepSeek 提供商（URL 需为 https://api.deepseek.com）。"
        } else {
            "当前选中的 DeepSeek 提供商尚未填写 API Key，联网搜索前请先补全。"
        };
        ws_card = ws_card.push(
            row![
                text(hint)
                    .size(11.2)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2)
                    .width(Length::Fill),
                button(
                    text("去「模型与提供商」配置 →")
                        .size(11.2)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(brand_deep),
                )
                .padding([4, 10])
                .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 8.0.into()))
                .on_press(Message::SelectSettingsTab(SettingsTab::Models)),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
        );
    }

    scol = scol.push(
        container(ws_card)
            .padding(Padding::from([14, 16]))
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 14.0.into())),
    );

    paper_scroll(scol, p).height(Length::Fill).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn official_deepseek_url_matcher_matches_backend_route_rules() {
        assert!(is_official_deepseek_url("https://api.deepseek.com"));
        assert!(is_official_deepseek_url("https://api.deepseek.com/v1"));
        assert!(is_official_deepseek_url("https://API.DEEPSEEK.COM:443/v1"));
        assert!(!is_official_deepseek_url("http://api.deepseek.com/v1"));
        assert!(!is_official_deepseek_url("https://api.deepseek.com:8443/v1"));
        assert!(!is_official_deepseek_url("https://user:pass@api.deepseek.com/v1"));
        assert!(!is_official_deepseek_url("https://proxy.example.com/v1"));
    }

    #[test]
    fn special_model_pickers_expose_all_providers_and_preserve_unlisted_selection() {
        let providers = vec![
            EditableProvider {
                id: "deepseek".into(),
                display_name: "DeepSeek".into(),
                url: "https://api.deepseek.com/v1".into(),
                models: (1..=15).map(|i| format!("ds-m{i}")).collect(),
                has_api_key: true,
                ..EditableProvider::default()
            },
            EditableProvider {
                id: "subapi".into(),
                display_name: "SubAPI 中转".into(),
                url: "https://sub.example.com/v1".into(),
                models: vec!["gpt-6.1-sol".into(), "gpt-6.2-sol".into()],
                has_api_key: true,
                ..EditableProvider::default()
            },
        ];
        let p_choices = provider_choices(&providers, "subapi");
        assert_eq!(p_choices.len(), 2);
        assert_eq!(p_choices[0].label, "DeepSeek");
        assert_eq!(p_choices[1].label, "SubAPI 中转 (subapi)");

        let ds_models = models_for_provider(&providers, "deepseek", "");
        assert_eq!(ds_models.len(), 15, "must not truncate at 12 models");

        let sub_models = models_for_provider(&providers, "subapi", "custom-vision-v1");
        assert_eq!(sub_models[0], "custom-vision-v1");
        assert_eq!(sub_models.len(), 3);
    }
}
