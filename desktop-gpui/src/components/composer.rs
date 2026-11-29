//! 1:1 GPUI translation of `frontend/src/components/Composer.tsx` + `CodexComposer.module.css`.
//!
//! Exact React structure:
//! - Hero mode ONLY: Workspace selector row sits 12px ABOVE the white card (`HeroShell`)
//! - White floating card (`max-width: 760px`, `border-radius: 16px`, `1px` `#d0d5dd` border)
//! - Bottom toolbar:
//!   - Left (`leftControls`): `+` upload button + Permission Pill (`执行前询问` | `自动审批` | `完全权限`)
//!     with exact React Permission Popover (`工作区操作权限`)
//!   - Right (`rightControls`): Model Selector Pill (`ModelSelect` with popover) + circular Send/Stop button

use crate::{
    app::{PermissionMode, QuickAgentApp},
    assets::QuickIcon,
    kernel::{extract_context_usage, workspace_basename},
    theme::{CONVERSATION_MAX_WIDTH, QuickPalette},
};
use gpui::{
    Context, FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _,
    PathBuilder, StatefulInteractiveElement as _, Styled as _, canvas, div, img, point,
    prelude::FluentBuilder as _, px,
};
use gpui_component::input::Input;

/// Draws a crisp GPU circular progress ring matching `ContextRing.tsx`.
fn render_context_ring_arc(percent: u8, track: gpui::Hsla, active: gpui::Hsla) -> impl IntoElement {
    let pct = (percent.min(100) as f32) / 100.0;
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let cx = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5;
            let cy = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5;
            let r = (f32::from(bounds.size.width).min(f32::from(bounds.size.height)) * 0.5 - 1.5)
                .max(2.0);
            let steps = 28usize;

            let mut bg_path = PathBuilder::stroke(px(1.8));
            for i in 0..=steps {
                let ang = (i as f32 / steps as f32) * std::f32::consts::TAU;
                let pt = point(px(cx + r * ang.cos()), px(cy + r * ang.sin()));
                if i == 0 {
                    bg_path.move_to(pt);
                } else {
                    bg_path.line_to(pt);
                }
            }
            if let Ok(built) = bg_path.build() {
                window.paint_path(built, track);
            }

            if pct > 0.01 {
                let arc_steps = ((steps as f32) * pct).ceil().max(2.0) as usize;
                let mut fg_path = PathBuilder::stroke(px(1.9));
                for i in 0..=arc_steps {
                    let t = (i as f32 / arc_steps as f32) * pct;
                    let ang = -std::f32::consts::FRAC_PI_2 + t * std::f32::consts::TAU;
                    let pt = point(px(cx + r * ang.cos()), px(cy + r * ang.sin()));
                    if i == 0 {
                        fg_path.move_to(pt);
                    } else {
                        fg_path.line_to(pt);
                    }
                }
                if let Ok(built) = fg_path.build() {
                    window.paint_path(built, active);
                }
            }
        },
    )
    .w(px(14.))
    .h(px(14.))
    .flex_none()
}

pub fn render_codex_composer(
    app: &QuickAgentApp,
    p: QuickPalette,
    is_hero: bool,
    cx: &mut Context<QuickAgentApp>,
) -> impl IntoElement {
    let running = !is_hero && app.active_task().is_some_and(|t| t.is_running());
    let ws_label = app
        .active_workspace
        .as_deref()
        .or(app.default_workspace.as_deref())
        .map(workspace_basename)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "选择项目".to_owned());

    let model_label = app
        .active_task()
        .map(|t| t.short_model())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            if !app.settings.orchestrator_model.is_empty() {
                Some(
                    app.settings
                        .orchestrator_model
                        .rsplit('/')
                        .next()
                        .unwrap_or(&app.settings.orchestrator_model)
                        .to_owned(),
                )
            } else {
                app.default_model.clone()
            }
        })
        .unwrap_or_else(|| "配置模型".to_owned());

    let perm = app.permission_mode;
    let (perm_icon, perm_label, perm_safe) = match perm {
        PermissionMode::Ask => (QuickIcon::ComposerShieldAsk, "执行前询问", true),
        PermissionMode::AutoReview => (QuickIcon::ComposerShieldAuto, "自动审批", false),
        PermissionMode::FullAccess => (QuickIcon::ComposerFullAccess, "完全权限", false),
    };

    let has_draft = !app.composer_state.read(cx).value().trim().is_empty()
        || !app.pending_attachments.is_empty();
    let ctx_usage = if is_hero {
        None
    } else {
        extract_context_usage(&app.events)
    };

    div()
        .w_full()
        .flex()
        .justify_center()
        .px(px(if is_hero { 0. } else { 16. }))
        .pb(px(if is_hero { 0. } else { 16. }))
        .pt(px(if is_hero { 0. } else { 6. }))
        .child(
            div()
                .w_full()
                .max_w(px(CONVERSATION_MAX_WIDTH))
                .relative()
                .flex()
                .flex_col()
                // Hero-only Layer 1: Workspace row sitting 12px above the card (Composer.tsx:485)
                .when(is_hero, |el| {
                    el.child(
                        div()
                            .mb(px(12.))
                            .pl(px(8.))
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .id("hero-ws-picker")
                                    .px(px(10.))
                                    .py(px(5.))
                                    .rounded(px(8.))
                                    .cursor_pointer()
                                    .hover(move |s| s.bg(p.hover_bg))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(p.text_secondary)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.cycle_workspace(cx);
                                    }))
                                    .child(QuickIcon::SidebarFolder.svg(16., p.text_muted))
                                    .child(ws_label)
                                    .child(QuickIcon::SidebarChevronDown.svg(12., p.text_muted)),
                            ),
                    )
                })
                // Permission Popover (exact 3 modes from Composer.tsx:791-863)
                .when(app.perm_menu_open, |el| {
                    let opt = move |id: &'static str,
                                    mode: PermissionMode,
                                    icon: QuickIcon,
                                    title: &'static str,
                                    desc: &'static str,
                                    warn: bool| {
                        let selected = perm == mode;
                        div()
                            .id(id)
                            .w_full()
                            .px(px(10.))
                            .py(px(8.))
                            .rounded(px(8.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.hover_bg))
                            .flex()
                            .items_start()
                            .gap(px(10.))
                            .child(
                                div().pt(px(2.)).child(icon.svg(
                                    14.,
                                    if warn { p.amber } else { p.text_secondary },
                                )),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .flex()
                                    .flex_col()
                                    .gap(px(2.))
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(p.text_primary)
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.5))
                                            .line_height(px(16.))
                                            .text_color(p.text_muted)
                                            .child(desc),
                                    ),
                            )
                            .when(selected, |row| {
                                row.child(
                                    div()
                                        .flex_none()
                                        .text_size(px(13.))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(p.brand)
                                        .child("✓"),
                                )
                            })
                    };

                    el.child(
                        div()
                            .absolute()
                            .bottom(px(54.))
                            .left(px(8.))
                            .w(px(340.))
                            .rounded(px(12.))
                            .bg(p.card_bg)
                            .border_1()
                            .border_color(p.card_border)
                            .p(px(6.))
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .px(px(10.))
                                    .py(px(6.))
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_muted)
                                    .child("工作区操作权限"),
                            )
                            .child(
                                opt(
                                    "perm-opt-ask",
                                    PermissionMode::Ask,
                                    QuickIcon::ComposerShieldAsk,
                                    "执行前询问",
                                    "运行命令、访问跨项目目录或打开浏览器前先询问；敏感凭据与宿主保护规则始终生效。",
                                    false,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.permission_mode = PermissionMode::Ask;
                                    this.perm_menu_open = false;
                                    cx.notify();
                                })),
                            )
                            .child(
                                opt(
                                    "perm-opt-auto",
                                    PermissionMode::AutoReview,
                                    QuickIcon::ComposerShieldAuto,
                                    "自动审批",
                                    "需要确认的操作先由 AI 对照你的要求审查：明确该做的直接放行，拿不准时再问你。",
                                    false,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.permission_mode = PermissionMode::AutoReview;
                                    this.perm_menu_open = false;
                                    cx.notify();
                                })),
                            )
                            .child(
                                opt(
                                    "perm-opt-full",
                                    PermissionMode::FullAccess,
                                    QuickIcon::ComposerFullAccess,
                                    "完全权限",
                                    "不再询问，agent 自己运行命令和浏览器。适合说完就交给它、不想被打断的时候。",
                                    true,
                                )
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if this.permission_mode == PermissionMode::FullAccess {
                                        this.perm_menu_open = false;
                                    } else {
                                        this.confirm_full_access = true;
                                    }
                                    cx.notify();
                                })),
                            )
                            .when(app.confirm_full_access, |box_el| {
                                box_el.child(
                                    div()
                                        .mt(px(4.))
                                        .p(px(9.))
                                        .rounded(px(8.))
                                        .bg(p.amber_bg)
                                        .border_1()
                                        .border_color(p.amber_border)
                                        .flex()
                                        .flex_col()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(p.text_primary)
                                                .child("确认开启「完全权限」？开启后 agent 将直接执行命令、读写工作区和浏览器，不再逐条弹窗确认。"),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .justify_end()
                                                .gap(px(6.))
                                                .child(
                                                    div()
                                                        .id("perm-full-cancel")
                                                        .px(px(8.))
                                                        .py(px(3.))
                                                        .rounded(px(5.))
                                                        .bg(p.card_bg)
                                                        .text_size(px(11.))
                                                        .text_color(p.text_secondary)
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.confirm_full_access = false;
                                                            cx.notify();
                                                        }))
                                                        .child("取消"),
                                                )
                                                .child(
                                                    div()
                                                        .id("perm-full-confirm")
                                                        .px(px(8.))
                                                        .py(px(3.))
                                                        .rounded(px(5.))
                                                        .bg(p.danger)
                                                        .text_size(px(11.))
                                                        .text_color(gpui::white())
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.permission_mode =
                                                                PermissionMode::FullAccess;
                                                            this.confirm_full_access = false;
                                                            this.perm_menu_open = false;
                                                            cx.notify();
                                                        }))
                                                        .child("确认开启"),
                                                ),
                                        ),
                                )
                            }),
                    )
                })
                // `@file` / `/command` autocomplete popup (1:1 with Composer.tsx)
                .when(!app.composer_suggestions.is_empty(), |el| {
                    el.child(
                        div()
                            .id("composer-suggest-popover")
                            .absolute()
                            .bottom(px(58.))
                            .left(px(10.))
                            .w(px(360.))
                            .max_h(px(210.))
                            .overflow_y_scroll()
                            .rounded(px(10.))
                            .bg(p.card_bg)
                            .border_1()
                            .border_color(p.card_border)
                            .p(px(5.))
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .children(app.composer_suggestions.iter().enumerate().map(
                                |(si, (label, detail, insert))| {
                                    let ins = insert.clone();
                                    div()
                                        .id(("comp-sug", si))
                                        .px(px(9.))
                                        .py(px(5.))
                                        .rounded(px(6.))
                                        .hover(move |s| s.bg(p.hover_bg))
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.apply_composer_suggestion(&ins, window, cx);
                                        }))
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(8.))
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(12.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(p.text_primary)
                                                .child(label.clone()),
                                        )
                                        .when(!detail.is_empty(), |r| {
                                            r.child(
                                                div()
                                                    .max_w(px(150.))
                                                    .truncate()
                                                    .text_size(px(11.))
                                                    .text_color(p.text_muted)
                                                    .child(detail.clone()),
                                            )
                                        })
                                },
                            )),
                    )
                })
                // Model Picker Popover (anchored above right-side ModelSelect)
                .when(app.model_menu_open, |el| {
                    let models = app.settings.models.clone();
                    let cur_model = app.settings.orchestrator_model.clone();
                    el.child(
                        div()
                            .id("model-popover-scroll")
                            .absolute()
                            .bottom(px(54.))
                            .right(px(46.))
                            .w(px(280.))
                            .max_h(px(260.))
                            .overflow_y_scroll()
                            .rounded(px(12.))
                            .bg(p.card_bg)
                            .border_1()
                            .border_color(p.card_border)
                            .p(px(6.))
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .px(px(10.))
                                    .py(px(5.))
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(p.text_muted)
                                    .child("切换默认模型"),
                            )
                            .when(models.is_empty(), |box_el| {
                                box_el.child(
                                    div()
                                        .px(px(10.))
                                        .py(px(8.))
                                        .text_size(px(12.))
                                        .text_color(p.text_muted)
                                        .child("暂未读取到已配置的模型列表"),
                                )
                            })
                            .children(models.into_iter().enumerate().map(|(mi, opt)| {
                                let selected = opt.model_id == cur_model;
                                let pid = opt.provider_id.clone();
                                let mid = opt.model_id.clone();
                                let short = opt
                                    .model_id
                                    .rsplit('/')
                                    .next()
                                    .unwrap_or(&opt.model_id)
                                    .to_owned();
                                div()
                                    .id(("model-opt", mi))
                                    .px(px(10.))
                                    .py(px(6.))
                                    .rounded(px(7.))
                                    .cursor_pointer()
                                    .bg(if selected { p.active_pill } else { p.card_bg })
                                    .hover(move |s| s.bg(p.hover_bg))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.select_model(pid.clone(), mid.clone(), cx);
                                    }))
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .truncate()
                                            .text_size(px(12.5))
                                            .font_weight(if selected {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(p.text_primary)
                                            .child(short),
                                    )
                                    .child(
                                        div()
                                            .flex_none()
                                            .text_size(px(11.))
                                            .text_color(p.text_muted)
                                            .child(opt.provider_name),
                                    )
                            }))
                            // Reasoning effort & Fast mode controls (1:1 with ModelSelect.tsx)
                            .child(
                                div()
                                    .mt(px(4.))
                                    .pt(px(6.))
                                    .px(px(6.))
                                    .border_t_1()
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
                                                    .text_size(px(11.))
                                                    .text_color(p.text_muted)
                                                    .child("推理强度"),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .gap(px(3.))
                                                    .children(
                                                        [
                                                            ("", "默认"),
                                                            ("low", "低"),
                                                            ("medium", "中"),
                                                            ("high", "高"),
                                                        ]
                                                        .into_iter()
                                                        .enumerate()
                                                        .map(|(ei, (val, lbl))| {
                                                            let active =
                                                                app.reasoning_effort == val;
                                                            let v = val.to_owned();
                                                            div()
                                                                .id(("eff-opt", ei))
                                                                .px(px(6.))
                                                                .py(px(2.))
                                                                .rounded(px(5.))
                                                                .bg(if active {
                                                                    p.active_pill
                                                                } else {
                                                                    p.pill_track_bg
                                                                })
                                                                .text_size(px(10.5))
                                                                .text_color(if active {
                                                                    p.sprout_strong
                                                                } else {
                                                                    p.text_secondary
                                                                })
                                                                .cursor_pointer()
                                                                .on_click(cx.listener(
                                                                    move |this, _, _, cx| {
                                                                        this.reasoning_effort =
                                                                            v.clone();
                                                                        cx.notify();
                                                                    },
                                                                ))
                                                                .child(lbl)
                                                        }),
                                                    ),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .id("fast-mode-toggle")
                                            .px(px(4.))
                                            .py(px(3.))
                                            .rounded(px(6.))
                                            .hover(move |s| s.bg(p.hover_bg))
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
                                                    .text_size(px(11.5))
                                                    .text_color(p.text_secondary)
                                                    .child("快速模式 (Fast Mode)"),
                                            )
                                            .child(
                                                div()
                                                    .px(px(6.))
                                                    .py(px(1.))
                                                    .rounded(px(999.))
                                                    .bg(if app.fast_mode {
                                                        p.active_pill
                                                    } else {
                                                        p.pill_track_bg
                                                    })
                                                    .text_size(px(10.5))
                                                    .text_color(if app.fast_mode {
                                                        p.sprout_strong
                                                    } else {
                                                        p.text_muted
                                                    })
                                                    .child(if app.fast_mode {
                                                        "开启"
                                                    } else {
                                                        "关闭"
                                                    }),
                                            ),
                                    ),
                            ),
                    )
                })
                // Layer 2: White Floating Input Card (Composer.tsx:534)
                .child(
                    div()
                        .w_full()
                        .rounded(px(16.))
                        .bg(p.card_bg)
                        .border_1()
                        .border_color(p.card_border)
                        .px(px(12.))
                        .pt(px(10.))
                        .pb(px(10.))
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                            let key = ev.keystroke.key.to_lowercase();
                            if (ev.keystroke.modifiers.control || ev.keystroke.modifiers.platform)
                                && key == "v"
                            {
                                if this.paste_clipboard_attachment(false, cx) {
                                    cx.stop_propagation();
                                }
                                return;
                            }
                            if key == "up" {
                                let cur = this.composer_state.read(cx).value();
                                if cur.trim().is_empty() || this.prompt_history_cursor.is_some() {
                                    this.cycle_prompt_history(true, window, cx);
                                    cx.stop_propagation();
                                }
                            } else if key == "down" && this.prompt_history_cursor.is_some() {
                                this.cycle_prompt_history(false, window, cx);
                                cx.stop_propagation();
                            }
                        }))
                        .when(!app.pending_attachments.is_empty(), |card| {
                            card.child(
                                div()
                                    .flex()
                                    .flex_wrap()
                                    .gap(px(6.))
                                    .children(app.pending_attachments.iter().enumerate().map(
                                        |(ai, path)| {
                                            let name = path
                                                .file_name()
                                                .and_then(|s| s.to_str())
                                                .unwrap_or("file")
                                                .to_owned();
                                            let ext = path
                                                .extension()
                                                .and_then(|s| s.to_str())
                                                .unwrap_or("")
                                                .to_lowercase();
                                            let is_img = matches!(
                                                ext.as_str(),
                                                "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp"
                                            );
                                            let size_kb = std::fs::metadata(path)
                                                .map(|m| m.len().div_ceil(1024))
                                                .unwrap_or(0);
                                            div()
                                                .id(("draft-att", ai))
                                                .px(px(8.))
                                                .py(px(4.))
                                                .rounded(px(8.))
                                                .bg(p.sidebar_bg)
                                                .border_1()
                                                .border_color(p.border_subtle)
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .when(is_img, |el| {
                                                    el.child(
                                                        img(path.clone())
                                                            .w(px(26.))
                                                            .h(px(26.))
                                                            .rounded(px(4.)),
                                                    )
                                                })
                                                .child(
                                                    div()
                                                        .max_w(px(160.))
                                                        .truncate()
                                                        .text_size(px(11.5))
                                                        .text_color(p.text_primary)
                                                        .child(format!("{name} · {size_kb} KB")),
                                                )
                                                .child(
                                                    div()
                                                        .id(("draft-att-rm", ai))
                                                        .text_size(px(11.))
                                                        .text_color(p.text_muted)
                                                        .cursor_pointer()
                                                        .hover(move |s| s.text_color(p.danger))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                if ai < this.pending_attachments.len()
                                                                {
                                                                    this.pending_attachments
                                                                        .remove(ai);
                                                                    cx.notify();
                                                                }
                                                            },
                                                        ))
                                                        .child("×"),
                                                )
                                        },
                                    )),
                            )
                        })
                        .child(
                            Input::new(&app.composer_state)
                                .bordered(false)
                                .appearance(false),
                        )
                        .child(
                            // Exact React toolbar: left = [+, PermissionPill], right = [ModelSelect, Send/Stop]
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(
                                            div()
                                                .id("composer-upload-btn")
                                                .w(px(28.))
                                                .h(px(28.))
                                                .rounded(px(8.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .hover(move |s| s.bg(p.hover_bg))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.pick_attachments(cx);
                                                }))
                                                .child(QuickIcon::SidebarPlus.svg(16., p.text_muted)),
                                        )
                                        .child(
                                            div()
                                                .id("composer-paste-img-btn")
                                                .h(px(28.))
                                                .px(px(7.))
                                                .rounded(px(8.))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .hover(move |s| s.bg(p.hover_bg))
                                                .text_size(px(11.5))
                                                .text_color(p.text_muted)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.paste_clipboard_attachment(true, cx);
                                                }))
                                                .child("贴图"),
                                        )
                                        .when(!app.prompt_history.is_empty(), |row| {
                                            row.child(
                                                div()
                                                    .id("composer-hist-up")
                                                    .h(px(24.))
                                                    .px(px(5.))
                                                    .rounded(px(6.))
                                                    .hover(move |s| s.bg(p.hover_bg))
                                                    .flex()
                                                    .items_center()
                                                    .text_size(px(11.))
                                                    .text_color(p.text_muted)
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.cycle_prompt_history(true, window, cx);
                                                    }))
                                                    .child("↑"),
                                            )
                                            .child(
                                                div()
                                                    .id("composer-hist-down")
                                                    .h(px(24.))
                                                    .px(px(5.))
                                                    .rounded(px(6.))
                                                    .hover(move |s| s.bg(p.hover_bg))
                                                    .flex()
                                                    .items_center()
                                                    .text_size(px(11.))
                                                    .text_color(p.text_muted)
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.cycle_prompt_history(false, window, cx);
                                                    }))
                                                    .child("↓"),
                                            )
                                        })
                                        .child(
                                            div()
                                                .id("composer-perm-pill")
                                                .h(px(28.))
                                                .px(px(10.))
                                                .rounded_full()
                                                .cursor_pointer()
                                                .border_1()
                                                .border_color(if perm_safe {
                                                    p.accent_border
                                                } else {
                                                    p.border_subtle
                                                })
                                                .bg(if perm_safe {
                                                    p.active_pill
                                                } else {
                                                    p.pill_track_bg
                                                })
                                                .hover(move |s| {
                                                    s.bg(if perm_safe {
                                                        p.active_hover
                                                    } else {
                                                        p.hover_bg
                                                    })
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.model_menu_open = false;
                                                    this.perm_menu_open = !this.perm_menu_open;
                                                    cx.notify();
                                                }))
                                                .flex()
                                                .items_center()
                                                .gap(px(5.))
                                                .text_size(px(12.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(if perm_safe {
                                                    p.sprout_strong
                                                } else {
                                                    p.text_secondary
                                                })
                                                .child(perm_icon.svg(
                                                    14.,
                                                    if perm_safe {
                                                        p.sprout_strong
                                                    } else if perm == PermissionMode::FullAccess {
                                                        p.amber
                                                    } else {
                                                        p.text_secondary
                                                    },
                                                ))
                                                .child(perm_label),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(8.))
                                        .when_some(ctx_usage, |row, usage| {
                                            let tone = if usage.percent >= 80 {
                                                p.amber
                                            } else {
                                                p.brand
                                            };
                                            row.child(
                                                div()
                                                    .px(px(7.))
                                                    .py(px(3.))
                                                    .rounded_full()
                                                    .bg(p.pill_track_bg)
                                                    .border_1()
                                                    .border_color(p.border_subtle)
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .text_size(px(11.))
                                                    .text_color(p.text_muted)
                                                    .child(render_context_ring_arc(
                                                        usage.percent,
                                                        p.border_subtle,
                                                        tone,
                                                    ))
                                                    .child(format!(
                                                        "{}% ({}k/{}k)",
                                                        usage.percent,
                                                        usage.used / 1000,
                                                        usage.budget / 1000
                                                    )),
                                            )
                                        })
                                        .child(
                                            div()
                                                .id("composer-model-select")
                                                .h(px(28.))
                                                .px(px(10.))
                                                .rounded_full()
                                                .cursor_pointer()
                                                .hover(move |s| s.bg(p.hover_bg))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.perm_menu_open = false;
                                                    this.model_menu_open = !this.model_menu_open;
                                                    cx.notify();
                                                }))
                                                .flex()
                                                .items_center()
                                                .gap(px(5.))
                                                .text_size(px(12.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(p.text_secondary)
                                                .child(model_label)
                                                .child(
                                                    QuickIcon::SidebarChevronDown
                                                        .svg(12., p.text_muted),
                                                ),
                                        )
                                        .when(running && has_draft, |row| {
                                            row.child(
                                                div()
                                                    .id("composer-interject-btn")
                                                    .h(px(28.))
                                                    .px(px(10.))
                                                    .rounded_full()
                                                    .bg(p.brand)
                                                    .hover(move |s| s.bg(p.brand_hover))
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(gpui::white())
                                                    .cursor_pointer()
                                                    .flex()
                                                    .items_center()
                                                    .on_click(cx.listener(|this, _, window, cx| {
                                                        this.interject_from_composer(window, cx);
                                                    }))
                                                    .child("插话"),
                                            )
                                        })
                                        .child(if running {
                                            div()
                                                .id("composer-stop-btn")
                                                .w(px(30.))
                                                .h(px(30.))
                                                .rounded_full()
                                                .bg(p.text_primary)
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.cancel_active_task(cx);
                                                }))
                                                .child(QuickIcon::ComposerStop.svg(13., p.bg_main))
                                        } else {
                                            div()
                                                .id("composer-send-btn")
                                                .w(px(30.))
                                                .h(px(30.))
                                                .rounded_full()
                                                .bg(if has_draft { p.brand } else { p.hover_bg })
                                                .when(has_draft, |btn| {
                                                    btn.hover(move |s| s.bg(p.brand_hover))
                                                        .cursor_pointer()
                                                })
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    this.submit_prompt(None, window, cx);
                                                }))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(QuickIcon::ComposerSend.svg(
                                                    15.,
                                                    if has_draft {
                                                        gpui::white()
                                                    } else {
                                                        p.text_muted
                                                    },
                                                ))
                                        }),
                                ),
                        ),
                ),
        )
}
