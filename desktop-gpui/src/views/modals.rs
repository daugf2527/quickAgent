//! 1:1 GPUI translation of:
//! - `SettingsModal.tsx` (Appearance, Models & Providers CRUD + Discover, Shell & Reasoning, Kernel)
//! - `WorkspaceModal.tsx` (with native OS directory picker)
//! - `ChatHistoryModal.tsx` (`/agent/history/messages`, `/agent/history/media`, `/agent/history/dates`)
//! - `MemoryDialog.tsx` (`/agent/memories` list/edit/forget)
//! - `ProjectNotesDialog.tsx` (`/agent/notes` AGENTS.md editor)

use crate::{
    app::{HistoryScope, HistoryTab, QuickAgentApp, SettingsTab},
    assets::QuickIcon,
    kernel::{build_calendar_month_cells, find_highlight_ranges},
    theme::QuickPalette,
};
use gpui::{
    Context, FontWeight, HighlightStyle, InteractiveElement as _, IntoElement, ParentElement as _,
    StatefulInteractiveElement as _, Styled as _, StyledText, div, img,
    prelude::FluentBuilder as _, px, rgba,
};
use gpui_component::input::Input;

pub fn render_settings_modal(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let tab = app.settings_tab;
    let nav_btn = move |id: &'static str, active: bool, label: &'static str| {
        div()
            .id(id)
            .w_full()
            .px(px(10.))
            .py(px(7.))
            .rounded(px(8.))
            .cursor_pointer()
            .bg(if active { p.active_pill } else { p.sidebar_bg })
            .text_size(px(12.5))
            .font_weight(if active {
                FontWeight::SEMIBOLD
            } else {
                FontWeight::MEDIUM
            })
            .text_color(if active {
                p.sprout_strong
            } else {
                p.text_secondary
            })
            .child(label)
    };

    div()
        .id("settings-modal-backdrop")
        .absolute()
        .inset_0()
        .bg(rgba(0x00000055))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(820.))
                .h(px(560.))
                .rounded(px(16.))
                .bg(p.card_bg)
                .border_1()
                .border_color(p.card_border)
                .overflow_hidden()
                .flex()
                .child(
                    // Left settings navigation
                    div()
                        .w(px(184.))
                        .h_full()
                        .flex_none()
                        .bg(p.sidebar_bg)
                        .border_r_1()
                        .border_color(p.border_subtle)
                        .p(px(12.))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .px(px(8.))
                                .pb(px(10.))
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child("设置与首选项"),
                        )
                        .child(
                            nav_btn(
                                "set-nav-appearance",
                                tab == SettingsTab::Appearance,
                                "外观与主题",
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.settings_tab = SettingsTab::Appearance;
                                cx.notify();
                            })),
                        )
                        .child(
                            nav_btn("set-nav-models", tab == SettingsTab::Models, "模型与提供商")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.settings_tab = SettingsTab::Models;
                                    this.refresh_full_settings(window, cx);
                                    cx.notify();
                                })),
                        )
                        .child(
                            nav_btn("set-nav-shell", tab == SettingsTab::Shell, "推理与终端环境")
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.settings_tab = SettingsTab::Shell;
                                    this.refresh_full_settings(window, cx);
                                    cx.notify();
                                })),
                        )
                        .child(
                            nav_btn("set-nav-kernel", tab == SettingsTab::Kernel, "本地 Rust 内核")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings_tab = SettingsTab::Kernel;
                                    cx.notify();
                                })),
                        ),
                )
                .child(
                    // Right settings body
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .h(px(46.))
                                .flex_none()
                                .px(px(18.))
                                .border_b_1()
                                .border_color(p.border_subtle)
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(14.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(p.text_primary)
                                        .child(match tab {
                                            SettingsTab::Appearance => "外观与主题",
                                            SettingsTab::Models => "模型与提供商配置",
                                            SettingsTab::Shell => "推理强度与终端 Shell 路径",
                                            SettingsTab::Kernel => "本地 Rust 内核状态",
                                        }),
                                )
                                .child(
                                    div()
                                        .id("settings-close-btn")
                                        .w(px(28.))
                                        .h(px(28.))
                                        .rounded(px(6.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(move |s| s.bg(p.hover_bg))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.settings_open = false;
                                            cx.notify();
                                        }))
                                        .child(QuickIcon::PanelClose.svg(14., p.text_muted)),
                                ),
                        )
                        .child(match tab {
                            SettingsTab::Appearance => render_appearance_tab(app, p, cx).into_any_element(),
                            SettingsTab::Models => render_models_providers_tab(app, p, cx).into_any_element(),
                            SettingsTab::Shell => render_shell_reasoning_tab(app, p, cx).into_any_element(),
                            SettingsTab::Kernel => render_kernel_tab(app, p).into_any_element(),
                        }),
                ),
        )
}

fn render_appearance_tab(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    div()
        .flex_1()
        .p(px(20.))
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(
            div()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.text_primary)
                .child("界面配色模式"),
        )
        .child(
            div()
                .flex()
                .gap(px(10.))
                .child(
                    div()
                        .id("set-theme-light")
                        .px(px(16.))
                        .py(px(10.))
                        .rounded(px(10.))
                        .cursor_pointer()
                        .bg(if !app.dark { p.active_pill } else { p.sidebar_bg })
                        .border_1()
                        .border_color(if !app.dark {
                            p.accent_border
                        } else {
                            p.border_subtle
                        })
                        .text_size(px(13.))
                        .text_color(p.text_primary)
                        .on_click(cx.listener(|this, _, window, cx| {
                            if this.dark {
                                this.toggle_theme(window, cx);
                            }
                        }))
                        .child("浅色主题 (Light)"),
                )
                .child(
                    div()
                        .id("set-theme-dark")
                        .px(px(16.))
                        .py(px(10.))
                        .rounded(px(10.))
                        .cursor_pointer()
                        .bg(if app.dark { p.active_pill } else { p.sidebar_bg })
                        .border_1()
                        .border_color(if app.dark {
                            p.accent_border
                        } else {
                            p.border_subtle
                        })
                        .text_size(px(13.))
                        .text_color(p.text_primary)
                        .on_click(cx.listener(|this, _, window, cx| {
                            if !this.dark {
                                this.toggle_theme(window, cx);
                            }
                        }))
                        .child("深色主题 (Dark)"),
                ),
        )
}

fn render_models_providers_tab(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let cur = app.settings.orchestrator_model.clone();
    let providers = &app.full_settings.providers;
    let selected_pid = app.settings_edit_provider_id.clone();

    div()
        .id("set-models-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p(px(18.))
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(
            // Provider editor card
            div()
                .p(px(12.))
                .rounded(px(10.))
                .bg(p.sidebar_bg)
                .border_1()
                .border_color(p.border_subtle)
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child("模型提供商（API Key / Base URL / 模型发现）"),
                        )
                        .child(
                            div()
                                .id("set-new-provider")
                                .px(px(8.))
                                .py(px(3.))
                                .rounded(px(6.))
                                .bg(p.card_bg)
                                .border_1()
                                .border_color(p.border_subtle)
                                .text_size(px(11.))
                                .text_color(p.text_secondary)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.load_provider_into_editor(None, window, cx);
                                }))
                                .child("+ 新增提供商"),
                        ),
                )
                .when(!providers.is_empty(), |el| {
                    el.child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(6.))
                            .children(providers.iter().enumerate().map(|(pi, pr)| {
                                let is_sel = selected_pid.as_deref() == Some(pr.id.as_str());
                                let pid = pr.id.clone();
                                div()
                                    .id(("set-prov-pill", pi))
                                    .px(px(9.))
                                    .py(px(4.))
                                    .rounded(px(7.))
                                    .bg(if is_sel { p.active_pill } else { p.card_bg })
                                    .border_1()
                                    .border_color(if is_sel {
                                        p.accent_border
                                    } else {
                                        p.border_subtle
                                    })
                                    .text_size(px(11.5))
                                    .text_color(if is_sel {
                                        p.sprout_strong
                                    } else {
                                        p.text_primary
                                    })
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.load_provider_into_editor(
                                            Some(pid.clone()),
                                            window,
                                            cx,
                                        );
                                    }))
                                    .child(format!(
                                        "{} ({})",
                                        pr.display_name,
                                        pr.models.len()
                                    ))
                            })),
                    )
                })
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .rounded(px(7.))
                                .border_1()
                                .border_color(p.card_border)
                                .bg(p.card_bg)
                                .px(px(6.))
                                .child(
                                    Input::new(&app.set_prov_id_state)
                                        .bordered(false)
                                        .appearance(false),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .rounded(px(7.))
                                .border_1()
                                .border_color(p.card_border)
                                .bg(p.card_bg)
                                .px(px(6.))
                                .child(
                                    Input::new(&app.set_prov_url_state)
                                        .bordered(false)
                                        .appearance(false),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .rounded(px(7.))
                                .border_1()
                                .border_color(p.card_border)
                                .bg(p.card_bg)
                                .px(px(6.))
                                .child(
                                    Input::new(&app.set_prov_key_state)
                                        .bordered(false)
                                        .appearance(false),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .rounded(px(7.))
                                .border_1()
                                .border_color(p.card_border)
                                .bg(p.card_bg)
                                .px(px(6.))
                                .child(
                                    Input::new(&app.set_prov_models_state)
                                        .bordered(false)
                                        .appearance(false),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            div()
                                .id("set-discover-models")
                                .px(px(10.))
                                .py(px(5.))
                                .rounded(px(7.))
                                .bg(p.card_bg)
                                .border_1()
                                .border_color(p.card_border)
                                .hover(move |s| s.bg(p.hover_bg))
                                .text_size(px(11.5))
                                .text_color(p.text_primary)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.discover_provider_models_action(window, cx);
                                }))
                                .child("自动发现模型"),
                        )
                        .child(
                            div()
                                .id("set-save-provider")
                                .px(px(12.))
                                .py(px(5.))
                                .rounded(px(7.))
                                .bg(p.brand)
                                .hover(move |s| s.bg(p.brand_hover))
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(gpui::white())
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.save_provider_settings(window, cx);
                                }))
                                .child("保存提供商"),
                        ),
                ),
        )
        .child(
            // Specialized models & search (`visual_tool` / `delegate_agent` / `web_search_provider` / `probeImage`)
            div()
                .p(px(12.))
                .rounded(px(10.))
                .bg(p.sidebar_bg)
                .border_1()
                .border_color(p.border_subtle)
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child("视觉工具 / 子代理模型与联网搜索源"),
                        )
                        .child(
                            div()
                                .id("set-probe-image")
                                .px(px(9.))
                                .py(px(3.))
                                .rounded(px(6.))
                                .bg(p.active_pill)
                                .text_size(px(11.))
                                .text_color(p.sprout_strong)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.probe_active_model_image(cx);
                                }))
                                .child("探测视觉能力"),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex_1()
                                .rounded(px(7.))
                                .border_1()
                                .border_color(p.card_border)
                                .bg(p.card_bg)
                                .px(px(6.))
                                .child(
                                    Input::new(&app.set_visual_model_state)
                                        .bordered(false)
                                        .appearance(false),
                                ),
                        )
                        .child(
                            div()
                                .flex_1()
                                .rounded(px(7.))
                                .border_1()
                                .border_color(p.card_border)
                                .bg(p.card_bg)
                                .px(px(6.))
                                .child(
                                    Input::new(&app.set_delegate_model_state)
                                        .bordered(false)
                                        .appearance(false),
                                ),
                        )
                        .child(
                            div()
                                .w(px(150.))
                                .rounded(px(7.))
                                .border_1()
                                .border_color(p.card_border)
                                .bg(p.card_bg)
                                .px(px(6.))
                                .child(
                                    Input::new(&app.set_web_search_state)
                                        .bordered(false)
                                        .appearance(false),
                                ),
                        ),
                ),
        )
        .child(
            div()
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.text_muted)
                .child(format!(
                    "当前默认模型：{}",
                    if cur.is_empty() { "未配置" } else { &cur }
                )),
        )
        .children(app.settings.models.iter().enumerate().map(|(i, m)| {
            let active = m.model_id == cur;
            let pid = m.provider_id.clone();
            let mid = m.model_id.clone();
            div()
                .id(("set-model-row", i))
                .px(px(12.))
                .py(px(8.))
                .rounded(px(9.))
                .cursor_pointer()
                .bg(if active { p.active_pill } else { p.sidebar_bg })
                .border_1()
                .border_color(if active {
                    p.accent_border
                } else {
                    p.border_subtle
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.select_model(pid.clone(), mid.clone(), cx);
                }))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(p.text_primary)
                        .child(m.model_id.clone()),
                )
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(p.text_muted)
                        .child(m.provider_name.clone()),
                )
        }))
}

fn render_shell_reasoning_tab(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let sh = &app.shell_status;
    div()
        .id("set-shell-scroll")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .p(px(20.))
        .flex()
        .flex_col()
        .gap(px(14.))
        .child(
            // ShellSetupDialog panel (`ShellSetupDialog.tsx` parity)
            div()
                .p(px(12.))
                .rounded(px(10.))
                .bg(p.sidebar_bg)
                .border_1()
                .border_color(if sh.available {
                    p.accent_border
                } else {
                    p.amber_border
                })
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if sh.available {
                                    p.sprout_strong
                                } else {
                                    p.amber
                                })
                                .child(if sh.available {
                                    format!("终端依赖已就绪 ({})", sh.os)
                                } else {
                                    "终端 Shell 环境检测（Bash / PowerShell）".into()
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .id("shell-detect-btn")
                                        .px(px(9.))
                                        .py(px(3.))
                                        .rounded(px(6.))
                                        .bg(p.card_bg)
                                        .border_1()
                                        .border_color(p.card_border)
                                        .text_size(px(11.))
                                        .text_color(p.text_primary)
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.detect_shell_env_action(cx);
                                        }))
                                        .child("重新检测"),
                                )
                                .when(!sh.available, |r| {
                                    r.child(
                                        div()
                                            .id("shell-install-btn")
                                            .px(px(9.))
                                            .py(px(3.))
                                            .rounded(px(6.))
                                            .bg(p.brand)
                                            .text_size(px(11.))
                                            .text_color(gpui::white())
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.install_shell_env_action(cx);
                                            }))
                                            .child("一键安装 Shell"),
                                    )
                                }),
                        ),
                )
                .when(!sh.executable.is_empty(), |el| {
                    el.child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.text_muted)
                            .child(format!("可执行文件：{} {}", sh.executable, sh.version)),
                    )
                })
                .when(!sh.error.is_empty(), |el| {
                    el.child(
                        div()
                            .text_size(px(11.5))
                            .text_color(p.danger)
                            .child(sh.error.clone()),
                    )
                })
                .when(
                    app.shell_install_state.running || !app.shell_install_state.message.is_empty(),
                    |el| {
                        let st = &app.shell_install_state;
                        el.child(
                            div()
                                .mt(px(4.))
                                .p(px(8.))
                                .rounded(px(7.))
                                .bg(p.card_bg)
                                .border_1()
                                .border_color(p.border_subtle)
                                .flex()
                                .flex_col()
                                .gap(px(5.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(p.text_secondary)
                                                .child(format!(
                                                    "安装进度 {}% · {} {}",
                                                    st.progress, st.status, st.message
                                                )),
                                        )
                                        .when(st.running, |r| {
                                            r.child(
                                                div()
                                                    .id("shell-install-cancel-set")
                                                    .text_size(px(11.))
                                                    .text_color(p.danger)
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.cancel_shell_install_action(cx);
                                                    }))
                                                    .child("取消"),
                                            )
                                        }),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .h(px(5.))
                                        .rounded(px(999.))
                                        .bg(p.pill_track_bg)
                                        .child(
                                            div()
                                                .h_full()
                                                .w(px((st.progress as f32 * 4.2).min(420.)))
                                                .rounded(px(999.))
                                                .bg(p.brand),
                                        ),
                                ),
                        )
                    },
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_primary)
                        .child("默认推理强度 (Reasoning Effort)"),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .children(
                            [("", "默认"), ("low", "低"), ("medium", "中"), ("high", "高")]
                                .into_iter()
                                .enumerate()
                                .map(|(i, (val, lbl))| {
                                    let active = app.reasoning_effort == val;
                                    let v = val.to_owned();
                                    div()
                                        .id(("set-eff", i))
                                        .px(px(14.))
                                        .py(px(6.))
                                        .rounded(px(8.))
                                        .bg(if active { p.active_pill } else { p.sidebar_bg })
                                        .border_1()
                                        .border_color(if active {
                                            p.accent_border
                                        } else {
                                            p.border_subtle
                                        })
                                        .text_size(px(12.5))
                                        .text_color(if active {
                                            p.sprout_strong
                                        } else {
                                            p.text_primary
                                        })
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.reasoning_effort = v.clone();
                                            cx.notify();
                                        }))
                                        .child(lbl)
                                }),
                        ),
                ),
        )
        .child(
            div()
                .id("set-fast-mode")
                .px(px(12.))
                .py(px(10.))
                .rounded(px(10.))
                .bg(p.sidebar_bg)
                .border_1()
                .border_color(p.border_subtle)
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_between()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.fast_mode = !this.fast_mode;
                    cx.notify();
                }))
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(p.text_primary)
                        .child("启用快速模式 (Fast Mode)"),
                )
                .child(
                    div()
                        .px(px(10.))
                        .py(px(3.))
                        .rounded(px(999.))
                        .bg(if app.fast_mode {
                            p.active_pill
                        } else {
                            p.pill_track_bg
                        })
                        .text_size(px(11.5))
                        .text_color(if app.fast_mode {
                            p.sprout_strong
                        } else {
                            p.text_muted
                        })
                        .child(if app.fast_mode { "已开启" } else { "已关闭" }),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_secondary)
                        .child("Bash 路径（可选，Linux / macOS / Windows Git Bash）"),
                )
                .child(
                    div()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(p.card_border)
                        .bg(p.sidebar_bg)
                        .px(px(6.))
                        .child(
                            Input::new(&app.set_bash_path_state)
                                .bordered(false)
                                .appearance(false),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.text_secondary)
                        .child("PowerShell (pwsh) 路径（可选，Windows / 跨平台）"),
                )
                .child(
                    div()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(p.card_border)
                        .bg(p.sidebar_bg)
                        .px(px(6.))
                        .child(
                            Input::new(&app.set_pwsh_path_state)
                                .bordered(false)
                                .appearance(false),
                        ),
                ),
        )
        .child(
            div()
                .flex()
                .justify_end()
                .child(
                    div()
                        .id("set-save-shell-btn")
                        .px(px(14.))
                        .py(px(7.))
                        .rounded(px(8.))
                        .bg(p.brand)
                        .hover(move |s| s.bg(p.brand_hover))
                        .text_size(px(12.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(gpui::white())
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.save_shell_and_reasoning_settings(window, cx);
                        }))
                        .child("保存配置到内核"),
                ),
        )
}

fn render_kernel_tab(app: &QuickAgentApp, p: QuickPalette) -> impl IntoElement {
    div()
        .flex_1()
        .p(px(20.))
        .flex()
        .flex_col()
        .gap(px(10.))
        .child(
            div()
                .p(px(12.))
                .rounded(px(10.))
                .bg(p.sidebar_bg)
                .border_1()
                .border_color(p.border_subtle)
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .text_size(px(12.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.text_primary)
                        .child(app.kernel_status.clone()),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(p.text_muted)
                        .child(format!(
                            "默认工作区：{}",
                            app.default_workspace.as_deref().unwrap_or("（未设置）")
                        )),
                )
                .child(
                    div()
                        .text_size(px(12.))
                        .text_color(p.text_muted)
                        .child("引擎架构：厚 Rust 内核 + 原生 GPUI（DirectX / Metal / Vulkan）+ wry WebView"),
                ),
        )
}

pub fn render_workspace_modal(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    div()
        .id("ws-modal-backdrop")
        .absolute()
        .inset_0()
        .bg(rgba(0x00000055))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(480.))
                .rounded(px(16.))
                .bg(p.card_bg)
                .border_1()
                .border_color(p.card_border)
                .p(px(20.))
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(15.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child("创建项目"),
                        )
                        .child(
                            div()
                                .id("ws-modal-close")
                                .w(px(26.))
                                .h(px(26.))
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(p.hover_bg))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.workspace_modal_open = false;
                                    cx.notify();
                                }))
                                .child(QuickIcon::PanelClose.svg(14., p.text_muted)),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.text_secondary)
                                .child("项目名称（可选，默认取目录名）"),
                        )
                        .child(
                            div()
                                .rounded(px(8.))
                                .border_1()
                                .border_color(p.card_border)
                                .bg(p.sidebar_bg)
                                .px(px(6.))
                                .child(
                                    Input::new(&app.ws_modal_name_state)
                                        .bordered(false)
                                        .appearance(false),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.text_secondary)
                                        .child("源文件夹完整路径"),
                                )
                                .child(
                                    div()
                                        .id("ws-browse-dir")
                                        .px(px(8.))
                                        .py(px(2.))
                                        .rounded(px(6.))
                                        .bg(p.active_pill)
                                        .text_size(px(11.))
                                        .text_color(p.sprout_strong)
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.browse_workspace_dir(window, cx);
                                        }))
                                        .child("选择目录…"),
                                ),
                        )
                        .child(
                            div()
                                .rounded(px(8.))
                                .border_1()
                                .border_color(p.card_border)
                                .bg(p.sidebar_bg)
                                .px(px(6.))
                                .child(
                                    Input::new(&app.ws_modal_path_state)
                                        .bordered(false)
                                        .appearance(false),
                                ),
                        ),
                )
                .child(
                    div()
                        .pt(px(6.))
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            div()
                                .id("ws-modal-cancel")
                                .px(px(14.))
                                .py(px(6.))
                                .rounded(px(8.))
                                .bg(p.pill_track_bg)
                                .hover(move |s| s.bg(p.hover_bg))
                                .text_size(px(12.5))
                                .text_color(p.text_secondary)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.workspace_modal_open = false;
                                    cx.notify();
                                }))
                                .child("取消"),
                        )
                        .child(
                            div()
                                .id("ws-modal-confirm")
                                .px(px(14.))
                                .py(px(6.))
                                .rounded(px(8.))
                                .bg(p.brand)
                                .hover(move |s| s.bg(p.brand_hover))
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(gpui::white())
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.submit_add_workspace(window, cx);
                                }))
                                .child("创建项目"),
                        ),
                ),
        )
}

/// 1:1 GPUI translation of `ChatHistoryModal.tsx`.
pub fn render_history_modal(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let tab = app.history_tab;
    let scope = app.history_scope;

    div()
        .id("history-modal-backdrop")
        .absolute()
        .inset_0()
        .bg(rgba(0x00000055))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(740.))
                .h(px(560.))
                .rounded(px(16.))
                .bg(p.card_bg)
                .border_1()
                .border_color(p.card_border)
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(
                    div()
                        .px(px(16.))
                        .py(px(12.))
                        .border_b_1()
                        .border_color(p.border_subtle)
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child("查找聊天记录"),
                        )
                        .child(
                            div()
                                .id("hist-close")
                                .w(px(26.))
                                .h(px(26.))
                                .rounded(px(6.))
                                .hover(move |s| s.bg(p.hover_bg))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.history_modal_open = false;
                                    cx.notify();
                                }))
                                .child(QuickIcon::PanelClose.svg(14., p.text_muted)),
                        ),
                )
                .child(
                    // Search bar + Scope + Category tabs
                    div()
                        .px(px(16.))
                        .py(px(10.))
                        .border_b_1()
                        .border_color(p.border_subtle)
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex_1()
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(p.card_border)
                                        .bg(p.sidebar_bg)
                                        .px(px(8.))
                                        .child(
                                            Input::new(&app.history_search_state)
                                                .bordered(false)
                                                .appearance(false),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("hist-do-search")
                                        .px(px(12.))
                                        .py(px(6.))
                                        .rounded(px(8.))
                                        .bg(p.brand)
                                        .text_size(px(12.))
                                        .text_color(gpui::white())
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.refresh_history_search(cx);
                                        }))
                                        .child("搜索"),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(4.))
                                        .children(
                                            [
                                                (HistoryTab::All, "全部"),
                                                (HistoryTab::Images, "图片"),
                                                (HistoryTab::Files, "文件"),
                                                (HistoryTab::Dates, "日期"),
                                            ]
                                            .into_iter()
                                            .enumerate()
                                            .map(|(i, (t, lbl))| {
                                                let active = tab == t;
                                                div()
                                                    .id(("hist-tab", i))
                                                    .px(px(10.))
                                                    .py(px(4.))
                                                    .rounded(px(7.))
                                                    .bg(if active {
                                                        p.active_pill
                                                    } else {
                                                        p.pill_track_bg
                                                    })
                                                    .text_size(px(12.))
                                                    .text_color(if active {
                                                        p.sprout_strong
                                                    } else {
                                                        p.text_secondary
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.history_tab = t;
                                                        this.refresh_history_search(cx);
                                                    }))
                                                    .child(lbl)
                                            }),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(4.))
                                        .children(
                                            [
                                                (HistoryScope::Session, "当前会话"),
                                                (HistoryScope::All, "全部会话"),
                                            ]
                                            .into_iter()
                                            .enumerate()
                                            .map(|(i, (sc, lbl))| {
                                                let active = scope == sc;
                                                div()
                                                    .id(("hist-scope", i))
                                                    .px(px(9.))
                                                    .py(px(3.))
                                                    .rounded(px(6.))
                                                    .bg(if active {
                                                        p.active_pill
                                                    } else {
                                                        p.sidebar_bg
                                                    })
                                                    .text_size(px(11.5))
                                                    .text_color(if active {
                                                        p.sprout_strong
                                                    } else {
                                                        p.text_muted
                                                    })
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        this.history_scope = sc;
                                                        this.refresh_history_search(cx);
                                                    }))
                                                    .child(lbl)
                                            }),
                                        ),
                                ),
                        ),
                )
                .child(
                    div()
                        .id("hist-results-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p(px(16.))
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(match tab {
                            HistoryTab::All => {
                                let needle = app.history_search_state.read(cx).value().to_string();
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(8.))
                                    .when_some(app.history_date_filter.clone(), |el, d| {
                                        el.child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap(px(8.))
                                                .child(
                                                    div()
                                                        .px(px(9.))
                                                        .py(px(3.))
                                                        .rounded(px(999.))
                                                        .bg(p.active_pill)
                                                        .border_1()
                                                        .border_color(p.accent_border)
                                                        .text_size(px(11.5))
                                                        .text_color(p.sprout_strong)
                                                        .child(format!("📅 按日期筛选：{d}")),
                                                )
                                                .child(
                                                    div()
                                                        .id("hist-clear-date")
                                                        .text_size(px(11.5))
                                                        .text_color(p.text_muted)
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.history_date_filter = None;
                                                            this.refresh_history_search(cx);
                                                        }))
                                                        .child("清除筛选"),
                                                ),
                                        )
                                    })
                                    .when(app.history_messages.is_empty(), |el| {
                                        el.child(
                                            div()
                                                .py(px(32.))
                                                .text_size(px(12.5))
                                                .text_color(p.text_muted)
                                                .child("暂无匹配的聊天记录"),
                                        )
                                    })
                                    .children(app.history_messages.iter().enumerate().map(|(i, m)| {
                                        let tid = m.task_id.clone();
                                        let seq = m.seq;
                                        let preview: String = m.text.chars().take(240).collect();
                                        let ranges = find_highlight_ranges(&preview, &needle);
                                        let highlights: Vec<_> = ranges
                                            .into_iter()
                                            .map(|r| {
                                                (
                                                    r,
                                                    HighlightStyle {
                                                        background_color: Some(p.amber_bg),
                                                        color: Some(p.text_primary),
                                                        font_weight: Some(FontWeight::SEMIBOLD),
                                                        ..Default::default()
                                                    },
                                                )
                                            })
                                            .collect();
                                        div()
                                            .id(("hist-msg", i))
                                            .p(px(10.))
                                            .rounded(px(9.))
                                            .bg(p.sidebar_bg)
                                            .border_1()
                                            .border_color(p.border_subtle)
                                            .hover(move |s| s.border_color(p.accent_border))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.jump_to_history_message(tid.clone(), seq, cx);
                                            }))
                                            .flex()
                                            .flex_col()
                                            .gap(px(4.))
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .child(
                                                        div()
                                                            .text_size(px(11.5))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(p.sprout_strong)
                                                            .child(format!(
                                                                "{} · {}",
                                                                m.task_title,
                                                                if m.role == "user" {
                                                                    "我"
                                                                } else {
                                                                    "助手"
                                                                }
                                                            )),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(px(10.5))
                                                            .text_color(p.text_muted)
                                                            .child("点击定位 →"),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(12.5))
                                                    .text_color(p.text_primary)
                                                    .child(if highlights.is_empty() {
                                                        StyledText::new(preview)
                                                    } else {
                                                        StyledText::new(preview)
                                                            .with_highlights(highlights)
                                                    }),
                                            )
                                    }))
                                    .into_any_element()
                            }
                            HistoryTab::Images | HistoryTab::Files => div()
                                .flex()
                                .flex_col()
                                .gap(px(8.))
                                .when(app.history_media.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .py(px(32.))
                                            .text_size(px(12.5))
                                            .text_color(p.text_muted)
                                            .child("暂无匹配的媒体或文件记录"),
                                    )
                                })
                                .children(app.history_media.iter().enumerate().map(|(i, item)| {
                                    let tid = item.task_id.clone();
                                    let path_opt = item.path.clone();
                                    div()
                                        .id(("hist-media", i))
                                        .p(px(10.))
                                        .rounded(px(9.))
                                        .bg(p.sidebar_bg)
                                        .border_1()
                                        .border_color(p.border_subtle)
                                        .cursor_pointer()
                                        .hover(move |s| s.border_color(p.accent_border))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.history_modal_open = false;
                                            if !tid.is_empty() {
                                                this.open_task_from_sidebar(tid.clone(), cx);
                                            }
                                            if let Some(fp) = path_opt.clone() {
                                                this.open_doc_in_editor(fp, window, cx);
                                            }
                                        }))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .text_color(p.text_primary)
                                                .child(item.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .text_size(px(11.))
                                                .text_color(p.text_muted)
                                                .child(format!("{} KB", item.bytes.div_ceil(1024))),
                                        )
                                }))
                                .into_any_element(),
                            HistoryTab::Dates => {
                                let shown_month = app
                                    .history_month
                                    .as_deref()
                                    .filter(|s| !s.is_empty())
                                    .or_else(|| {
                                        (!app.history_calendar.month.is_empty())
                                            .then_some(app.history_calendar.month.as_str())
                                    })
                                    .unwrap_or("2026-11")
                                    .to_owned();
                                let cells = build_calendar_month_cells(
                                    &shown_month,
                                    &app.history_calendar.days,
                                );
                                let weeks: Vec<_> = cells.chunks(7).map(|c| c.to_vec()).collect();
                                div()
                                    .flex()
                                    .flex_col()
                                    .gap(px(12.))
                                    .child(
                                        // Calendar month navigation header
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .px(px(6.))
                                            .child(
                                                div()
                                                    .id("hist-cal-prev")
                                                    .px(px(10.))
                                                    .py(px(4.))
                                                    .rounded(px(7.))
                                                    .bg(p.pill_track_bg)
                                                    .hover(move |s| s.bg(p.hover_bg))
                                                    .text_size(px(12.5))
                                                    .text_color(p.text_primary)
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.shift_history_month(-1, cx);
                                                    }))
                                                    .child("‹ 上个月"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(14.))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(p.text_primary)
                                                    .child(shown_month.clone()),
                                            )
                                            .child(
                                                div()
                                                    .id("hist-cal-next")
                                                    .px(px(10.))
                                                    .py(px(4.))
                                                    .rounded(px(7.))
                                                    .bg(p.pill_track_bg)
                                                    .hover(move |s| s.bg(p.hover_bg))
                                                    .text_size(px(12.5))
                                                    .text_color(p.text_primary)
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.shift_history_month(1, cx);
                                                    }))
                                                    .child("下个月 ›"),
                                            ),
                                    )
                                    .when(!app.history_calendar.months.is_empty(), |col| {
                                        col.child(
                                            div()
                                                .flex()
                                                .flex_wrap()
                                                .gap(px(5.))
                                                .px(px(6.))
                                                .children(
                                                    app.history_calendar
                                                        .months
                                                        .iter()
                                                        .enumerate()
                                                        .map(|(mi, m)| {
                                                            let active = m == &shown_month;
                                                            let m_pick = m.clone();
                                                            div()
                                                                .id(("hist-cal-m", mi))
                                                                .px(px(8.))
                                                                .py(px(2.))
                                                                .rounded(px(999.))
                                                                .bg(if active {
                                                                    p.active_pill
                                                                } else {
                                                                    p.pill_track_bg
                                                                })
                                                                .text_size(px(11.))
                                                                .text_color(if active {
                                                                    p.sprout_strong
                                                                } else {
                                                                    p.text_muted
                                                                })
                                                                .cursor_pointer()
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.history_month =
                                                                            Some(m_pick.clone());
                                                                        this.refresh_history_search(
                                                                            cx,
                                                                        );
                                                                    },
                                                                ))
                                                                .child(m.clone())
                                                        }),
                                                ),
                                        )
                                    })
                                    .child(
                                        // Weekday headers (Monday first, 1:1 with ChatHistoryModal.tsx)
                                        div()
                                            .flex()
                                            .gap(px(6.))
                                            .children(["一", "二", "三", "四", "五", "六", "日"].into_iter().map(|w| {
                                                div()
                                                    .flex_1()
                                                    .py(px(4.))
                                                    .flex()
                                                    .justify_center()
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(p.text_muted)
                                                    .child(w)
                                            })),
                                    )
                                    .children(weeks.into_iter().enumerate().map(|(wi, week)| {
                                        let pad_tail = 7usize.saturating_sub(week.len());
                                        div()
                                            .flex()
                                            .gap(px(6.))
                                            .children(week.into_iter().enumerate().map(|(di, cell)| {
                                                if cell.day == 0 {
                                                    return div().flex_1().h(px(48.)).into_any_element();
                                                }
                                                let has_msgs = cell.count > 0;
                                                let is_sel = app.history_date_filter.as_deref()
                                                    == Some(cell.date.as_str());
                                                let d_click = cell.date.clone();
                                                div()
                                                    .id(("hist-cal-day", wi * 7 + di))
                                                    .flex_1()
                                                    .h(px(48.))
                                                    .rounded(px(8.))
                                                    .bg(if is_sel {
                                                        p.brand
                                                    } else if has_msgs {
                                                        p.active_pill
                                                    } else {
                                                        p.sidebar_bg
                                                    })
                                                    .border_1()
                                                    .border_color(if is_sel {
                                                        p.brand
                                                    } else if has_msgs {
                                                        p.accent_border
                                                    } else {
                                                        p.border_subtle
                                                    })
                                                    .when(has_msgs, |el| {
                                                        el.cursor_pointer()
                                                            .hover(move |s| s.border_color(p.brand))
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.history_tab =
                                                                        HistoryTab::All;
                                                                    this.history_date_filter =
                                                                        Some(d_click.clone());
                                                                    this.refresh_history_search(cx);
                                                                },
                                                            ))
                                                    })
                                                    .flex()
                                                    .flex_col()
                                                    .items_center()
                                                    .justify_center()
                                                    .gap(px(2.))
                                                    .child(
                                                        div()
                                                            .text_size(px(12.5))
                                                            .font_weight(if has_msgs {
                                                                FontWeight::SEMIBOLD
                                                            } else {
                                                                FontWeight::NORMAL
                                                            })
                                                            .text_color(if is_sel {
                                                                gpui::white()
                                                            } else if has_msgs {
                                                                p.sprout_strong
                                                            } else {
                                                                p.text_muted
                                                            })
                                                            .child(format!("{}", cell.day)),
                                                    )
                                                    .when(has_msgs, |el| {
                                                        el.child(
                                                            div()
                                                                .text_size(px(9.5))
                                                                .text_color(if is_sel {
                                                                    gpui::white()
                                                                } else {
                                                                    p.text_muted
                                                                })
                                                                .child(format!("{} 条", cell.count)),
                                                        )
                                                    })
                                                    .into_any_element()
                                            }))
                                            .children((0..pad_tail).map(|_| div().flex_1().h(px(48.))))
                                    }))
                                    .into_any_element()
                            }
                        }),
                ),
        )
}

/// 1:1 GPUI translation of `MemoryDialog.tsx`.
pub fn render_memory_modal(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let title = app
        .memory_modal_project
        .as_ref()
        .map(|(_, t)| format!("AI 的记忆 · {t}"))
        .unwrap_or_else(|| "AI 的记忆".into());

    div()
        .id("memory-modal-backdrop")
        .absolute()
        .inset_0()
        .bg(rgba(0x00000055))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(680.))
                .h(px(520.))
                .rounded(px(16.))
                .bg(p.card_bg)
                .border_1()
                .border_color(p.card_border)
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(
                    div()
                        .px(px(18.))
                        .py(px(12.))
                        .border_b_1()
                        .border_color(p.border_subtle)
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(title),
                        )
                        .child(
                            div()
                                .id("mem-close")
                                .w(px(26.))
                                .h(px(26.))
                                .rounded(px(6.))
                                .hover(move |s| s.bg(p.hover_bg))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.memory_modal_project = None;
                                    this.editing_memory = None;
                                    cx.notify();
                                }))
                                .child(QuickIcon::PanelClose.svg(14., p.text_muted)),
                        ),
                )
                .child(
                    div()
                        .id("mem-list-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .p(px(16.))
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .when(app.memories.is_empty(), |el| {
                            el.child(
                                div()
                                    .py(px(36.))
                                    .text_size(px(12.5))
                                    .text_color(p.text_muted)
                                    .child("这个项目还没有记忆。任务结束后，观察者会把值得记住的经验记在这里。"),
                            )
                        })
                        .children(app.memories.iter().enumerate().map(|(i, m)| {
                            let is_edit = app.editing_memory.as_ref().is_some_and(|(k, id)| {
                                k == &m.kind && *id == m.id
                            });
                            let k_edit = m.kind.clone();
                            let k_del = m.kind.clone();
                            let id = m.id;
                            let summary_edit = m.summary.clone();
                            div()
                                .p(px(12.))
                                .rounded(px(10.))
                                .bg(p.sidebar_bg)
                                .border_1()
                                .border_color(p.border_subtle)
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .px(px(7.))
                                                .py(px(2.))
                                                .rounded(px(5.))
                                                .bg(p.active_pill)
                                                .text_size(px(11.))
                                                .text_color(p.sprout_strong)
                                                .child(m.title.clone()),
                                        )
                                        .when(!is_edit, |row| {
                                            row.child(
                                                div()
                                                    .flex()
                                                    .gap(px(8.))
                                                    .child(
                                                        div()
                                                            .id(("mem-edit", i))
                                                            .text_size(px(11.5))
                                                            .text_color(p.file_link)
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(
                                                                move |this, _, window, cx| {
                                                                    this.editing_memory = Some((
                                                                        k_edit.clone(),
                                                                        id,
                                                                    ));
                                                                    this.memory_edit_state.update(
                                                                        cx,
                                                                        |st, cx| {
                                                                            st.set_value(
                                                                                summary_edit.clone(),
                                                                                window,
                                                                                cx,
                                                                            );
                                                                        },
                                                                    );
                                                                    cx.notify();
                                                                },
                                                            ))
                                                            .child("修改"),
                                                    )
                                                    .child(
                                                        div()
                                                            .id(("mem-del", i))
                                                            .text_size(px(11.5))
                                                            .text_color(p.danger)
                                                            .cursor_pointer()
                                                            .on_click(cx.listener(
                                                                move |this, _, _, cx| {
                                                                    this.forget_memory_item(
                                                                        k_del.clone(),
                                                                        id,
                                                                        cx,
                                                                    );
                                                                },
                                                            ))
                                                            .child("忘掉"),
                                                    ),
                                            )
                                        }),
                                )
                                .child(if is_edit {
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .rounded(px(8.))
                                                .border_1()
                                                .border_color(p.card_border)
                                                .bg(p.card_bg)
                                                .px(px(6.))
                                                .child(
                                                    Input::new(&app.memory_edit_state)
                                                        .bordered(false)
                                                        .appearance(false),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .justify_end()
                                                .gap(px(6.))
                                                .child(
                                                    div()
                                                        .id(("mem-edit-cancel", i))
                                                        .px(px(10.))
                                                        .py(px(4.))
                                                        .rounded(px(6.))
                                                        .bg(p.pill_track_bg)
                                                        .text_size(px(11.5))
                                                        .text_color(p.text_secondary)
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.editing_memory = None;
                                                            cx.notify();
                                                        }))
                                                        .child("取消"),
                                                )
                                                .child(
                                                    div()
                                                        .id(("mem-edit-save", i))
                                                        .px(px(10.))
                                                        .py(px(4.))
                                                        .rounded(px(6.))
                                                        .bg(p.brand)
                                                        .text_size(px(11.5))
                                                        .text_color(gpui::white())
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.save_editing_memory(cx);
                                                        }))
                                                        .child("保存"),
                                                ),
                                        )
                                        .into_any_element()
                                } else {
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap(px(4.))
                                        .child(
                                            div()
                                                .text_size(px(12.5))
                                                .line_height(px(19.))
                                                .text_color(p.text_primary)
                                                .child(m.summary.clone()),
                                        )
                                        .when(!m.details.is_empty(), |el| {
                                            el.child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(p.text_muted)
                                                    .child(m.details.clone()),
                                            )
                                        })
                                        .into_any_element()
                                })
                        })),
                ),
        )
}

/// 1:1 GPUI translation of `ProjectNotesDialog.tsx` (`AGENTS.md`).
pub fn render_notes_modal(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let title = app
        .notes_modal_project
        .as_ref()
        .map(|(_, t)| format!("项目备注 (AGENTS.md) · {t}"))
        .unwrap_or_else(|| "项目备注".into());

    div()
        .id("notes-modal-backdrop")
        .absolute()
        .inset_0()
        .bg(rgba(0x00000055))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(660.))
                .h(px(500.))
                .rounded(px(16.))
                .bg(p.card_bg)
                .border_1()
                .border_color(p.card_border)
                .overflow_hidden()
                .flex()
                .flex_col()
                .child(
                    div()
                        .px(px(18.))
                        .py(px(12.))
                        .border_b_1()
                        .border_color(p.border_subtle)
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(14.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child(title),
                        )
                        .child(
                            div()
                                .id("notes-close")
                                .w(px(26.))
                                .h(px(26.))
                                .rounded(px(6.))
                                .hover(move |s| s.bg(p.hover_bg))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.notes_modal_project = None;
                                    cx.notify();
                                }))
                                .child(QuickIcon::PanelClose.svg(14., p.text_muted)),
                        ),
                )
                .child(
                    div()
                        .px(px(18.))
                        .pt(px(10.))
                        .text_size(px(11.5))
                        .text_color(p.text_muted)
                        .child("写给 AI 的长期说明，保存在项目的 AGENTS.md 里。这个项目里的每次对话都会带上它。"),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .p(px(16.))
                        .child(
                            div()
                                .size_full()
                                .rounded(px(10.))
                                .border_1()
                                .border_color(p.card_border)
                                .bg(p.sidebar_bg)
                                .p(px(6.))
                                .child(
                                    Input::new(&app.notes_editor_state)
                                        .h_full()
                                        .bordered(false)
                                        .appearance(false),
                                ),
                        ),
                )
                .child(
                    div()
                        .px(px(18.))
                        .py(px(12.))
                        .border_t_1()
                        .border_color(p.border_subtle)
                        .flex()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            div()
                                .id("notes-cancel")
                                .px(px(14.))
                                .py(px(6.))
                                .rounded(px(8.))
                                .bg(p.pill_track_bg)
                                .text_size(px(12.5))
                                .text_color(p.text_secondary)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.notes_modal_project = None;
                                    cx.notify();
                                }))
                                .child("取消"),
                        )
                        .child(
                            div()
                                .id("notes-save")
                                .px(px(14.))
                                .py(px(6.))
                                .rounded(px(8.))
                                .bg(p.brand)
                                .hover(move |s| s.bg(p.brand_hover))
                                .text_size(px(12.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(gpui::white())
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.save_project_notes_modal(cx);
                                }))
                                .child("保存"),
                        ),
                ),
        )
}

/// 1:1 GPUI translation of `ImageLightbox.tsx` (full-screen image zoom modal).
pub fn render_image_lightbox(
    path: std::path::PathBuf,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    div()
        .id("image-lightbox-backdrop")
        .absolute()
        .inset_0()
        .bg(rgba(0x000000cc))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .p(px(32.))
        .gap(px(12.))
        .on_click(cx.listener(|this, _, _, cx| {
            this.lightbox_image = None;
            cx.notify();
        }))
        .child(
            img(path.clone())
                .max_w(px(1100.))
                .max_h(px(720.))
                .rounded(px(10.)),
        )
        .child(
            div()
                .px(px(12.))
                .py(px(5.))
                .rounded(px(999.))
                .bg(p.card_bg)
                .text_size(px(12.))
                .text_color(p.text_primary)
                .child(format!(
                    "{} · 点击任意处关闭",
                    path.file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("图片")
                )),
        )
}

/// 1:1 GPUI translation of `ShellSetupDialog.tsx` — auto-pops on startup when local Bash/Pwsh
/// is missing, with live `GET /agent/settings/shell/install` polling progress bar & cancel.
pub fn render_shell_setup_modal(
    app: &QuickAgentApp,
    p: QuickPalette,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let sh = &app.shell_status;
    let inst = &app.shell_install_state;
    div()
        .id("shell-setup-backdrop")
        .absolute()
        .inset_0()
        .bg(rgba(0x00000055))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(520.))
                .rounded(px(14.))
                .bg(p.card_bg)
                .border_1()
                .border_color(p.card_border)
                .p(px(20.))
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .text_size(px(15.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(p.text_primary)
                                .child("配置终端 Shell 运行环境"),
                        )
                        .child(
                            div()
                                .id("shell-modal-close")
                                .text_size(px(14.))
                                .text_color(p.text_muted)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.shell_setup_modal_open = false;
                                    cx.notify();
                                }))
                                .child("✕"),
                        ),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .line_height(px(19.))
                        .text_color(p.text_secondary)
                        .child(format!(
                            "当前系统（{}）未检测到可用的 Bash / PowerShell 终端环境，Agent 执行命令工具需要此依赖。",
                            if sh.os.is_empty() { "local" } else { sh.os.as_str() }
                        )),
                )
                .when(!sh.error.is_empty(), |el| {
                    el.child(
                        div()
                            .p(px(9.))
                            .rounded(px(8.))
                            .bg(p.amber_bg)
                            .border_1()
                            .border_color(p.amber_border)
                            .text_size(px(11.5))
                            .text_color(p.text_primary)
                            .child(sh.error.clone()),
                    )
                })
                .when(inst.running || !inst.message.is_empty(), |el| {
                    el.child(
                        div()
                            .p(px(10.))
                            .rounded(px(8.))
                            .bg(p.sidebar_bg)
                            .border_1()
                            .border_color(p.border_subtle)
                            .flex()
                            .flex_col()
                            .gap(px(6.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(p.text_primary)
                                    .child(format!(
                                        "安装进度：{}% · {} {}",
                                        inst.progress, inst.status, inst.message
                                    )),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .h(px(6.))
                                    .rounded(px(999.))
                                    .bg(p.pill_track_bg)
                                    .child(
                                        div()
                                            .h_full()
                                            .w(px((inst.progress as f32 * 4.5).min(450.)))
                                            .rounded(px(999.))
                                            .bg(p.brand),
                                    ),
                            ),
                    )
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.))
                        .child(
                            div()
                                .id("shell-modal-later")
                                .px(px(12.))
                                .py(px(6.))
                                .rounded(px(7.))
                                .bg(p.pill_track_bg)
                                .text_size(px(12.))
                                .text_color(p.text_secondary)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.shell_setup_modal_open = false;
                                    cx.notify();
                                }))
                                .child("稍后再说"),
                        )
                        .child(
                            div()
                                .id("shell-modal-redetect")
                                .px(px(12.))
                                .py(px(6.))
                                .rounded(px(7.))
                                .bg(p.pill_track_bg)
                                .text_size(px(12.))
                                .text_color(p.text_primary)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.detect_shell_env_action(cx);
                                }))
                                .child("重新检测"),
                        )
                        .child(if inst.running {
                            div()
                                .id("shell-modal-cancel")
                                .px(px(12.))
                                .py(px(6.))
                                .rounded(px(7.))
                                .bg(p.danger)
                                .text_size(px(12.))
                                .text_color(gpui::white())
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.cancel_shell_install_action(cx);
                                }))
                                .child("取消安装")
                        } else {
                            div()
                                .id("shell-modal-install")
                                .px(px(14.))
                                .py(px(6.))
                                .rounded(px(7.))
                                .bg(p.brand)
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(gpui::white())
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.install_shell_env_action(cx);
                                }))
                                .child("一键安装 Shell")
                        }),
                ),
        )
}
