//! Pure-Rust Smithbox-grade SoulsMod Studio (魂游 Mod AI 工坊) native Iced workbench.
//! Modular 4-tab studio:
//! 1. `radar`      — Asset & Conflict Radar with quick actions & FLVER2 → Studio3D launch
//! 2. `params`     — Smithbox 3-column `regulation.bin` Param Editor (Tables | Rows | Field Inspector + CSV I/O)
//! 3. `hks`        — HKS Signal & Memory-Slot Studio with side-by-side function diff
//! 4. `containers` — BND4/DCX Container Explorer, FLVER2 → Studio3D Bridge & Live AI Timeline

mod containers;
mod diagnose;
mod hks;
mod params;
mod radar;

use crate::icons::material_studio_icon;
use crate::state::{ActiveDock, AppRuntime, Message, SoulsModField, SoulsModMessage};
use crate::theme::{
    Palette, borderless_input, capsule_cut_radius, flat_button, flat_surface, rgba,
};
use crate::views::typography::{self as typo, TitleLevel};
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, row, space, text, text_input};
use iced::{Alignment, Color, Element, Length, Padding};

pub(crate) fn metric_card<'a>(
    title: &'static str,
    value: String,
    accent: Color,
    p: Palette,
) -> Element<'a, Message> {
    container(
        column![
            text(title)
                .size(10.8)
                .font(ui_font())
                .shaping(text::Shaping::Advanced)
                .color(rgba(p.ink_3)),
            text(value).size(19.0).font(bold_font()).color(accent),
        ]
        .spacing(2),
    )
    .width(Length::Fill)
    .padding(Padding::from([10, 14]))
    .style(move |_| flat_surface(p.bg_paper, 12.0.into()))
    .into()
}

pub(crate) fn pill_btn<'a>(
    label: &'static str,
    active: bool,
    on_press: Message,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let brand_deep = rgba(p.brand_deep);
    button(
        text(label)
            .size(11.0)
            .font(if active { bold_font() } else { semibold_font() })
            .shaping(text::Shaping::Advanced)
            .color(if active { brand_deep } else { ink2 }),
    )
    .padding([4, 10])
    .style(flat_button(
        if active { p.brand_soft } else { p.bg_tint_solid },
        p.bg_tint_hover,
        ink1,
        999.0.into(),
    ))
    .on_press(on_press)
    .into()
}

pub fn view_soulsmod_studio<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let st = &app.soulsmod_studio;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let snap = st.snapshot.as_ref();
    let tc = snap.and_then(|s| s.get("config")).and_then(|c| c.get("toolchain"));

    let tc_pill = |label: &'static str, ok: bool| -> Element<'a, Message> {
        let bg = if ok { p.brand_soft } else { p.bg_tint_solid };
        let fg = if ok { brand_deep } else { ink3 };
        container(
            text(if ok { format!("{label} ✓") } else { format!("{label} —") })
                .size(10.2)
                .font(mono_font())
                .color(fg),
        )
        .padding([3, 7])
        .style(move |_| flat_surface(bg, 999.0.into()))
        .into()
    };

    let has_oo2 = tc.and_then(|t| t["oo2core_dll"].as_str()).is_some();
    let has_zstd = tc.and_then(|t| t["libzstd_dll"].as_str()).is_some();
    let has_pdx = tc.and_then(|t| t["paramdex_path"].as_str()).is_some();
    let has_witchy = tc.and_then(|t| t["witchybnd_exe"].as_str()).is_some();
    let dirty_n = st.dirty_tables.len();

    let mut header_row = row![
        button(
            text("← 创作台")
                .size(11.3)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink2),
        )
        .padding([5, 10])
        .style(flat_button(
            p.bg_tint_solid,
            p.bg_tint_hover,
            ink1,
            capsule_cut_radius(),
        ))
        .on_press(Message::SelectDock(ActiveDock::Office)),
        material_studio_icon("soulsmod", 26.0),
        column![
            typo::title("魂游 Mod 工坊", TitleLevel::H3, p),
            typo::caption(
                "Smithbox 级三栏参数编辑 · HKS 内存槽位对比 · BND4/FLVER2 → Studio3D 联动",
                p
            ),
        ]
        .spacing(1),
        space::horizontal(),
        tc_pill("Oodle", has_oo2),
        tc_pill("Zstd", has_zstd),
        tc_pill("Paramdex", has_pdx),
        tc_pill("WitchyBND", has_witchy),
        button(
            text(if st.show_config_strip { "收起路径 ▲" } else { "配置路径 ▼" })
                .size(11.0)
                .font(semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(ink2),
        )
        .padding([6, 10])
        .style(flat_button(
            p.bg_tint_solid,
            p.bg_tint_hover,
            ink1,
            capsule_cut_radius(),
        ))
        .on_press(Message::SoulsMod(SoulsModMessage::ToggleConfigStrip)),
    ]
    .spacing(7)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    if dirty_n > 0 {
        header_row = header_row.push(
            button(
                text(format!("● 保存 regulation.bin ({dirty_n})"))
                    .size(11.4)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(Color::WHITE),
            )
            .padding([6, 12])
            .style(flat_button(
                Color::from_rgb(0.85, 0.42, 0.12),
                Color::from_rgb(0.75, 0.34, 0.08),
                Color::WHITE,
                capsule_cut_radius(),
            ))
            .on_press(Message::SoulsMod(SoulsModMessage::SaveRegulation)),
        );
    }

    header_row = header_row
        .push(
            button(
                text(if st.busy { "处理中…" } else { "扫描资产与信号" })
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(p.brand_ink),
            )
            .padding([6, 13])
            .style(flat_button(brand, brand_deep, p.brand_ink, capsule_cut_radius()))
            .on_press(Message::SoulsMod(SoulsModMessage::ConfigureAndScan)),
        )
        .push(
            button(
                text("一键体检")
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
            )
            .padding([6, 12])
            .style(flat_button(
                p.bg_tint_solid,
                p.bg_tint_hover,
                ink1,
                capsule_cut_radius(),
            ))
            .on_press(Message::SoulsMod(SoulsModMessage::RunDiagnose)),
        )
        .push(
            button(
                text("生成整合包")
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([6, 12])
            .style(flat_button(
                p.brand_soft,
                p.bg_tint_hover,
                brand_deep,
                capsule_cut_radius(),
            ))
            .on_press(Message::SoulsMod(SoulsModMessage::BuildPack)),
        );

    let header = container(header_row)
        .padding(Padding::from([9, 16]))
        .style(move |_| flat_surface(p.bg_paper, 0.0.into()));

    // 2. Collapsible Path Configuration Strip
    let path_field =
        |label: &'static str, placeholder: &'static str, val: &'a str, field: SoulsModField| {
            column![
                text(label)
                    .size(10.2)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink3),
                container(
                    text_input(placeholder, val)
                        .on_input(move |v| Message::SoulsMod(SoulsModMessage::FieldChanged(field, v)))
                        .size(11.2)
                        .padding([4, 8])
                        .style(borderless_input(p)),
                )
                .width(Length::Fill)
                .style(move |_| flat_surface(p.bg_tint_solid, 7.0.into())),
            ]
            .spacing(2)
            .width(Length::Fill)
        };

    // 3. Segmented Tab Bar + Live Status
    let tab_btn = |id: &'static str, label: &'static str| {
        let active = st.active_tab == id;
        button(
            text(label)
                .size(11.8)
                .font(if active { bold_font() } else { semibold_font() })
                .shaping(text::Shaping::Advanced)
                .color(if active { brand_deep } else { ink2 }),
        )
        .padding([5, 13])
        .style(flat_button(
            if active { p.brand_soft } else { Color::TRANSPARENT },
            p.bg_tint_hover,
            ink1,
            999.0.into(),
        ))
        .on_press(Message::SoulsMod(SoulsModMessage::SetTab(id.into())))
    };

    let status_line = if let Some(ref err) = st.last_error {
        text(format!("⚠ {err}"))
            .size(11.0)
            .font(ui_font())
            .shaping(text::Shaping::Advanced)
            .color(Color::from_rgb(0.84, 0.24, 0.24))
    } else {
        text(&st.status_text)
            .size(11.0)
            .font(ui_font())
            .shaping(text::Shaping::Advanced)
            .color(ink2)
    };

    let tab_bar = container(
        row![
            tab_btn("radar", "① 资产与冲突雷达"),
            tab_btn("params", "② 参数编辑器 (Smithbox)"),
            tab_btn("hks", "③ HKS 脚本与槽位对比"),
            tab_btn("containers", "④ 容器 / FLVER → Studio3D"),
            tab_btn("diagnose", "⑤ 体检与闪退诊断"),
            space::horizontal(),
            status_line,
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .padding(Padding::from([5, 16]))
    .style(move |_| flat_surface(p.bg_paper, 0.0.into()));

    let scan = snap.and_then(|s| s.get("scan")).filter(|v| !v.is_null());
    let body: Element<'a, Message> = match st.active_tab.as_str() {
        "params" => params::view_params_tab(st, scan, p),
        "hks" => hks::view_hks_tab(st, scan, p),
        "containers" | "pipeline" => containers::view_containers_tab(st, snap, scan, p),
        "diagnose" => diagnose::view_diagnose_tab(st, p),
        _ => radar::view_radar_tab(st, scan, p),
    };

    let mut root = column![header].spacing(1).width(Length::Fill).height(Length::Fill);
    if st.show_config_strip {
        let config_strip = container(
            row![
                path_field("Mod A（主包 · 法魂/Convergence）", "D:/downloads/ConvergenceER-3.0.4/ConvergenceER", &st.mod_a_dir, SoulsModField::ModADir),
                path_field("Mod B（功能包 · DEFLECTION 弹刀）", "D:/downloads/DEFLECTION-.../DeflectionMod", &st.mod_b_dir, SoulsModField::ModBDir),
                path_field("原版基准目录（3-Way 对比）", "E:/SteamLibrary/.../ELDEN RING/Game", &st.vanilla_dir, SoulsModField::VanillaDir),
                path_field("输出整合目录", "D:/downloads/Convergence304-Deflection114-Merged", &st.output_dir, SoulsModField::OutputDir),
            ]
            .spacing(8)
            .width(Length::Fill),
        )
        .padding(Padding::from([7, 16]))
        .style(move |_| flat_surface(p.bg_paper, 0.0.into()));
        root = root.push(config_strip);
    }

    root.push(tab_bar)
        .push(
            container(body)
                .width(Length::Fill)
                .height(Length::Fill)
                .padding(Padding::from([10, 14])),
        )
        .into()
}
