//! Tab 5: Pre-Flight Pack Verification & Crash Attribution Workbench (体检与闪退诊断台).

use super::metric_card;
use crate::state::{Message, SoulsModMessage, SoulsModStudioState};
use crate::theme::{Palette, capsule_cut_radius, flat_button, flat_surface, rgba};
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, row, scrollable, space, text};
use iced::{Alignment, Color, Element, Length, Padding};
use serde_json::Value;

pub(super) fn view_diagnose_tab<'a>(
    st: &'a SoulsModStudioState,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let err_color = Color::from_rgb(0.84, 0.24, 0.24);
    let warn_color = Color::from_rgb(0.85, 0.52, 0.12);
    let ok_color = Color::from_rgb(0.14, 0.62, 0.36);

    let Some(diag) = st.last_diagnosis.as_ref().filter(|v| !v.is_null()) else {
        return container(
            column![
                text("打包体检与闪退诊断台")
                    .size(16.0)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                text("一键完成 6 维实战级体检：regulation.bin 原厂魔数与表结构对齐 · Oodle 256KB 分块头 · Havok c0000.hkx 异常膨胀 · DLL 跨版本 PE 时间戳 · HKS 中间 BOM / _G dummy 元表陷阱 · ME3 + Windows 崩溃时间线自动归因。")
                    .size(12.2)
                    .font(ui_font())
                    .shaping(text::Shaping::Advanced)
                    .align_x(iced::alignment::Horizontal::Center)
                    .color(ink2),
                button(
                    text(if st.busy { "体检中…" } else { "开始 6 维深度体检" })
                        .size(12.2)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(p.brand_ink),
                )
                .padding([8, 18])
                .style(flat_button(brand, brand_deep, p.brand_ink, capsule_cut_radius()))
                .on_press(Message::SoulsMod(SoulsModMessage::RunDiagnose)),
            ]
            .spacing(12)
            .align_x(Alignment::Center)
            .max_width(680),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(move |_| flat_surface(p.bg_paper, 14.0.into()))
        .into();
    };

    let overall = diag["overall_status"].as_str().unwrap_or("ok");
    let err_n = diag["error_count"].as_u64().unwrap_or(0);
    let warn_n = diag["warning_count"].as_u64().unwrap_or(0);
    let ok_n = diag["passed_count"].as_u64().unwrap_or(0);
    let target_dir = diag["target_dir"].as_str().unwrap_or("");
    let game_exe = diag["game_exe_info"]
        .as_str()
        .unwrap_or("未配置原版 eldenring.exe");

    let (status_label, status_accent) = match overall {
        "error" => ("存在阻断", err_color),
        "warn" => ("需留意警告", warn_color),
        _ => ("全部合规", ok_color),
    };

    let metrics = row![
        metric_card("体检结论", status_label.into(), status_accent, p),
        metric_card(
            "阻断错误 (必闪退/失效)",
            err_n.to_string(),
            if err_n > 0 { err_color } else { ink1 },
            p,
        ),
        metric_card(
            "风险警告",
            warn_n.to_string(),
            if warn_n > 0 { warn_color } else { ink1 },
            p,
        ),
        metric_card("已通过项", format!("{ok_n} / 6"), ok_color, p),
    ]
    .spacing(10);

    let toolbar = container(
        row![
            column![
                text(format!("目标整合包：{target_dir}"))
                    .size(11.4)
                    .font(mono_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                text(format!("对照主程序：{game_exe}"))
                    .size(10.6)
                    .font(ui_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            ]
            .spacing(2),
            space::horizontal(),
            button(
                text(if st.busy { "体检中…" } else { "重新深度体检" })
                    .size(11.4)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(p.brand_ink),
            )
            .padding([6, 14])
            .style(flat_button(brand, brand_deep, p.brand_ink, capsule_cut_radius()))
            .on_press(Message::SoulsMod(SoulsModMessage::RunDiagnose)),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .padding(Padding::from([10, 14]))
    .style(move |_| flat_surface(p.bg_paper, 12.0.into()));

    let mut cards = column![].spacing(10).width(Length::Fill);

    // Optional Crash Attribution Banner when a Windows crash event was correlated
    if let Some(ce) = diag.get("crash_event").filter(|v| !v.is_null()) {
        let ts = ce["timestamp"].as_str().unwrap_or("");
        let exc = ce["exception_code"].as_str().unwrap_or("");
        let off = ce["fault_offset"].as_str().unwrap_or("");
        let suspect = ce["suspected_cause"].as_str().unwrap_or("");
        let overrides = ce["last_loaded_overrides"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join(" → ")
            })
            .unwrap_or_default();

        let banner = container(
            column![
                row![
                    text(format!("最近系统崩溃事件 · {ts}"))
                        .size(12.2)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                    space::horizontal(),
                    text(format!("{exc} @ {off}"))
                        .size(11.2)
                        .font(mono_font())
                        .color(warn_color),
                ]
                .align_y(Alignment::Center),
                text(format!("时间线归因：{suspect}"))
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
                text(format!("ME3 最后加载：{overrides}"))
                    .size(10.5)
                    .font(mono_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
            ]
            .spacing(4),
        )
        .width(Length::Fill)
        .padding(Padding::from([10, 14]))
        .style(move |_| flat_surface(p.bg_tint_solid, 12.0.into()));
        cards = cards.push(banner);
    }

    if let Some(checks) = diag["checks"].as_array() {
        for chk in checks {
            let sev = chk["severity"].as_str().unwrap_or("ok");
            let cat = chk["category"].as_str().unwrap_or("");
            let title = chk["title"].as_str().unwrap_or("");
            let summary = chk["summary"].as_str().unwrap_or("");
            let fix = chk["fix_hint"].as_str();

            let (badge_txt, badge_fg, badge_bg) = match sev {
                "error" => ("阻断 ERROR", err_color, Color::from_rgba(0.84, 0.24, 0.24, 0.13)),
                "warn" => ("警告 WARN", warn_color, Color::from_rgba(0.85, 0.52, 0.12, 0.13)),
                _ => ("通过 OK", ok_color, Color::from_rgba(0.14, 0.62, 0.36, 0.13)),
            };

            let mut detail_col = column![
                row![
                    container(
                        text(badge_txt)
                            .size(10.4)
                            .font(bold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(badge_fg),
                    )
                    .padding([2, 8])
                    .style(move |_| flat_surface(badge_bg, 999.0.into())),
                    container(
                        text(cat)
                            .size(10.2)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    )
                    .padding([2, 7])
                    .style(move |_| flat_surface(p.bg_tint_solid, 999.0.into())),
                    text(title)
                        .size(12.2)
                        .font(bold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(ink1),
                ]
                .spacing(7)
                .align_y(Alignment::Center),
                text(summary)
                    .size(11.6)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(if sev == "error" { err_color } else { ink2 }),
            ]
            .spacing(5);

            if let Some(arr) = chk["details"].as_array() {
                for line in arr.iter().filter_map(Value::as_str).take(12) {
                    detail_col = detail_col.push(
                        text(format!("  • {line}"))
                            .size(10.7)
                            .font(mono_font())
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    );
                }
            }
            if let Some(hint) = fix {
                detail_col = detail_col.push(
                    container(
                        text(format!("修复建议：{hint}"))
                            .size(11.0)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    )
                    .width(Length::Fill)
                    .padding([5, 10])
                    .style(move |_| flat_surface(p.brand_soft, 8.0.into())),
                );
            }

            cards = cards.push(
                container(detail_col)
                    .width(Length::Fill)
                    .padding(Padding::from([10, 14]))
                    .style(move |_| flat_surface(p.bg_paper, 12.0.into())),
            );
        }
    }

    column![
        metrics,
        toolbar,
        scrollable(cards).height(Length::Fill),
    ]
    .spacing(10)
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}
