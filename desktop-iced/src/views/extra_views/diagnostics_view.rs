//! Memory & process-tree diagnostics panel inside `SettingsModal` (`SettingsTab::Diagnostics`).

use crate::kernel::{format_bytes_detailed, format_hms_utc8};
use crate::state::*;
use crate::theme::*;
use crate::views::typography::{self as typo, TitleLevel};
use crate::views::{mono_font, semibold_font, ui_font};
use crate::widgets::leaf_dot;
use iced::widget::{button, column, container, row, space, text};
use iced::{Alignment, Element, Length, Padding};

pub(super) fn view_memory_diagnostics_tab<'a>(
    app: &'a AppRuntime,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let coral = rgba(p.coral);
    let diag = &app.memory_diag;

    let refresh_btn = button(
        text(if diag.loading { "采集中…" } else { "立即采样" })
            .size(12.0)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(ink1),
    )
    .padding(Padding::from([6, 12]))
    .style(flat_button(
        p.bg_tint_solid,
        p.bg_tint_hover,
        ink1,
        10.0.into(),
    ))
    .on_press_maybe((!diag.loading).then_some(Message::RefreshMemoryDiagnostics));

    let header = row![
        column![
            typo::title("内存与进程树诊断", TitleLevel::H2, p),
            typo::secondary(
                "每 10 秒原生采样前端、后端与托管插件子进程，记录当前物理内存与运行期历史峰值。",
                p,
            ),
        ]
        .spacing(4)
        .width(Length::Fill),
        button(text("释放空闲内存").size(12.0).font(semibold_font())
            .shaping(text::Shaping::Advanced).color(ink1))
            .padding(Padding::from([6, 12]))
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 10.0.into()))
            .on_press_maybe((!diag.loading).then_some(Message::ReclaimIdleMemory)),
        refresh_btn,
    ]
    .align_y(Alignment::Center)
    .spacing(12);

    let warn_limit = diag
        .backend_report
        .as_ref()
        .map(|r| r.warn_threshold_bytes)
        .filter(|&v| v > 0)
        .unwrap_or(crate::kernel::DEFAULT_COMBINED_WARN_BYTES);
    let accent = if diag.alert { coral } else { brand };

    let summary_card = container(
        column![
            row![
                leaf_dot(8.0, accent),
                text(if diag.alert {
                    "总内存已超过警戒阈值"
                } else {
                    "整机进程树总占用"
                })
                .size(13.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(if diag.alert { coral } else { ink1 }),
                space::horizontal(),
                text(format!("警戒线 {}", format_bytes_detailed(warn_limit)))
                    .size(11.0)
                    .font(mono_font())
                    .color(ink3),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            row![
                metric_block(
                    "当前总 RSS",
                    format_bytes_detailed(diag.combined_rss_bytes),
                    if diag.alert { coral } else { ink1 },
                    ink3,
                ),
                metric_block(
                    "运行期总峰值",
                    format_bytes_detailed(diag.combined_peak_bytes),
                    ink1,
                    ink3,
                ),
                metric_block(
                    "峰值时间",
                    format_hms_utc8(diag.combined_peak_at_ms),
                    ink2,
                    ink3,
                ),
            ]
            .spacing(20),
        ]
        .spacing(12),
    )
    .width(Length::Fill)
    .padding(Padding::from([14, 16]))
    .style(move |_| super::modal_settings::settings_card(p, 14.0));

    let frontend_card = if let Some(fe) = &diag.frontend {
        let same_pid_backend = diag
            .backend_report
            .as_ref()
            .filter(|rep| rep.backend.pid == fe.pid);
        let fe_threads = fe
            .threads
            .or_else(|| same_pid_backend.and_then(|rep| rep.backend.threads));
        let fe_handles = fe
            .handles
            .or_else(|| same_pid_backend.and_then(|rep| rep.backend.handles));
        process_card(
            "quickagent-iced（桌面前端）",
            fe.pid,
            fe.rss_bytes,
            fe.peak_rss_bytes.max(diag.frontend_peak_bytes),
            fe.pss_bytes,
            fe_threads,
            fe_handles,
            None,
            p,
        )
    } else {
        placeholder_card("quickagent-iced（桌面前端）", "等待首次原生采样…", p)
    };

    let backend_card = if let Some(rep) = &diag.backend_report {
        let mut extra_parts = vec![format!("活跃任务/VM {}", rep.backend.active_tasks)];
        extra_parts.push(format!(
            "VM 堆 {}",
            format_bytes_detailed(rep.backend.vm_heap_bytes)
        ));
        if rep.backend.db_bytes > 0 || rep.backend.db_wal_bytes > 0 {
            extra_parts.push(format!(
                "DB {} · WAL {}",
                format_bytes_detailed(rep.backend.db_bytes),
                format_bytes_detailed(rep.backend.db_wal_bytes),
            ));
        }
        process_card(
            "codex-workspace-mcp（后端 + JS VM）",
            rep.backend.pid,
            rep.backend.rss_bytes,
            rep.backend.peak_rss_bytes,
            rep.backend.pss_bytes,
            rep.backend.threads,
            rep.backend.handles,
            Some(extra_parts.join(" · ")),
            p,
        )
    } else {
        let msg = diag
            .last_error
            .as_deref()
            .unwrap_or("等待后端 /api/diagnostics/memory 返回…");
        placeholder_card("codex-workspace-mcp（后端 + JS VM）", msg, p)
    };

    let mut plugin_col = column![
        row![
            typo::title("托管插件子进程", TitleLevel::H4, p),
            space::horizontal(),
            if let Some(rep) = &diag.backend_report {
                text(format!(
                    "{} 个运行中 · 合计 {}（峰 {}）",
                    rep.plugins.len(),
                    format_bytes_detailed(rep.plugins_total_rss_bytes),
                    format_bytes_detailed(rep.plugins_peak_rss_bytes),
                ))
                .size(11.5)
                .font(mono_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3)
            } else {
                text("—").size(11.5).font(mono_font()).color(ink3)
            },
        ]
        .align_y(Alignment::Center),
    ]
    .spacing(8);

    if let Some(rep) = &diag.backend_report {
        if rep.plugins.is_empty() {
            plugin_col = plugin_col.push(
                text("当前无运行中的托管插件子进程。")
                    .size(12.0)
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            );
        } else {
            for pl in &rep.plugins {
                let port_str = pl
                    .port
                    .map(|pt| format!(":{pt}"))
                    .unwrap_or_default();
                let threads_str = pl
                    .threads
                    .map(|t| format!(" · {t} 线程"))
                    .unwrap_or_default();
                let handles_str = pl
                    .handles
                    .map(|h| format!(" · {h} 句柄"))
                    .unwrap_or_default();
                plugin_col = plugin_col.push(
                    container(
                        row![
                            column![
                                text(pl.id.clone())
                                    .size(12.5)
                                    .font(semibold_font())
                                    .color(ink1),
                                text(format!("PID {}{port_str}{threads_str}{handles_str}", pl.pid))
                                    .size(11.0)
                                    .font(mono_font())
                                    .color(ink3),
                            ]
                            .spacing(2)
                            .width(Length::Fill),
                            text(format!(
                                "{}  /  峰 {}",
                                format_bytes_detailed(pl.rss_bytes),
                                format_bytes_detailed(pl.peak_rss_bytes),
                            ))
                            .size(11.5)
                            .font(mono_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink2),
                        ]
                        .align_y(Alignment::Center)
                        .spacing(10),
                    )
                    .width(Length::Fill)
                    .padding(Padding::from([8, 12]))
                    .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into())),
                );
            }
        }
    } else {
        plugin_col = plugin_col.push(
            text("连接后端后将显示 db / excel / word / pdf / ppt 等子进程明细。")
                .size(12.0)
                .font(ui_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        );
    }

    let plugins_card = container(plugin_col)
        .width(Length::Fill)
        .padding(Padding::from([12, 14]))
        .style(move |_| super::modal_settings::settings_card(p, 14.0));

    let col = column![header, summary_card, frontend_card, backend_card, plugins_card].spacing(14);
    paper_scroll(col, p).height(Length::Fill).into()
}

fn metric_block<'a>(
    label: &'static str,
    value: String,
    value_color: iced::Color,
    label_color: iced::Color,
) -> Element<'a, Message> {
    column![
        text(label)
            .size(11.0)
            .shaping(text::Shaping::Advanced)
            .color(label_color),
        text(value)
            .size(16.0)
            .font(mono_font())
            .color(value_color),
    ]
    .spacing(3)
    .into()
}

#[allow(clippy::too_many_arguments)]
fn process_card<'a>(
    title: &'static str,
    pid: u32,
    rss_bytes: u64,
    peak_rss_bytes: u64,
    pss_bytes: Option<u64>,
    threads: Option<u32>,
    handles: Option<u32>,
    extra: Option<String>,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);

    let mut meta_parts = vec![format!("PID {pid}")];
    if let Some(pss) = pss_bytes {
        meta_parts.push(format!("PSS/私有 {}", format_bytes_detailed(pss)));
    }
    if let Some(t) = threads {
        meta_parts.push(format!("{t} 线程"));
    }
    if let Some(h) = handles {
        meta_parts.push(format!("{h} 句柄"));
    }
    if let Some(ex) = extra {
        meta_parts.push(ex);
    }

    container(
        column![
            row![
                text(title)
                    .size(13.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                space::horizontal(),
                text(format!(
                    "当前 {} · 峰 {}",
                    format_bytes_detailed(rss_bytes),
                    format_bytes_detailed(peak_rss_bytes),
                ))
                .size(12.0)
                .font(mono_font())
                .shaping(text::Shaping::Advanced)
                .color(ink2),
            ]
            .align_y(Alignment::Center)
            .spacing(8),
            text(meta_parts.join(" · "))
                .size(11.0)
                .font(mono_font())
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        ]
        .spacing(6),
    )
    .width(Length::Fill)
    .padding(Padding::from([12, 14]))
    .style(move |_| super::modal_settings::settings_card(p, 14.0))
    .into()
}

fn placeholder_card<'a>(title: &'static str, msg: &str, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    container(
        column![
            text(title)
                .size(13.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            text(msg.to_owned())
                .size(11.5)
                .shaping(text::Shaping::Advanced)
                .color(ink3),
        ]
        .spacing(6),
    )
    .width(Length::Fill)
    .padding(Padding::from([12, 14]))
    .style(move |_| super::modal_settings::settings_card(p, 14.0))
    .into()
}
