//! Shared reusable UI & Chat components (`views/ui.rs`).
//!
//! Centralizes the shared composer controls (permission button & 3-mode popover,
//! model/effort selector trigger, send/stop/queue/interject controls, studio context pill)
//! so Main Chat (`views/chat`) and Side AI Chat (`views/right_panel/code_chat`) never drift.

use crate::icons::{UiIcon, ui_icon};
use crate::state::{AppRuntime, Message, ModelPickerTarget, PermissionTarget};
use crate::theme::{
    Palette, capsule_cut_radius, flat_button, flat_surface, ghost_button, leaf_stamp_radius, rgba,
};
use crate::views::{bold_font, semibold_font};
use crate::widgets::leaf_dot;
use iced::widget::{button, checkbox, column, container, overlay::menu, pick_list, row, space, text, text_input};
use iced::{Alignment, Border, Color, Element, Length, Padding, Pixels, Shadow, Vector};

/// Truncate a single-line tab/model label to at most `max_chars` Unicode characters.
pub fn truncate_label(name: &str, max_chars: usize) -> String {
    if name.chars().count() > max_chars {
        format!(
            "{}…",
            name.chars()
                .take(max_chars.saturating_sub(1))
                .collect::<String>()
        )
    } else {
        name.to_owned()
    }
}

/// Truncate a single-line label by approximate terminal display units (ASCII=1, CJK/wide=2)
/// so mixed Chinese/English names fit narrow sidebars cleanly without colliding with badges.
pub fn truncate_display_units(name: &str, max_units: usize) -> String {
    if max_units < 2 {
        return name.to_owned();
    }
    let mut used = 0usize;
    let mut out = String::new();
    let mut chars = name.chars().peekable();
    while let Some(ch) = chars.next() {
        let w = if ch.is_ascii() { 1 } else { 2 };
        if used + w > max_units {
            while used + 1 > max_units && !out.is_empty() {
                if let Some(last) = out.pop() {
                    used = used.saturating_sub(if last.is_ascii() { 1 } else { 2 });
                }
            }
            out.push('…');
            return out;
        }
        used += w;
        out.push(ch);
        if used == max_units && chars.peek().is_some() {
            if let Some(last) = out.pop() {
                let _ = last;
            }
            out.push('…');
            return out;
        }
    }
    out
}

/// Shared studio-context metadata chip rendered OUTSIDE/ABOVE user bubbles in both
/// Main Chat and Side AI Chat so studio context never masquerades as user prose.
pub fn view_studio_context_chip<'a>(badge: &str, p: Palette) -> Element<'a, Message> {
    let brand = rgba(p.brand);
    let ink3 = rgba(p.ink_3);
    container(
        row![
            leaf_dot(5.0, brand),
            text(format!("已附带上下文 · {badge}"))
                .size(10.5)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        ]
        .spacing(5)
        .align_y(Alignment::Center),
    )
    .padding([2, 8])
    .style(move |_| flat_surface(p.bg_tint_solid, capsule_cut_radius()))
    .into()
}

/// Shared permission pill button (`执行前询问` / `自动审批` / `完全权限`).
pub fn view_permission_button<'a>(
    app: &AppRuntime,
    target: PermissionTarget,
    on_toggle: Message,
    compact: bool,
    p: Palette,
) -> Element<'a, Message> {
    let ink2 = rgba(p.ink_2);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let (label, icon, bg, fg) = match app.permission_mode(target) {
        "read_only" => ("只读", UiIcon::ShieldCheck, p.bg_tint_solid, ink2),
        "workspace_write" => ("工作区内修改", UiIcon::ShieldCheck, p.bg_tint_solid, ink2),
        "auto_review" => ("自动审批", UiIcon::ShieldCheck, p.bg_tint_solid, ink2),
        "full_access" => ("完全权限", UiIcon::Bolt, p.coral_soft, coral),
        _ => ("执行前询问", UiIcon::ShieldAsk, p.brand_soft, brand_deep),
    };
    let text_size = if compact { 10.5 } else { 11.5 };
    let icon_size = if compact { 12.0 } else { 13.0 };
    let pad = if compact { [4, 7] } else { [5, 10] };

    let mut btn = button(
        row![
            ui_icon(icon, icon_size, fg),
            text(label)
                .size(text_size)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(fg),
            ui_icon(UiIcon::ChevronDown, if compact { 9.5 } else { 10.5 }, fg),
        ]
        .spacing(if compact { 4 } else { 5 })
        .align_y(Alignment::Center),
    )
    .padding(pad)
    .style(flat_button(bg, p.bg_tint_hover, fg, capsule_cut_radius()));

    if !app.permission_saving(target) {
        btn = btn.on_press(on_toggle);
    }
    btn.into()
}

/// Shared 3-mode PermissionPicker popover (`ask` / `auto_review` / `full_access`) —
/// single source of truth for both Main Chat and Side AI Chat.
pub fn view_permission_popover<'a>(
    app: &AppRuntime,
    target: PermissionTarget,
    on_close: Message,
    compact: bool,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);

    let active_mode = app.permission_mode(target);
    let perm_opt = |id: &'static str,
                    title: &'static str,
                    desc: &'static str,
                    icon: UiIcon,
                    icon_fg: Color,
                    icon_bg: Color| {
        let active = active_mode == id;
        let lead: Element<'a, Message> = if compact {
            ui_icon(icon, 14.0, icon_fg)
        } else {
            container(ui_icon(icon, 14.5, icon_fg))
                .width(Length::Fixed(28.0))
                .height(Length::Fixed(28.0))
                .align_x(Alignment::Center)
                .align_y(Alignment::Center)
                .style(move |_| flat_surface(icon_bg, leaf_stamp_radius()))
                .into()
        };
        let mut r = row![
            lead,
            column![
                text(title)
                    .size(if compact { 12.0 } else { 12.5 })
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                text(desc)
                    .size(if compact { 10.5 } else { 11.0 })
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            ]
            .spacing(if compact { 1 } else { 2 })
            .width(Length::Fill),
        ]
        .spacing(if compact { 8 } else { 10 })
        .align_y(Alignment::Center)
        .width(Length::Fill);

        if active {
            r = r.push(ui_icon(UiIcon::Check, if compact { 13.0 } else { 14.0 }, brand));
        }
        button(r)
            .width(Length::Fill)
            .padding(if compact { [6, 8] } else { [8, 10] })
            .style(flat_button(
                if active { p.brand_mist } else { Color::TRANSPARENT },
                p.bg_tint_hover,
                ink1,
                10.0.into(),
            ))
            .on_press(Message::SelectPermissionMode(target, id.to_owned()))
    };

    let header_title = if compact { "权限模式" } else { "工作区操作权限" };
    container(
        column![
            row![
                text(header_title)
                    .size(if compact { 11.5 } else { 12.0 })
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
                space::horizontal(),
                button(ui_icon(UiIcon::Close, 12.0, ink3))
                    .padding(2)
                    .style(ghost_button(ink3, ink1))
                    .on_press(on_close),
            ]
            .align_y(Alignment::Center),
            perm_opt(
                "ask",
                "执行前询问",
                "运行命令或修改文件前先征求你的同意",
                UiIcon::ShieldAsk,
                brand_deep,
                p.brand_soft,
            ),
            perm_opt(
                "auto_review",
                "自动审批",
                "低风险命令自动通过，高风险操作仍需确认",
                UiIcon::ShieldCheck,
                brand_deep,
                p.bg_tint_solid,
            ),
            perm_opt(
                "full_access",
                "完全权限",
                "自动批准所有命令与工具，包含敏感操作",
                UiIcon::Bolt,
                coral,
                p.coral_soft,
            ),
        ]
        .spacing(4),
    )
    .width(Length::Fill)
    .padding(if compact {
        Padding::from([9, 10])
    } else {
        Padding::from([10, 12])
    })
    .style(move |_| flat_surface(p.bg_paper, 14.0.into()))
    .into()
}

/// Shared Model + Per-Model Reasoning Effort + Fast-mode trigger pill.
pub fn view_model_trigger<'a>(
    app: &AppRuntime,
    target: PermissionTarget,
    picker_target: ModelPickerTarget,
    max_chars: usize,
    hide_effort: bool,
    compact: bool,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);

    let active = app.composer_generation(target);
    let model_label = if active.model.is_empty() {
        "选择模型"
    } else {
        &active.model
    };
    let mut m_row = row![
        leaf_dot(if compact { 5.5 } else { 6.0 }, brand),
        text(truncate_label(model_label, max_chars))
            .size(if compact { 11.0 } else { 11.5 })
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(ink1),
    ]
    .spacing(if compact { 4 } else { 5 })
    .align_y(Alignment::Center);

    if !hide_effort && !active.effort.is_empty() {
        m_row = m_row.push(
            text(crate::kernel::effort_word_zh(&active.effort).to_string())
                .size(if compact { 10.0 } else { 10.5 })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        );
    }
    if active.fast
        && app
            .generation_capability(&active)
            .is_some_and(|m| m.fast_mode)
    {
        m_row = m_row.push(
            text("⚡")
                .size(10.0)
                .shaping(text::Shaping::Advanced)
                .color(rgba(p.ochre)),
        );
    }
    m_row = m_row.push(ui_icon(UiIcon::ChevronDown, 10.0, ink3));

    let is_open = app.model_picker.target == Some(picker_target);
    let mut btn = button(m_row)
        .padding(if compact { [4, 7] } else { [5, 10] })
        .style(flat_button(
            if is_open {
                p.bg_tint_solid
            } else {
                Color::TRANSPARENT
            },
            p.bg_tint_hover,
            ink1,
            capsule_cut_radius(),
        ));
    if !app.model_saving(target) {
        btn = btn.on_press(Message::OpenModelPicker(picker_target));
    }
    btn.into()
}

/// Shared Send (`↑`) / Stop (`■`) primary action button for composers.
pub fn view_send_or_stop_btn<'a>(
    running: bool,
    send_enabled: bool,
    on_stop: Message,
    on_send: Message,
    size: f32,
    p: Palette,
) -> Element<'a, Message> {
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let ink3 = rgba(p.ink_3);

    if running {
        button(
            container(ui_icon(UiIcon::StopSquare, (size * 0.42).max(11.0), p.brand_ink))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
        )
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .padding(0)
        .style(flat_button(coral, coral, p.brand_ink, 999.0.into()))
        .on_press(on_stop)
        .into()
    } else if send_enabled {
        button(
            container(ui_icon(UiIcon::ArrowUp, (size * 0.48).max(12.5), p.brand_ink))
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center)
                .align_y(Alignment::Center),
        )
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .padding(0)
        .style(flat_button(brand, brand_deep, p.brand_ink, leaf_stamp_radius()))
        .on_press(on_send)
        .into()
    } else {
        container(ui_icon(UiIcon::ArrowUp, (size * 0.48).max(12.5), ink3))
            .width(Length::Fixed(size))
            .height(Length::Fixed(size))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(move |_| flat_surface(p.bg_tint_hover, leaf_stamp_radius()))
            .into()
    }
}

/// Shared mid-turn `排队` & `插话` buttons when a task is running and draft is non-empty.
pub fn view_queue_interject_btns<'a>(
    on_queue: Message,
    on_interject: Message,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    row![
        button(
            text("排队")
                .size(10.5)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        )
        .padding([4, 7])
        .style(flat_button(
            p.bg_tint_solid,
            p.bg_tint_hover,
            ink1,
            capsule_cut_radius(),
        ))
        .on_press(on_queue),
        button(
            text("插话")
                .size(10.5)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(p.brand_ink),
        )
        .padding([4, 8])
        .style(flat_button(brand, brand_deep, p.brand_ink, capsule_cut_radius()))
        .on_press(on_interject),
    ]
    .spacing(5)
    .align_y(Alignment::Center)
    .into()
}

/// Pure-Paper styled `pick_list` trigger (rounded 8px, hairline border, brand open accent).
pub fn paper_pick_style(
    p: Palette,
) -> impl Fn(&iced::Theme, pick_list::Status) -> pick_list::Style {
    move |_, status| {
        let opened = matches!(status, pick_list::Status::Opened { .. });
        let hovered = matches!(status, pick_list::Status::Hovered);
        pick_list::Style {
            text_color: rgba(p.ink_1),
            placeholder_color: rgba(p.ink_3),
            handle_color: if opened {
                rgba(p.brand)
            } else if hovered {
                rgba(p.ink_1)
            } else {
                rgba(p.ink_3)
            },
            background: if opened {
                p.brand_mist
            } else if hovered {
                p.bg_tint_hover
            } else {
                p.bg_paper
            }
            .into(),
            border: Border {
                color: if opened {
                    rgba(p.brand)
                } else if hovered {
                    rgba(p.ink_4).scale_alpha(0.55)
                } else {
                    rgba(p.ink_4).scale_alpha(0.32)
                },
                width: 1.0,
                radius: 8.0.into(),
            },
        }
    }
}

/// Pure-Paper styled `pick_list` popup overlay menu (soft card, emerald selection pill, soft shadow).
pub fn paper_pick_menu_style(p: Palette) -> impl Fn(&iced::Theme) -> menu::Style {
    move |_| menu::Style {
        background: p.bg_paper.into(),
        border: Border {
            color: rgba(p.ink_4).scale_alpha(0.28),
            width: 1.0,
            radius: 10.0.into(),
        },
        text_color: rgba(p.ink_1),
        selected_text_color: rgba(p.brand_deep),
        selected_background: p.brand_soft.into(),
        shadow: Shadow {
            color: Color::from_rgba(0.0, 0.0, 0.0, 0.14),
            offset: Vector::new(0.0, 6.0),
            blur_radius: 18.0,
        },
    }
}

/// Shared Pure-Paper `pick_list` replacing bare default Iced dropdowns & overlay menus.
pub fn paper_pick_list<'a, T, L, V, M>(
    options: L,
    selected: Option<V>,
    on_selected: impl Fn(T) -> M + 'a,
    p: Palette,
) -> pick_list::PickList<'a, T, L, V, M>
where
    T: ToString + PartialEq + Clone + 'a,
    L: std::borrow::Borrow<[T]> + 'a,
    V: std::borrow::Borrow<T> + 'a,
    M: Clone,
{
    pick_list(options, selected, on_selected)
        .padding([5, 10])
        .text_size(12.0)
        .text_shaping(text::Shaping::Advanced)
        .handle(pick_list::Handle::Arrow {
            size: Some(Pixels(10.0)),
        })
        .style(paper_pick_style(p))
        .menu_style(paper_pick_menu_style(p))
}

/// Pure-Paper styled text input (8px radius, subtle hairline border, brand focus ring).
pub fn paper_input_style(
    p: Palette,
) -> impl Fn(&iced::Theme, text_input::Status) -> text_input::Style {
    move |_, status| {
        let focused = matches!(status, text_input::Status::Focused { .. });
        let hovered = matches!(status, text_input::Status::Hovered);
        text_input::Style {
            background: p.bg_paper.into(),
            border: Border {
                color: if focused {
                    rgba(p.brand)
                } else if hovered {
                    rgba(p.ink_4).scale_alpha(0.55)
                } else {
                    rgba(p.ink_4).scale_alpha(0.32)
                },
                width: 1.0,
                radius: 8.0.into(),
            },
            icon: rgba(p.ink_3),
            placeholder: rgba(p.ink_3),
            value: rgba(p.ink_1),
            selection: p.brand_soft,
        }
    }
}

/// Pure-Paper styled checkbox (emerald fill when checked, hairline rounded box when unchecked).
pub fn paper_checkbox_style(
    p: Palette,
) -> impl Fn(&iced::Theme, checkbox::Status) -> checkbox::Style {
    move |_, status| {
        let (checked, hovered) = match status {
            checkbox::Status::Active { is_checked } => (is_checked, false),
            checkbox::Status::Hovered { is_checked } => (is_checked, true),
            checkbox::Status::Disabled { is_checked } => (is_checked, false),
        };
        checkbox::Style {
            background: if checked {
                rgba(p.brand)
            } else if hovered {
                p.bg_tint_hover
            } else {
                p.bg_paper
            }
            .into(),
            icon_color: p.brand_ink,
            border: Border {
                color: if checked {
                    rgba(p.brand)
                } else if hovered {
                    rgba(p.ink_3)
                } else {
                    rgba(p.ink_4).scale_alpha(0.55)
                },
                width: 1.2,
                radius: 5.0.into(),
            },
            text_color: Some(rgba(p.ink_1)),
        }
    }
}
