use crate::icons::{UiIcon, chevron_icon, plan_check_icon, ui_icon};
use crate::kernel::workspace_basename;
use crate::state::*;
use crate::theme::*;
use crate::views::{mono_font, semibold_font, ui_font};
use crate::widgets::{leaf_dot, plan_progress_ring};
use iced::border::Radius;
use iced::widget::{button, column, container, image, row, space, text};
use iced::{Alignment, Background, Border, Color, ContentFit, Element, Length, Padding, Shadow};

use super::truncate_single_line;

fn is_step_done(status: &str) -> bool {
    matches!(status, "completed" | "done")
}

fn is_step_running(status: &str) -> bool {
    matches!(status, "in_progress" | "running")
}

fn is_step_blocked(status: &str) -> bool {
    status == "blocked"
}

fn is_step_failed(status: &str) -> bool {
    matches!(status, "interrupted" | "failed")
}

#[derive(Clone, Copy)]
struct PlanChrome {
    card_bg: Color,
    card_border: Color,
    header_hover: Color,
    divider: Color,
    track_bg: Color,
    rail_done: Color,
    rail_idle: Color,
    done_border: Color,
    active_border: Color,
    blocked_border: Color,
    failed_border: Color,
    stale_border: Color,
    chevron_bg: Color,
    brand_hex: &'static str,
}

fn plan_chrome(tone: PaperTone, p: Palette) -> PlanChrome {
    match tone {
        PaperTone::PureWhite => PlanChrome {
            card_bg: p.bg_paper,
            card_border: Color::from_rgb8(0xE1, 0xEB, 0xE6),
            header_hover: Color::from_rgb8(0xF6, 0xFA, 0xF8),
            divider: Color::from_rgb8(0xEB, 0xF2, 0xEE),
            track_bg: Color::from_rgb8(0xE5, 0xEE, 0xEA),
            rail_done: Color::from_rgb8(0xB3, 0xDF, 0xCE),
            rail_idle: Color::from_rgb8(0xDC, 0xE5, 0xE1),
            done_border: Color::from_rgb8(0xBF, 0xE4, 0xD5),
            active_border: Color::from_rgb8(0xC3, 0xE5, 0xD7),
            blocked_border: Color::from_rgb8(0xEE, 0xD5, 0x9C),
            failed_border: Color::from_rgb8(0xF2, 0xC1, 0xB6),
            stale_border: Color::from_rgb8(0xDD, 0xE7, 0xE2),
            chevron_bg: p.bg_tint_solid,
            brand_hex: "#1D9E75",
        },
        PaperTone::WarmCotton => PlanChrome {
            card_bg: Color::from_rgb8(0xFD, 0xFC, 0xF9),
            card_border: Color::from_rgb8(0xE3, 0xDD, 0xD0),
            header_hover: Color::from_rgb8(0xF5, 0xF2, 0xEA),
            divider: Color::from_rgb8(0xEC, 0xE7, 0xDC),
            track_bg: Color::from_rgb8(0xE5, 0xE0, 0xD4),
            rail_done: Color::from_rgb8(0xB5, 0xDA, 0xC9),
            rail_idle: Color::from_rgb8(0xDD, 0xD7, 0xCA),
            done_border: Color::from_rgb8(0xBF, 0xDF, 0xCF),
            active_border: Color::from_rgb8(0xC2, 0xDF, 0xD0),
            blocked_border: Color::from_rgb8(0xE4, 0xCC, 0x99),
            failed_border: Color::from_rgb8(0xEA, 0xBF, 0xB4),
            stale_border: Color::from_rgb8(0xDF, 0xD9, 0xCA),
            chevron_bg: p.bg_tint_solid,
            brand_hex: "#1B936D",
        },
        PaperTone::FlatInk => PlanChrome {
            card_bg: Color::from_rgb8(0x16, 0x1E, 0x1C),
            card_border: Color::from_rgb8(0x25, 0x33, 0x2F),
            header_hover: Color::from_rgb8(0x1C, 0x27, 0x24),
            divider: Color::from_rgb8(0x20, 0x2C, 0x29),
            track_bg: Color::from_rgb8(0x23, 0x30, 0x2C),
            rail_done: Color::from_rgb8(0x27, 0x4E, 0x40),
            rail_idle: Color::from_rgb8(0x2A, 0x37, 0x33),
            done_border: Color::from_rgb8(0x26, 0x4C, 0x3F),
            active_border: Color::from_rgb8(0x27, 0x52, 0x44),
            blocked_border: Color::from_rgb8(0x55, 0x44, 0x22),
            failed_border: Color::from_rgb8(0x5B, 0x33, 0x2B),
            stale_border: Color::from_rgb8(0x2B, 0x3A, 0x35),
            chevron_bg: p.bg_tint_hover,
            brand_hex: "#29BE8F",
        },
    }
}

fn bordered_surface(bg: Color, border_color: Color, width: f32, radius: Radius) -> container::Style {
    container::Style {
        background: Some(Background::Color(bg)),
        border: Border {
            color: border_color,
            width,
            radius,
        },
        shadow: Shadow::default(),
        ..container::Style::default()
    }
}

fn find_focus_step<'a>(
    steps: &'a [crate::kernel::PlanStepItem],
) -> Option<(&'a str, String)> {
    let pick = |pred: fn(&str) -> bool| -> Option<(&'a str, String)> {
        for step in steps {
            if let Some(sub) = step.substeps.iter().find(|c| pred(&c.status)) {
                return Some((sub.status.as_str(), sub.title.clone()));
            }
            if pred(&step.status) {
                return Some((step.status.as_str(), step.title.clone()));
            }
        }
        None
    };
    pick(is_step_failed)
        .or_else(|| pick(is_step_blocked))
        .or_else(|| pick(is_step_running))
}

fn build_progress_track<'a>(
    steps: &'a [crate::kernel::PlanStepItem],
    ratio: f32,
    task_running: bool,
    p: Palette,
    chrome: PlanChrome,
) -> Element<'a, Message> {
    let brand = rgba(p.brand);
    let coral = rgba(p.coral);
    let ochre = rgba(p.ochre);
    let active_soft = Color::from_rgba8(p.brand[0], p.brand[1], p.brand[2], 0.52);
    let stale_soft = Color::from_rgba8(p.ink_3[0], p.ink_3[1], p.ink_3[2], 0.42);
    let track = chrome.track_bg;

    if steps.len() > 16 {
        let filled = (ratio.clamp(0.0, 1.0) * 1000.0).round() as u16;
        let rem = 1000u16.saturating_sub(filled);
        let mut bar = row![].width(Length::Fill).height(Length::Fixed(3.5));
        if filled > 0 {
            bar = bar.push(
                container(space())
                    .width(Length::FillPortion(filled))
                    .height(Length::Fill)
                    .style(move |_| flat_surface(brand, 999.0.into())),
            );
        }
        if rem > 0 {
            bar = bar.push(space().width(Length::FillPortion(rem)));
        }
        return container(bar)
            .width(Length::Fill)
            .height(Length::Fixed(3.5))
            .style(move |_| flat_surface(track, 999.0.into()))
            .into();
    }

    let mut seg_row = row![].spacing(4).width(Length::Fill);
    for step in steps {
        let seg: Element<'a, Message> = if is_step_done(&step.status) {
            container(space())
                .width(Length::Fill)
                .height(Length::Fixed(3.5))
                .style(move |_| flat_surface(brand, 999.0.into()))
                .into()
        } else if is_step_failed(&step.status) {
            container(space())
                .width(Length::Fill)
                .height(Length::Fixed(3.5))
                .style(move |_| flat_surface(coral, 999.0.into()))
                .into()
        } else if is_step_blocked(&step.status) {
            container(space())
                .width(Length::Fill)
                .height(Length::Fixed(3.5))
                .style(move |_| flat_surface(ochre, 999.0.into()))
                .into()
        } else if is_step_running(&step.status) {
            let sub_total = step.substeps.len();
            let sub_done = step
                .substeps
                .iter()
                .filter(|c| is_step_done(&c.status))
                .count();
            if sub_total > 0 && sub_done > 0 && sub_done < sub_total {
                let fill_color = if task_running { brand } else { stale_soft };
                let partial = row![
                    container(space())
                        .width(Length::FillPortion(sub_done as u16))
                        .height(Length::Fill)
                        .style(move |_| flat_surface(fill_color, 999.0.into())),
                    space().width(Length::FillPortion((sub_total - sub_done) as u16)),
                ]
                .width(Length::Fill)
                .height(Length::Fill);
                container(partial)
                    .width(Length::Fill)
                    .height(Length::Fixed(3.5))
                    .style(move |_| flat_surface(track, 999.0.into()))
                    .into()
            } else {
                let fill = if task_running { active_soft } else { stale_soft };
                container(space())
                    .width(Length::Fill)
                    .height(Length::Fixed(3.5))
                    .style(move |_| flat_surface(fill, 999.0.into()))
                    .into()
            }
        } else {
            container(space())
                .width(Length::Fill)
                .height(Length::Fixed(3.5))
                .style(move |_| flat_surface(track, 999.0.into()))
                .into()
        };
        seg_row = seg_row.push(seg);
    }

    seg_row.into()
}

fn build_step_node<'a>(
    idx: usize,
    done_s: bool,
    run_s: bool,
    fail_s: bool,
    blk_s: bool,
    task_running: bool,
    p: Palette,
    tone: PaperTone,
    chrome: PlanChrome,
) -> Element<'a, Message> {
    let brand = rgba(p.brand);
    let coral = rgba(p.coral);
    let ochre = rgba(p.ochre);
    let ink3 = rgba(p.ink_3);

    let inner: Element<'a, Message> = if done_s {
        container(plan_check_icon(10.0, chrome.brand_hex))
            .width(Length::Fixed(18.0))
            .height(Length::Fixed(18.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(move |_| bordered_surface(p.brand_soft, chrome.done_border, 1.0, 999.0.into()))
            .into()
    } else if fail_s {
        container(ui_icon(UiIcon::Close, 9.5, coral))
            .width(Length::Fixed(18.0))
            .height(Length::Fixed(18.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(move |_| bordered_surface(p.coral_soft, coral, 1.25, 999.0.into()))
            .into()
    } else if blk_s {
        container(leaf_dot(6.0, ochre))
            .width(Length::Fixed(18.0))
            .height(Length::Fixed(18.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(move |_| bordered_surface(p.ochre_soft, ochre, 1.25, 999.0.into()))
            .into()
    } else if run_s {
        let dot_color = if task_running { brand } else { ink3 };
        let fill = if task_running {
            p.brand_soft
        } else {
            p.bg_tint_solid
        };
        let border_c = if task_running { brand } else { ink3 };
        container(leaf_dot(6.0, dot_color))
            .width(Length::Fixed(18.0))
            .height(Length::Fixed(18.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(move |_| bordered_surface(fill, border_c, 1.4, 999.0.into()))
            .into()
    } else {
        let ring = tone.ring_track();
        container(
            text(format!("{}", idx + 1))
                .size(9.5)
                .font(mono_font())
                .color(ink3),
        )
        .width(Length::Fixed(18.0))
        .height(Length::Fixed(18.0))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |_| bordered_surface(Color::TRANSPARENT, ring, 1.2, 999.0.into()))
        .into()
    };

    container(inner)
        .width(Length::Fixed(18.0))
        .padding(Padding {
            top: 1.0,
            ..Padding::ZERO
        })
        .into()
}

pub(super) fn view_plan_progress<'a>(
    steps: &'a [crate::kernel::PlanStepItem],
    plan_expanded_override: Option<bool>,
    task_running: bool,
    p: Palette,
    tone: PaperTone,
    content_w: f32,
    toggle: impl FnOnce(bool) -> Message,
) -> Element<'a, Message> {
    if steps.is_empty() {
        return space().width(0).height(0).into();
    }

    let is_dark = tone.is_dark();
    let chrome = plan_chrome(tone, p);
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let ink4 = rgba(p.ink_4);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);
    let coral = rgba(p.coral);
    let ochre = rgba(p.ochre);

    let total = steps.len();
    let done = steps.iter().filter(|s| is_step_done(&s.status)).count();
    let has_failed = steps
        .iter()
        .any(|s| is_step_failed(&s.status) || s.substeps.iter().any(|c| is_step_failed(&c.status)));
    let has_blocked = steps
        .iter()
        .any(|s| is_step_blocked(&s.status) || s.substeps.iter().any(|c| is_step_blocked(&c.status)));
    let has_halted = has_failed || has_blocked;
    let all_done = total > 0 && done == total && !has_halted;
    let ratio = done as f32 / total as f32;
    let pct = (ratio * 100.0).round() as usize;

    // Smart default: expanded while work is active/incomplete, calm compact bar once 100% done
    let expanded = plan_expanded_override.unwrap_or(!all_done);
    let compact_width = content_w < 380.0;

    let ring_accent = if has_failed {
        coral
    } else if has_blocked {
        ochre
    } else {
        brand
    };

    let (count_bg, count_fg) = if all_done {
        (p.brand_soft, brand_deep)
    } else if has_failed {
        (p.coral_soft, coral)
    } else if has_blocked {
        (p.ochre_soft, ochre)
    } else {
        (p.bg_tint_solid, ink2)
    };

    let mut header_row = row![
        plan_progress_ring(
            ratio,
            all_done,
            has_halted,
            tone.ring_track(),
            ring_accent,
            chrome.brand_hex,
            ink1,
        ),
        text("任务计划")
            .size(13.0)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(ink1),
        container(
            text(format!("{done}/{total}"))
                .size(11.0)
                .font(mono_font())
                .wrapping(text::Wrapping::None)
                .color(count_fg),
        )
        .padding([2, 7])
        .style(move |_| flat_surface(count_bg, 999.0.into())),
        space::horizontal(),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    if !expanded {
        if all_done {
            header_row = header_row.push(
                text("已全部完成")
                    .size(11.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            );
        } else if !compact_width && let Some((focus_status, focus_title)) = find_focus_step(steps) {
            let failed = is_step_failed(focus_status);
            let blocked = is_step_blocked(focus_status);
            let dot_color = if failed {
                coral
            } else if blocked {
                ochre
            } else if task_running {
                brand
            } else {
                ink3
            };
            let title_color = if failed {
                coral
            } else if blocked {
                ochre
            } else {
                ink2
            };
            let max_chars = ((content_w - 280.0) / 11.5).clamp(8.0, 28.0) as usize;
            let short_title = truncate_single_line(&focus_title, max_chars);
            header_row = header_row.push(
                row![
                    leaf_dot(5.5, dot_color),
                    text(short_title)
                        .size(11.5)
                        .font(if failed || blocked {
                            semibold_font()
                        } else {
                            ui_font()
                        })
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(title_color),
                ]
                .spacing(6)
                .align_y(Alignment::Center),
            );
        } else {
            header_row = header_row.push(
                text(format!("{pct}%"))
                    .size(11.5)
                    .font(mono_font())
                    .wrapping(text::Wrapping::None)
                    .color(ink3),
            );
        }
    } else if all_done {
        header_row = header_row.push(
            text("已全部完成")
                .size(11.5)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(brand_deep),
        );
    } else if has_failed {
        header_row = header_row.push(
            text("存在异常")
                .size(11.5)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(coral),
        );
    } else if has_blocked {
        header_row = header_row.push(
            text("等待处理")
                .size(11.5)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ochre),
        );
    } else if task_running {
        header_row = header_row.push(
            row![
                leaf_dot(5.5, brand),
                text("进行中")
                    .size(11.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        );
    } else {
        header_row = header_row.push(
            text(format!("{pct}%"))
                .size(11.5)
                .font(mono_font())
                .wrapping(text::Wrapping::None)
                .color(ink3),
        );
    }

    let chevron_chip = container(chevron_icon(expanded, is_dark))
        .width(Length::Fixed(22.0))
        .height(Length::Fixed(22.0))
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |_| flat_surface(chrome.chevron_bg, 6.0.into()));
    header_row = header_row.push(chevron_chip);

    let show_track = expanded || !all_done;
    let mut header_col = column![header_row].spacing(8).width(Length::Fill);
    if show_track {
        header_col = header_col.push(build_progress_track(steps, ratio, task_running, p, chrome));
    }

    let header_radius = if expanded {
        Radius {
            top_left: 13.0,
            top_right: 13.0,
            bottom_right: 0.0,
            bottom_left: 0.0,
        }
    } else {
        Radius::from(13.0)
    };

    let header_btn = button(header_col)
        .width(Length::Fill)
        .padding(Padding {
            top: 9.0,
            right: 12.0,
            bottom: if show_track { 10.0 } else { 9.0 },
            left: 12.0,
        })
        .style(flat_button(
            Color::TRANSPARENT,
            chrome.header_hover,
            ink1,
            header_radius,
        ))
        .on_press(toggle(!expanded));

    let mut card_col = column![header_btn].spacing(0).width(Length::Fill);

    if expanded {
        card_col = card_col.push(
            container(space())
                .width(Length::Fill)
                .height(Length::Fixed(1.0))
                .style(move |_| flat_surface(chrome.divider, 0.0.into())),
        );

        let mut list_col = column![]
            .spacing(3)
            .padding(Padding {
                top: 7.0,
                right: 6.0,
                bottom: 8.0,
                left: 6.0,
            })
            .width(Length::Fill);

        for (idx, step) in steps.iter().enumerate() {
            let done_s = is_step_done(&step.status);
            let run_s = is_step_running(&step.status);
            let fail_s = is_step_failed(&step.status);
            let blk_s = is_step_blocked(&step.status);
            let highlighted = run_s || fail_s || blk_s;

            let node = build_step_node(
                idx,
                done_s,
                run_s,
                fail_s,
                blk_s,
                task_running,
                p,
                tone,
                chrome,
            );

            let mut text_col = column![
                text(step.title.clone())
                    .size(12.5)
                    .font(if highlighted {
                        semibold_font()
                    } else {
                        ui_font()
                    })
                    .shaping(text::Shaping::Advanced)
                    .color(if highlighted {
                        ink1
                    } else if done_s {
                        ink2
                    } else {
                        ink3
                    }),
            ]
            .spacing(2)
            .width(Length::Fill);

            if let Some(note) = &step.note {
                text_col = text_col.push(
                    text(note.clone())
                        .size(11.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink3),
                );
            }

            let mut step_row = row![node, text_col]
                .spacing(11)
                .align_y(Alignment::Start)
                .width(Length::Fill);

            if !step.substeps.is_empty() {
                let sub_done = step
                    .substeps
                    .iter()
                    .filter(|c| is_step_done(&c.status))
                    .count();
                let sub_all_done = sub_done == step.substeps.len();
                let (chip_bg, chip_border, chip_fg) = if sub_all_done {
                    (p.brand_soft, chrome.done_border, brand_deep)
                } else if highlighted {
                    (chrome.card_bg, chrome.active_border, ink2)
                } else {
                    (p.bg_tint_solid, chrome.card_border, ink3)
                };
                step_row = step_row.push(
                    container(
                        text(format!("{sub_done}/{}", step.substeps.len()))
                            .size(10.0)
                            .font(mono_font())
                            .wrapping(text::Wrapping::None)
                            .color(chip_fg),
                    )
                    .padding([2, 6])
                    .style(move |_| bordered_surface(chip_bg, chip_border, 1.0, 999.0.into())),
                );
            }

            if highlighted {
                let (badge_txt, badge_bg, badge_fg) = if fail_s {
                    (
                        if step.status == "interrupted" {
                            "已中断"
                        } else {
                            "已失败"
                        },
                        p.coral_soft,
                        coral,
                    )
                } else if blk_s {
                    ("受阻", p.ochre_soft, ochre)
                } else if task_running {
                    ("进行中", p.brand_soft, brand_deep)
                } else {
                    ("未完成", p.bg_tint_hover, ink2)
                };
                step_row = step_row.push(
                    container(
                        text(badge_txt)
                            .size(10.0)
                            .font(semibold_font())
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(badge_fg),
                    )
                    .padding([2, 8])
                    .style(move |_| flat_surface(badge_bg, capsule_cut_radius())),
                );
            }

            let mut step_wrap = column![step_row].spacing(6).width(Length::Fill);

            if !step.substeps.is_empty() {
                let rail_color = if done_s {
                    chrome.rail_done
                } else {
                    chrome.rail_idle
                };
                let mut sub_items = column![].spacing(4).width(Length::Fill);
                for sub in &step.substeps {
                    let s_done = is_step_done(&sub.status);
                    let s_run = is_step_running(&sub.status);
                    let s_fail = is_step_failed(&sub.status);
                    let s_blk = is_step_blocked(&sub.status);
                    let dot_c = if s_done {
                        brand
                    } else if s_fail {
                        coral
                    } else if s_blk {
                        ochre
                    } else if s_run {
                        if task_running { brand } else { ink3 }
                    } else {
                        ink4
                    };
                    let mut sub_text = column![
                        text(sub.title.clone())
                            .size(11.5)
                            .font(if s_run || s_fail || s_blk {
                                semibold_font()
                            } else {
                                ui_font()
                            })
                            .shaping(text::Shaping::Advanced)
                            .color(if s_run || s_fail || s_blk {
                                ink1
                            } else if s_done {
                                ink2
                            } else {
                                ink3
                            }),
                    ]
                    .spacing(1)
                    .width(Length::Fill);
                    if let Some(sub_note) = &sub.note {
                        sub_text = sub_text.push(
                            text(sub_note.clone())
                                .size(10.5)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        );
                    }
                    sub_items = sub_items.push(
                        row![
                            container(leaf_dot(5.5, dot_c))
                                .padding(Padding {
                                    top: 5.0,
                                    ..Padding::ZERO
                                }),
                            sub_text,
                        ]
                        .spacing(7)
                        .align_y(Alignment::Start)
                        .width(Length::Fill),
                    );
                }

                let sub_rail = row![
                    space().width(Length::Fixed(8.25)),
                    container(space())
                        .width(Length::Fixed(1.5))
                        .height(Length::Fill)
                        .style(move |_| flat_surface(rail_color, 999.0.into())),
                    space().width(Length::Fixed(19.25)),
                    sub_items,
                ]
                .height(Length::Shrink)
                .width(Length::Fill);

                step_wrap = step_wrap.push(sub_rail);
            }

            if highlighted {
                let (hi_bg, hi_border) = if fail_s {
                    (p.coral_soft, chrome.failed_border)
                } else if blk_s {
                    (p.ochre_soft, chrome.blocked_border)
                } else if task_running {
                    (p.brand_mist, chrome.active_border)
                } else {
                    (p.bg_tint_solid, chrome.stale_border)
                };
                list_col = list_col.push(
                    container(step_wrap)
                        .padding(Padding::from([8, 9]))
                        .width(Length::Fill)
                        .style(move |_| bordered_surface(hi_bg, hi_border, 1.0, 10.0.into())),
                );
            } else {
                list_col = list_col.push(
                    container(step_wrap)
                        .padding(Padding::from([5, 9]))
                        .width(Length::Fill),
                );
            }
        }

        card_col = card_col.push(
            container(paper_scroll(list_col, p))
                .max_height(228.0)
                .width(Length::Fill),
        );
    }

    container(card_col)
        .width(Length::Fixed(content_w))
        .style(move |_| bordered_surface(chrome.card_bg, chrome.card_border, 1.0, arch_radius()))
        .into()
}


pub(super) fn approval_tool_label(tool: &str) -> &'static str {
    match tool {
        "exec_command" | "run_program" => "运行命令",
        "write_stdin" => "向命令会话写入输入或读取输出",
        "kill_session" => "终止命令会话",
        "run_project_script" => "运行项目脚本",
        "install_dependencies" => "安装依赖",
        "stop_project_process" => "停止项目进程",
        "browser_open" => "打开浏览器",
        "browser_click" => "在浏览器里点击",
        "browser_press_key" => "在浏览器里按键",
        "browser_upload" => "在浏览器里上传文件",
        "browser_screenshot" => "浏览器截图",
        "browser_read" => "读取浏览器页面",
        "browser_wait" => "等待浏览器页面",
        "browser_diagnostics" => "读取浏览器诊断",
        "browser_close" => "关闭浏览器",
        "write_file" => "写入工作区外的文件",
        "edit_file" | "replace_range" => "修改工作区外的文件",
        "sync_git" => "同步 Git 仓库",
        "read_git" => "读取工作区外的 Git 仓库",
        "read_file" | "read_file_lines" => "读取工作区外的文件",
        "list_dir" => "查看工作区外的目录",
        "search_text" => "在工作区外搜索",
        _ => "敏感操作授权",
    }
}

pub(super) fn view_visual_evidence_strip<'a>(
    app: &'a AppRuntime,
    items: &[&crate::kernel::VisualEvidenceItem],
    content_w: f32,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);

    let gallery: Vec<LightboxItem> = items
        .iter()
        .filter_map(|it| {
            let key = format!("{}/{}", it.task_id, it.artifact_id);
            let path = app
                .visual_cache_paths
                .get(&key)
                .cloned()
                .or_else(|| {
                    let direct = std::path::PathBuf::from(&it.artifact_id);
                    direct.is_file().then_some(direct)
                })?;
            Some(LightboxItem {
                title: workspace_basename(&it.artifact_id),
                subtitle: format!("{} · 视觉证据", it.tool),
                path,
                task_id: Some(it.task_id.clone()),
            })
        })
        .collect();

    let mut strip = row![].spacing(10).align_y(Alignment::Center);
    for it in items.iter().take(8) {
        let key = format!("{}/{}", it.task_id, it.artifact_id);
        let local_path = app
            .visual_cache_paths
            .get(&key)
            .cloned()
            .or_else(|| {
                let direct = std::path::PathBuf::from(&it.artifact_id);
                direct.is_file().then_some(direct)
            });

        let thumb_body: Element<'a, Message> = if let Some(pth) = local_path.as_ref() {
            container(
                image(image::Handle::from_path(pth))
                    .width(Length::Fill)
                    .height(Length::Fill)
                    .content_fit(ContentFit::Contain),
            )
            .width(Length::Fixed(136.0))
            .height(Length::Fixed(82.0))
            .padding(6)
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(move |_| flat_surface(p.bg_paper, 10.0.into()))
            .into()
        } else {
            container(
                text(if app.failed_visual_downloads.contains_key(&key)
                    && !app.pending_visual_downloads.contains(&key)
                { "图片不可用" } else { "加载图片…" })
                    .size(10.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            )
            .width(Length::Fixed(136.0))
            .height(Length::Fixed(82.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(move |_| flat_surface(p.bg_paper, 10.0.into()))
            .into()
        };

        let short_name = truncate_single_line(&workspace_basename(&it.artifact_id), 14);
        let dl_source = if let Some(pth) = local_path.clone() {
            crate::kernel::DownloadAssetSource::LocalFile {
                path: pth,
                suggested_name: Some(workspace_basename(&it.artifact_id)),
            }
        } else {
            crate::kernel::DownloadAssetSource::VisualArtifact {
                task_id: it.task_id.clone(),
                artifact_id: it.artifact_id.clone(),
                suggested_name: Some(workspace_basename(&it.artifact_id)),
            }
        };
        let badge_row = row![
            container(
                text(truncate_single_line(&it.tool, 10))
                    .size(9.5)
                    .font(mono_font())
                    .wrapping(text::Wrapping::None)
                    .color(brand_deep),
            )
            .padding([1, 5])
            .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
            text(short_name)
                .size(10.5)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink1),
        ]
        .spacing(5)
        .align_y(Alignment::Center);

        let lb_idx = local_path.as_ref().and_then(|pth| gallery.iter().position(|g| {
            &g.path == pth && g.title == workspace_basename(&it.artifact_id)
                && g.task_id.as_deref() == Some(it.task_id.as_str())
        }));

        let mut thumb_btn = button(
            container(thumb_body).id(iced::widget::Id::new("visual-evidence-thumbnail")),
        )
        .padding(0)
        .style(flat_button(
            Color::TRANSPARENT,
            p.bg_tint_hover,
            ink1,
            10.0.into(),
        ));
        if let Some(index) = lb_idx {
            thumb_btn = thumb_btn.on_press(Message::OpenLightbox {
                items: gallery.clone(),
                index,
            });
        }

        let card = container(column![thumb_btn, badge_row].spacing(6))
            .padding(8)
            .style(move |_| flat_surface(p.bg_tint_solid, 14.0.into()));

        strip = strip.push(crate::views::ui::image_menu::target(card, dl_source));
    }

    container(
        paper_scroll_x(
            strip.padding(Padding {
                bottom: 4.0,
                ..Padding::ZERO
            }),
            p,
        )
        .width(Length::Fixed((content_w - 30.0).max(200.0))),
    )
    .padding(Padding {
        left: 30.0,
        ..Padding::ZERO
    })
    .into()
}

#[cfg(test)]
mod tests {
    use super::find_focus_step;
    use crate::kernel::PlanStepItem;

    fn step(title: &str, status: &str, substeps: Vec<PlanStepItem>) -> PlanStepItem {
        PlanStepItem {
            title: title.to_owned(),
            status: status.to_owned(),
            note: None,
            substeps,
        }
    }

    #[test]
    fn focus_step_prefers_active_substep_and_severity_order() {
        let running_with_sub = vec![
            step("第一步", "done", vec![]),
            step(
                "第二步",
                "in_progress",
                vec![
                    step("子步骤 A", "done", vec![]),
                    step("子步骤 B", "in_progress", vec![]),
                ],
            ),
            step("第三步", "pending", vec![]),
        ];
        assert_eq!(
            find_focus_step(&running_with_sub),
            Some(("in_progress", "子步骤 B".to_owned()))
        );

        let failed_overrides_running = vec![
            step("进行中步骤", "in_progress", vec![]),
            step(
                "受阻步骤",
                "blocked",
                vec![step("失败子步骤", "failed", vec![])],
            ),
        ];
        assert_eq!(
            find_focus_step(&failed_overrides_running),
            Some(("failed", "失败子步骤".to_owned()))
        );
    }
}

