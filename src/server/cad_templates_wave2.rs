//! Wave-2 pure-Rust 1:1 parametric CAD builders for high-frequency Bureau 14 sections:
//! 1. `tunnel_circular_lining`   — 圆形衬砌与开挖断面 (C30 lining + C25 shotcrete + bolts + blind drains)
//! 2. `vertical_shaft_support`   — 竖井圆形断面开挖支护图 (C25 shotcrete + radial bolts + vent/ladder bays)
//! 3. `grouting_ring_layout`     — 隧洞固结及回填灌浆环向布置图 (backfill crown + I/II-stage radial grout holes)
//! 4. `cavern_monitoring_layout` — 洞室监控量测断面布置图 (floor-free shotcrete + GJ/SL/M/AG + thresholds)
//! 5. `tunnel_mep_utilities`     — 通风风水管与排水断面布置 (floor-free shotcrete + vent/air/water/cable/ditch)

use std::{collections::BTreeMap, f64::consts::PI, path::Path};

use serde_json::{Value, json};

use crate::server::{
    cad_templates_param::{ParamSummary, RenderParams},
    cad_templates_symbols::{
        A3_SPEC_FILE, DEFAULT_DRAWER, LegendKind, PaperFrame, arch_open_path, arch_open_ring_poly,
        check_range, circle, circle_pts, dim_angular, dim_diameter, dim_x, dim_y, hatch_pattern,
        line, load_base_spec, poly, push_elev_mark_f, push_legend_v2, push_notes_f,
        push_rock_face_ticks, push_section_caption_f, push_shelf_leader_f, push_title_header_f,
        r2, rect, text_f,
    },
};

fn push_radial_rock_ticks(ents: &mut Vec<Value>, cx: f64, cy: f64, r: f64, n_ticks: usize, len: f64) {
    for i in 0..n_ticks {
        let a = (i as f64) * 2.0 * PI / (n_ticks as f64);
        let p0 = [cx + r * a.cos(), cy + r * a.sin()];
        let p1 = [cx + (r + len) * (a + 0.08).cos(), cy + (r + len) * (a + 0.08).sin()];
        ents.push(line(p0[0], p0[1], p1[0], p1[1], "围岩", Some(8), None));
    }
}

/// 1. 圆形衬砌与开挖断面 (`tunnel_circular_lining`, A3 1:75, true 1:1 mm).
pub(crate) fn build_circular_lining(
    tpl_dir: &Path,
    fields: &BTreeMap<String, String>,
    p: &RenderParams,
    today_cn: &str,
) -> Result<(Value, ParamSummary), String> {
    let inner_dia = check_range("内径 span_mm", p.span_mm.unwrap_or(5200.0), 3000.0, 9000.0)?;
    let lining_t = check_range("二衬厚 lining_t_mm", p.lining_t_mm.unwrap_or(450.0), 250.0, 900.0)?;
    let shot_t = check_range("喷砼厚 shotcrete_mm", p.shotcrete_mm.unwrap_or(150.0), 80.0, 350.0)?;
    let bolt_n = check_range("锚杆根数 bolt_count", p.bolt_count.unwrap_or(9) as f64, 4.0, 24.0)? as u32;
    let bolt_len_m = check_range("锚杆长 bolt_len_m", p.bolt_len_m.unwrap_or(2.4), 1.5, 6.0)?;
    let bolt_sp_m = check_range("锚杆排距 bolt_spacing_m", p.bolt_spacing_m.unwrap_or(1.5), 0.8, 3.0)?;
    let f = PaperFrame::A3;

    let r_in = inner_dia * 0.5;
    let r_lin = r_in + lining_t;
    let r_exc = r_lin + shot_t;
    let net_m2 = PI * (r_in / 1000.0).powi(2);
    let lining_m3 = PI * ((r_lin / 1000.0).powi(2) - (r_in / 1000.0).powi(2));
    let shot_m3 = PI * ((r_exc / 1000.0).powi(2) - (r_lin / 1000.0).powi(2));
    let bolt_m = (bolt_n as f64) * bolt_len_m / bolt_sp_m;

    let defaults = vec![
        ("project", "水利水电工程基线打样".to_owned()),
        ("subproject", "输水发电系统土建工程".to_owned()),
        ("contract", "14JU-TPL-03".to_owned()),
        ("phase", "示意模板(待签审)".to_owned()),
        ("title1", "尾水隧洞圆形断面".to_owned()),
        ("title2", "开挖支护与二衬图".to_owned()),
        ("scaleLabel", "1:75".to_owned()),
        ("date", today_cn.to_owned()),
        ("drawingNo", "WS-02".to_owned()),
        ("drawer", DEFAULT_DRAWER.to_owned()),
    ];
    let (mut spec, mut ents) = load_base_spec(tpl_dir, A3_SPEC_FILE, &defaults, fields, today_cn)?;
    push_title_header_f(
        &mut ents,
        f,
        "尾水隧洞圆形开挖支护与衬砌断面图",
        &format!("内径 {:.1}m · C30二衬 {:.0}mm · C25喷砼 {:.0}mm · 1:75 · 单位：mm", inner_dia / 1000.0, lining_t, shot_t),
        Some(5),
    );

    let cx = 9200.0;
    let cy = 11300.0;
    let lin_outer = circle_pts(cx, cy, r_lin, 96);
    let lin_inner = circle_pts(cx, cy, r_in, 96);
    let exc_outer = circle_pts(cx, cy, r_exc, 96);

    ents.push(hatch_pattern(&lin_outer, Some(&[lin_inner.clone()]), "ANSI31", 7.0, 45.0, "二衬混凝土", 4));
    ents.push(hatch_pattern(&exc_outer, Some(&[lin_outer.clone()]), "ANSI31", 5.5, -45.0, "喷射混凝土", 3));
    ents.push(circle(cx, cy, r_in, "二衬混凝土", Some(7)));
    ents.push(circle(cx, cy, r_lin, "二衬混凝土", Some(4)));
    ents.push(circle(cx, cy, r_exc, "结构线-已开挖", Some(7)));
    ents.push(line(cx - r_exc - 550.0, cy, cx + r_exc + 550.0, cy, "中心线", Some(6), Some("CENTER_14JU")));
    ents.push(line(cx, cy - r_exc - 550.0, cx, cy + r_exc + 550.0, "中心线", Some(6), Some("CENTER_14JU")));
    push_radial_rock_ticks(&mut ents, cx, cy, r_exc, 32, 850.0);

    // Drainage blind pipes at bottom toes (-135 deg, -45 deg)
    for deg in [-135.0_f64, -45.0] {
        let a = deg.to_radians();
        ents.push(circle(cx + (r_lin + 45.0) * a.cos(), cy + (r_lin + 45.0) * a.sin(), 90.0, "标注", Some(4)));
    }

    // Radial rock bolts spread across upper 220 deg arch
    let draw_len = (bolt_len_m * 1000.0).min(2200.0);
    let a_start = -20.0_f64;
    let a_step = if bolt_n > 1 { 220.0 / ((bolt_n - 1) as f64) } else { 0.0 };
    let mut bolt_angles = Vec::with_capacity(bolt_n as usize);
    for i in 0..bolt_n {
        let deg = a_start + (i as f64) * a_step;
        bolt_angles.push(deg);
        let a = deg.to_radians();
        let p0 = [cx + r_lin * a.cos(), cy + r_lin * a.sin()];
        let p1 = [cx + (r_exc + draw_len) * a.cos(), cy + (r_exc + draw_len) * a.sin()];
        ents.push(line(p0[0], p0[1], p1[0], p1[1], "锚杆支护", Some(1), None));
        ents.push(circle(p1[0], p1[1], 110.0, "锚杆支护", Some(1)));
    }

    // Native DXF DIMENSION entities (1:1 mm, dim_overridden == 0)
    let da = 35.0_f64.to_radians();
    ents.push(dim_diameter([cx, cy], [cx + r_in * da.cos(), cy + r_in * da.sin()], 0.0));
    ents.push(dim_x(cx - r_in, cy, cx + r_in, cy, -(r_exc + 1150.0)));
    ents.push(dim_x(cx - r_exc, cy, cx + r_exc, cy, -(r_exc + 2050.0)));
    if bolt_angles.len() >= 2 {
        let mid = bolt_angles.len() / 2;
        let b0 = bolt_angles[mid].to_radians();
        let b1 = bolt_angles[mid - 1].to_radians();
        ents.push(dim_angular(
            [cx, cy],
            [cx + (r_exc + draw_len * 0.72) * b0.cos(), cy + (r_exc + draw_len * 0.72) * b0.sin()],
            [cx + (r_exc + draw_len * 0.72) * b1.cos(), cy + (r_exc + draw_len * 0.72) * b1.sin()],
            r_exc + draw_len * 0.55,
        ));
    }

    push_elev_mark_f(&mut ents, f, 3600.0, cy, "中心线 EL");
    push_elev_mark_f(&mut ents, f, 3600.0, cy - r_in, "底板高程");
    push_section_caption_f(&mut ents, f, cx, cy - r_exc - 3200.0, "圆形衬砌断面 (1:75)", None, 2900.0);

    // Shelf leaders on right
    let b_top = 62.0_f64.to_radians();
    push_shelf_leader_f(
        &mut ents,
        f,
        [cx + (r_exc + draw_len * 0.75) * b_top.cos(), cy + (r_exc + draw_len * 0.75) * b_top.sin()],
        [15200.0, 15250.0],
        19200.0,
        "系统锚杆 Φ25",
        Some(&format!("L={bolt_len_m:.1}m {bolt_n}根 @{bolt_sp_m:.1}m")),
    );
    let s_ang = 12.0_f64.to_radians();
    push_shelf_leader_f(
        &mut ents,
        f,
        [cx + (r_lin + shot_t * 0.5) * s_ang.cos(), cy + (r_lin + shot_t * 0.5) * s_ang.sin()],
        [15200.0, 12650.0],
        19200.0,
        "C25 喷射混凝土",
        Some(&format!("厚 {shot_t:.0}mm ({shot_m3:.2} m³/m)")),
    );
    let l_ang = -24.0_f64.to_radians();
    push_shelf_leader_f(
        &mut ents,
        f,
        [cx + (r_in + lining_t * 0.5) * l_ang.cos(), cy + (r_in + lining_t * 0.5) * l_ang.sin()],
        [15200.0, 9600.0],
        19200.0,
        "C30 钢筋砼二衬",
        Some(&format!("厚 {lining_t:.0}mm ({lining_m3:.2} m³/m)")),
    );

    // Right BOQ table + legend + notes
    let tx0 = 20500.0;
    ents.push(text_f(f, tx0 + 4700.0, 18050.0, "衬砌与支护每延米工程量表", 2.3, "MC", "表格", 7));
    ents.push(json!({
        "type": "table",
        "at": [tx0, 17400.0],
        "cells": [
            ["项目", "设计参数", "每延米量"],
            ["净空内径", format!("D = {:.1} m (R={r_in:.0})", inner_dia / 1000.0), format!("{net_m2:.2} m²")],
            ["二衬混凝土", format!("C30 厚{lining_t:.0}mm"), format!("{lining_m3:.2} m³")],
            ["喷射混凝土", format!("C25 厚{shot_t:.0}mm"), format!("{shot_m3:.2} m³")],
            ["系统锚杆", format!("{bolt_n}Φ25 L={bolt_len_m:.1}m @{bolt_sp_m:.1}m"), format!("{bolt_m:.1} m")],
            ["排水盲沟", "2×Φ110mm 透水管", "2.0 m"]
        ],
        "row_height": 740,
        "column_widths": [2400, 4600, 2400],
        "layer": "表格",
        "color": 7
    }));
    push_legend_v2(
        &mut ents,
        f,
        tx0,
        8950.0,
        9400.0,
        &[
            (LegendKind::Concrete, format!("C30 钢筋砼二衬 ({lining_t:.0}mm)")),
            (LegendKind::Shotcrete, format!("C25 喷射砼 ({shot_t:.0}mm)")),
            (LegendKind::Bolt, "Φ25 砂浆锚杆".to_owned()),
            (LegendKind::RockFace, "围岩轮廓线".to_owned()),
            (LegendKind::Line("中心线", 6, Some("CENTER_14JU")), "隧洞中心线".to_owned()),
        ],
    );
    push_notes_f(
        &mut ents,
        f,
        tx0,
        7900.0,
        &[
            "1. 图中尺寸单位以 mm 计，高程与桩号以 m 计。".to_owned(),
            "2. 先行喷锚初期支护，二次衬砌按分段跳仓浇筑。".to_owned(),
            "3. 底部两侧设透水盲沟，具体位置按地质渗水调整。".to_owned(),
            "4. 【重要】示意模板，须经专业设计复核签审后执行。".to_owned(),
        ],
        1.6,
        4.6,
    );

    spec["entities"] = Value::Array(ents);
    let mut metrics = BTreeMap::new();
    metrics.insert("net_m2".into(), json!(r2(net_m2)));
    metrics.insert("lining_m3_per_m".into(), json!(r2(lining_m3)));
    metrics.insert("shotcrete_m3_per_m".into(), json!(r2(shot_m3)));
    metrics.insert("bolt_m_per_m".into(), json!(r2(bolt_m)));
    Ok((spec, ParamSummary { metrics }))
}

/// 2. 竖井圆形断面开挖支护图 (`vertical_shaft_support`, A3 1:75, true 1:1 mm).
pub(crate) fn build_vertical_shaft_support(
    tpl_dir: &Path,
    fields: &BTreeMap<String, String>,
    p: &RenderParams,
    today_cn: &str,
) -> Result<(Value, ParamSummary), String> {
    let inner_dia = check_range("井筒净径 span_mm", p.span_mm.unwrap_or(5000.0), 3000.0, 9000.0)?;
    let shot_t = check_range("喷砼厚 shotcrete_mm", p.shotcrete_mm.unwrap_or(200.0), 80.0, 350.0)?;
    let bolt_n = check_range("锚杆根数 bolt_count", p.bolt_count.unwrap_or(12) as f64, 6.0, 24.0)? as u32;
    let bolt_len_m = check_range("锚杆长 bolt_len_m", p.bolt_len_m.unwrap_or(2.5), 1.5, 6.0)?;
    let bolt_sp_m = check_range("锚杆排距 bolt_spacing_m", p.bolt_spacing_m.unwrap_or(1.5), 0.8, 3.0)?;
    let f = PaperFrame::A3;

    let r_in = inner_dia * 0.5;
    let r_exc = r_in + shot_t;
    let net_m2 = PI * (r_in / 1000.0).powi(2);
    let shot_m3 = PI * ((r_exc / 1000.0).powi(2) - (r_in / 1000.0).powi(2));
    let bolt_m = (bolt_n as f64) * bolt_len_m / bolt_sp_m;

    let defaults = vec![
        ("project", "水利水电工程基线打样".to_owned()),
        ("subproject", "厂房通风竖井开挖支护".to_owned()),
        ("contract", "14JU-TPL-05".to_owned()),
        ("phase", "示意模板(待签审)".to_owned()),
        ("title1", "通风竖井水平断面".to_owned()),
        ("title2", "开挖支护设计图".to_owned()),
        ("scaleLabel", "1:75".to_owned()),
        ("date", today_cn.to_owned()),
        ("drawingNo", "SJ-01".to_owned()),
        ("drawer", DEFAULT_DRAWER.to_owned()),
    ];
    let (mut spec, mut ents) = load_base_spec(tpl_dir, A3_SPEC_FILE, &defaults, fields, today_cn)?;
    push_title_header_f(
        &mut ents,
        f,
        "通风竖井水平断面开挖支护设计图",
        &format!("净径 {:.1}m · C25喷砼 {:.0}mm · {}根锚杆 · 1:75 · 单位：mm", inner_dia / 1000.0, shot_t, bolt_n),
        Some(5),
    );

    let cx = 9200.0;
    let cy = 11300.0;
    let exc_outer = circle_pts(cx, cy, r_exc, 96);
    let lin_inner = circle_pts(cx, cy, r_in, 96);
    ents.push(hatch_pattern(&exc_outer, Some(&[lin_inner]), "ANSI31", 5.5, 45.0, "喷射混凝土", 3));
    ents.push(circle(cx, cy, r_in, "喷射混凝土", Some(3)));
    ents.push(circle(cx, cy, r_exc, "结构线-已开挖", Some(7)));
    ents.push(line(cx - r_exc - 550.0, cy, cx + r_exc + 550.0, cy, "中心线", Some(6), Some("CENTER_14JU")));
    ents.push(line(cx, cy - r_exc - 550.0, cx, cy + r_exc + 550.0, "中心线", Some(6), Some("CENTER_14JU")));
    push_radial_rock_ticks(&mut ents, cx, cy, r_exc, 28, 850.0);

    // Reserved vent duct & ladder bay inside shaft
    ents.push(circle(cx - r_in * 0.44, cy + r_in * 0.25, 500.0, "标注", Some(4)));
    ents.push(text_f(f, cx - r_in * 0.44, cy + r_in * 0.25, "风筒Φ1000", 1.35, "MC", "标注", 4));
    ents.push(rect(cx + r_in * 0.16, cy - r_in * 0.56, 800.0, 900.0, "标注", Some(4), None));
    ents.push(text_f(f, cx + r_in * 0.16 + 400.0, cy - r_in * 0.56 + 450.0, "爬梯井", 1.35, "MC", "标注", 4));

    let draw_len = (bolt_len_m * 1000.0).min(2400.0);
    // Offset by half a step so no bolt crosses the bottom 5000/5400 dims or vertical centerline.
    let step_deg = 360.0 / (bolt_n as f64);
    let half_step = step_deg * 0.5;
    for i in 0..bolt_n {
        let a = (90.0_f64 - half_step - (i as f64) * step_deg).to_radians();
        let p0 = [cx + r_in * a.cos(), cy + r_in * a.sin()];
        let p1 = [cx + (r_exc + draw_len) * a.cos(), cy + (r_exc + draw_len) * a.sin()];
        ents.push(line(p0[0], p0[1], p1[0], p1[1], "锚杆支护", Some(1), None));
        ents.push(circle(p1[0], p1[1], 110.0, "锚杆支护", Some(1)));
    }

    // Native DXF DIMENSION entities (1:1 mm)
    let da = 35.0_f64.to_radians();
    ents.push(dim_diameter([cx, cy], [cx + r_in * da.cos(), cy + r_in * da.sin()], 0.0));
    ents.push(dim_x(cx - r_in, cy, cx + r_in, cy, -(r_exc + 1150.0)));
    ents.push(dim_x(cx - r_exc, cy, cx + r_exc, cy, -(r_exc + 2050.0)));
    let a0 = (90.0_f64 - half_step).to_radians();
    let a1 = (90.0_f64 - half_step - step_deg).to_radians();
    ents.push(dim_angular(
        [cx, cy],
        [cx + (r_exc + draw_len * 0.65) * a0.cos(), cy + (r_exc + draw_len * 0.65) * a0.sin()],
        [cx + (r_exc + draw_len * 0.65) * a1.cos(), cy + (r_exc + draw_len * 0.65) * a1.sin()],
        r_exc + draw_len * 0.5,
    ));
    push_section_caption_f(&mut ents, f, cx, cy - r_exc - 3200.0, "竖井水平断面 (1:75)", None, 2900.0);

    let blt_a = (90.0_f64 - half_step - step_deg).to_radians();
    push_shelf_leader_f(
        &mut ents,
        f,
        [cx + (r_exc + draw_len * 0.72) * blt_a.cos(), cy + (r_exc + draw_len * 0.72) * blt_a.sin()],
        [15600.0, 15250.0],
        19600.0,
        "系统锚杆 Φ25",
        Some(&format!("L={bolt_len_m:.1}m {bolt_n}根/环 @{bolt_sp_m:.1}m")),
    );
    let sh_a = -18.0_f64.to_radians();
    push_shelf_leader_f(
        &mut ents,
        f,
        [cx + (r_in + shot_t * 0.5) * sh_a.cos(), cy + (r_in + shot_t * 0.5) * sh_a.sin()],
        [15600.0, 10200.0],
        19600.0,
        "C25 喷射混凝土",
        Some(&format!("厚 {shot_t:.0}mm ({shot_m3:.2} m³/m)")),
    );

    let tx0 = 20500.0;
    ents.push(text_f(f, tx0 + 4700.0, 18050.0, "竖井支护每延米工程量表", 2.3, "MC", "表格", 7));
    ents.push(json!({
        "type": "table",
        "at": [tx0, 17400.0],
        "cells": [
            ["项目", "设计参数", "每延米量"],
            ["井筒净径", format!("D = {:.1} m (R={r_in:.0})", inner_dia / 1000.0), format!("{net_m2:.2} m²")],
            ["喷射混凝土", format!("C25 厚{shot_t:.0}mm"), format!("{shot_m3:.2} m³")],
            ["系统锚杆", format!("{bolt_n}Φ25 L={bolt_len_m:.1}m @{bolt_sp_m:.1}m"), format!("{bolt_m:.1} m")],
            ["施工设施", "风筒Φ1000 / 爬梯井", "预留占位"]
        ],
        "row_height": 780,
        "column_widths": [2400, 4600, 2400],
        "layer": "表格",
        "color": 7
    }));
    push_legend_v2(
        &mut ents,
        f,
        tx0,
        9250.0,
        9400.0,
        &[
            (LegendKind::RockFace, "竖井开挖轮廓线".to_owned()),
            (LegendKind::Shotcrete, format!("C25 喷射砼 ({shot_t:.0}mm)")),
            (LegendKind::Bolt, "Φ25 径向系统锚杆".to_owned()),
            (LegendKind::Line("标注", 4, None), "风筒 / 爬梯井预留".to_owned()),
            (LegendKind::Line("中心线", 6, Some("CENTER_14JU")), "井筒中心线".to_owned()),
        ],
    );
    push_notes_f(
        &mut ents,
        f,
        tx0,
        7950.0,
        &[
            "1. 图中尺寸单位以 mm 计，高程与桩号以 m 计。".to_owned(),
            "2. 井口应设封闭防护栏及防坠落安全设施。".to_owned(),
            "3. 采用反井导井扩挖并及时跟进喷锚支护。".to_owned(),
            "4. 【重要】示意模板，须经专业设计复核签审后执行。".to_owned(),
        ],
        1.6,
        4.6,
    );

    spec["entities"] = Value::Array(ents);
    let mut metrics = BTreeMap::new();
    metrics.insert("net_m2".into(), json!(r2(net_m2)));
    metrics.insert("shotcrete_m3_per_m".into(), json!(r2(shot_m3)));
    metrics.insert("bolt_m_per_m".into(), json!(r2(bolt_m)));
    Ok((spec, ParamSummary { metrics }))
}

/// 3. 隧洞固结及回填灌浆环向布置图 (`grouting_ring_layout`, A3 1:75, true 1:1 mm).
pub(crate) fn build_grouting_ring(
    tpl_dir: &Path,
    fields: &BTreeMap<String, String>,
    p: &RenderParams,
    today_cn: &str,
) -> Result<(Value, ParamSummary), String> {
    let inner_dia = check_range("内径 span_mm", p.span_mm.unwrap_or(5200.0), 3000.0, 9000.0)?;
    let lining_t = check_range("二衬厚 lining_t_mm", p.lining_t_mm.unwrap_or(450.0), 250.0, 900.0)?;
    let hole_n = (check_range("固结孔数 grout_hole_count", p.grout_hole_count.unwrap_or(8) as f64, 4.0, 16.0)? as u32 / 2) * 2;
    let hole_depth_m = check_range("固结孔深 grout_depth_m", p.grout_depth_m.unwrap_or(3.2), 1.5, 8.0)?;
    let ring_sp_m = check_range("排距 grout_ring_spacing_m", p.grout_ring_spacing_m.unwrap_or(2.0), 1.0, 4.0)?;
    let backfill_deg = check_range("回填顶角 backfill_deg", p.backfill_deg.unwrap_or(120.0), 60.0, 180.0)?;
    let f = PaperFrame::A3;

    let r_in = inner_dia * 0.5;
    let r_out = r_in + lining_t;
    let bf_holes = ((backfill_deg / 30.0).round() as u32).clamp(3, 6);
    let grout_m_per_ring = r2((hole_n as f64) * hole_depth_m + (bf_holes as f64) * (lining_t / 1000.0 + 0.10));

    let defaults = vec![
        ("project", "水利水电工程基线打样".to_owned()),
        ("subproject", "隧洞回填与固结灌浆工程".to_owned()),
        ("contract", "14JU-TPL-14".to_owned()),
        ("phase", "示意模板(待签审)".to_owned()),
        ("title1", "隧洞固结及回填灌浆".to_owned()),
        ("title2", "环向孔位布置断面图".to_owned()),
        ("scaleLabel", "1:75".to_owned()),
        ("date", today_cn.to_owned()),
        ("drawingNo", "GJ-01".to_owned()),
        ("drawer", DEFAULT_DRAWER.to_owned()),
    ];
    let (mut spec, mut ents) = load_base_spec(tpl_dir, A3_SPEC_FILE, &defaults, fields, today_cn)?;
    push_title_header_f(
        &mut ents,
        f,
        "隧洞固结及回填灌浆环向孔位布置断面图",
        &format!("回填顶角 {backfill_deg:.0}° ({bf_holes}孔) + 全环 {hole_n} 孔Ⅰ/Ⅱ序固结灌浆 @{ring_sp_m:.1}m · 1:75"),
        Some(5),
    );

    let cx = 9200.0;
    let cy = 11300.0;
    let out_pts = circle_pts(cx, cy, r_out, 96);
    let in_pts = circle_pts(cx, cy, r_in, 96);
    ents.push(hatch_pattern(&out_pts, Some(&[in_pts]), "ANSI31", 7.0, 45.0, "二衬混凝土", 4));
    ents.push(circle(cx, cy, r_in, "二衬混凝土", Some(7)));
    ents.push(circle(cx, cy, r_out, "二衬混凝土", Some(4)));
    ents.push(line(cx - r_out - 550.0, cy, cx + r_out + 550.0, cy, "中心线", Some(6), Some("CENTER_14JU")));
    ents.push(line(cx, cy - r_out - 550.0, cx, cy + r_out + 550.0, "中心线", Some(6), Some("CENTER_14JU")));
    push_radial_rock_ticks(&mut ents, cx, cy, r_out, 28, 700.0);

    // Crown backfill arc + shallow holes
    let bf_half = backfill_deg * 0.5;
    let bf_arc: Vec<[f64; 2]> = (0..=24)
        .map(|k| {
            let a = (90.0 - bf_half + backfill_deg * (k as f64) / 24.0).to_radians();
            [cx + (r_out + 180.0) * a.cos(), cy + (r_out + 180.0) * a.sin()]
        })
        .collect();
    ents.push(poly(&bf_arc, false, "标注", Some(4), None));
    for k in 0..bf_holes {
        let deg = 90.0 - bf_half + backfill_deg * (k as f64 + 0.5) / (bf_holes as f64);
        let a = deg.to_radians();
        ents.push(line(
            cx + r_in * a.cos(),
            cy + r_in * a.sin(),
            cx + (r_out + 350.0) * a.cos(),
            cy + (r_out + 350.0) * a.sin(),
            "标注",
            Some(4),
            None,
        ));
    }

    // Alternating I-stage (red solid) & II-stage (orange dashed/line) consolidation grout holes
    let draw_l = (hole_depth_m * 820.0).clamp(1800.0, 2900.0);
    for i in 0..hole_n {
        let deg = 90.0 - (i as f64) * 360.0 / (hole_n as f64);
        let a = deg.to_radians();
        let is_i = i % 2 == 0;
        let p0 = [cx + r_in * a.cos(), cy + r_in * a.sin()];
        let p1 = [cx + (r_out + draw_l) * a.cos(), cy + (r_out + draw_l) * a.sin()];
        ents.push(line(
            p0[0],
            p0[1],
            p1[0],
            p1[1],
            "锚杆支护",
            Some(if is_i { 1 } else { 30 }),
            if is_i { None } else { Some("CENTER_14JU") },
        ));
        ents.push(circle(p1[0], p1[1], 115.0, "锚杆支护", Some(if is_i { 1 } else { 30 })));
        let tx = cx + (r_out + draw_l + 480.0) * a.cos();
        let ty = cy + (r_out + draw_l + 480.0) * a.sin();
        ents.push(text_f(f, tx, ty, if is_i { "Ⅰ" } else { "Ⅱ" }, 1.65, "MC", "锚杆支护", if is_i { 1 } else { 30 }));
    }

    // Native DXF DIMENSION entities (1:1 mm)
    let da = 35.0_f64.to_radians();
    ents.push(dim_diameter([cx, cy], [cx + r_in * da.cos(), cy + r_in * da.sin()], 0.0));
    ents.push(dim_x(cx - r_in, cy, cx + r_in, cy, -(r_out + 1150.0)));
    ents.push(dim_x(cx - r_out, cy, cx + r_out, cy, -(r_out + 2050.0)));
    if hole_n >= 4 {
        let a0 = (90.0_f64 - 360.0 / (hole_n as f64)).to_radians();
        let a1 = (90.0_f64 - 2.0 * 360.0 / (hole_n as f64)).to_radians();
        ents.push(dim_angular(
            [cx, cy],
            [cx + (r_out + draw_l * 0.55) * a0.cos(), cy + (r_out + draw_l * 0.55) * a0.sin()],
            [cx + (r_out + draw_l * 0.55) * a1.cos(), cy + (r_out + draw_l * 0.55) * a1.sin()],
            r_out + draw_l * 0.48,
        ));
    }
    push_section_caption_f(&mut ents, f, cx, cy - r_out - 3200.0, "灌浆环向孔位布置断面 (1:75)", None, 2900.0);

    let g1 = 45.0_f64.to_radians();
    push_shelf_leader_f(
        &mut ents,
        f,
        [cx + (r_out + draw_l * 0.65) * g1.cos(), cy + (r_out + draw_l * 0.65) * g1.sin()],
        [15600.0, 14600.0],
        19600.0,
        "Ⅱ序固结灌浆孔",
        Some(&format!("L={hole_depth_m:.1}m（加密）")),
    );
    let g0 = 0.0_f64;
    push_shelf_leader_f(
        &mut ents,
        f,
        [cx + (r_out + draw_l * 0.55) * g0.cos(), cy + (r_out + draw_l * 0.55) * g0.sin()],
        [15600.0, 10200.0],
        19600.0,
        "Ⅰ序固结灌浆孔",
        Some(&format!("L={hole_depth_m:.1}m @{ring_sp_m:.1}m")),
    );

    let tx0 = 20500.0;
    ents.push(text_f(f, tx0 + 4700.0, 18050.0, "回填及固结灌浆参数表", 2.3, "MC", "表格", 7));
    ents.push(json!({
        "type": "table",
        "at": [tx0, 17400.0],
        "cells": [
            ["灌浆类型", "孔数 / 排距", "压力 / 水灰比"],
            ["回填灌浆", format!("拱顶{backfill_deg:.0}° {bf_holes}孔 @{ring_sp_m:.1}m"), "0.2~0.3MPa / 0.5:1"],
            ["Ⅰ序固结", format!("{}孔 @{ring_sp_m:.1}m", hole_n / 2), "0.5~0.8MPa / 分级"],
            ["Ⅱ序固结", format!("{}孔 错位 @{ring_sp_m:.1}m", hole_n / 2), "0.6~1.0MPa / 分级"],
            ["单环钻孔", format!("入岩深 {hole_depth_m:.1}m · Φ42~56"), format!("{grout_m_per_ring:.1} m/环")],
            ["灌浆顺序", "先回填后固结", "自低向高分序加密"]
        ],
        "row_height": 740,
        "column_widths": [2400, 4100, 2900],
        "layer": "表格",
        "color": 7
    }));
    push_legend_v2(
        &mut ents,
        f,
        tx0,
        8950.0,
        9400.0,
        &[
            (LegendKind::Concrete, format!("C30 二衬混凝土 ({lining_t:.0}mm)")),
            (LegendKind::Line("标注", 4, None), format!("拱顶 {backfill_deg:.0}° 回填灌浆范围")),
            (LegendKind::Line("锚杆支护", 1, None), "Ⅰ序固结灌浆孔 (实线)".to_owned()),
            (LegendKind::Line("锚杆支护", 30, Some("CENTER_14JU")), "Ⅱ序固结灌浆孔 (虚线)".to_owned()),
            (LegendKind::Line("中心线", 6, Some("CENTER_14JU")), "隧洞中心线".to_owned()),
        ],
    );
    push_notes_f(
        &mut ents,
        f,
        tx0,
        7900.0,
        &[
            "1. 衬砌混凝土强度达设计 70% 后方可进行灌浆作业。".to_owned(),
            "2. 回填灌浆结束 7d 后按Ⅰ→Ⅱ序分序加密固结灌浆。".to_owned(),
            "3. 孔口严格控制灌浆压力与抬动变形监测。".to_owned(),
            "4. 按现行水工建筑物水泥灌浆施工技术规范执行（待签审）。".to_owned(),
        ],
        1.6,
        4.6,
    );

    spec["entities"] = Value::Array(ents);
    let mut metrics = BTreeMap::new();
    metrics.insert("grout_hole_count".into(), json!(hole_n + bf_holes));
    metrics.insert("grout_m_per_ring".into(), json!(grout_m_per_ring));
    metrics.insert("grout_depth_m".into(), json!(hole_depth_m));
    Ok((spec, ParamSummary { metrics }))
}

/// 4. 洞室监控量测断面布置图 (`cavern_monitoring_layout`, A3 1:75, floor-free shotcrete!).
pub(crate) fn build_monitoring_layout(
    tpl_dir: &Path,
    fields: &BTreeMap<String, String>,
    p: &RenderParams,
    today_cn: &str,
) -> Result<(Value, ParamSummary), String> {
    let span_mm = check_range("净跨 span_mm", p.span_mm.unwrap_or(6000.0), 4000.0, 9500.0)?;
    let wall_h_mm = check_range("直墙高 wall_h_mm", p.wall_h_mm.unwrap_or(3000.0), 1500.0, 5500.0)?;
    let shot_t = check_range("喷砼厚 shotcrete_mm", p.shotcrete_mm.unwrap_or(150.0), 80.0, 300.0)?;
    let ext_depth_m = check_range("多点位移计深 ext_depth_m", p.ext_depth_m.unwrap_or(4.0), 2.0, 8.0)?;
    let conv_lines = check_range("收敛测线道数 conv_lines", p.conv_lines.unwrap_or(2) as f64, 1.0, 3.0)? as u32;
    let f = PaperFrame::A3;

    let r_in = span_mm * 0.5;
    let r_out = r_in + shot_t;
    let h_tot = wall_h_mm + r_in;
    if h_tot > 8600.0 {
        return Err("洞室总高超过 A3 1:75 图幅上限(8600mm)，请减小跨度或直墙高".to_owned());
    }

    let defaults = vec![
        ("project", "水利水电工程基线打样".to_owned()),
        ("subproject", "地下洞室施工期安全监测".to_owned()),
        ("contract", "14JU-TPL-11".to_owned()),
        ("phase", "示意模板(待签审)".to_owned()),
        ("title1", "地下洞室监控量测".to_owned()),
        ("title2", "典型断面布置图".to_owned()),
        ("scaleLabel", "1:75".to_owned()),
        ("date", today_cn.to_owned()),
        ("drawingNo", "JC-01".to_owned()),
        ("drawer", DEFAULT_DRAWER.to_owned()),
    ];
    let (mut spec, mut ents) = load_base_spec(tpl_dir, A3_SPEC_FILE, &defaults, fields, today_cn)?;
    push_title_header_f(
        &mut ents,
        f,
        "地下洞室监控量测典型断面布置图",
        &format!("净跨 {:.1}m · {}道收敛测线 · 3点位移计深 {:.1}m · 1:75 · 单位：mm", span_mm / 1000.0, conv_lines, ext_depth_m),
        Some(5),
    );

    let cx = 9200.0;
    let by = (11800.0 - h_tot * 0.5).clamp(7600.0, 9600.0);
    let sy = by + wall_h_mm;
    // Open U-shaped shotcrete ring — zero bottom-slab shotcrete!
    let ring = arch_open_ring_poly(cx, by, sy, r_in, r_out, 64);
    ents.push(poly(&arch_open_path(cx, by, sy, r_in, 64), false, "喷射混凝土", Some(3), None));
    ents.push(poly(&arch_open_path(cx, by, sy, r_out, 64), false, "结构线-已开挖", Some(7), None));
    ents.push(hatch_pattern(&ring, None, "ANSI31", 5.5, 45.0, "喷射混凝土", 3));
    ents.push(line(cx - r_out - 450.0, by, cx + r_out + 450.0, by, "围岩", Some(7), None));
    push_rock_face_ticks(&mut ents, [cx - r_out - 450.0, by], [cx + r_out + 450.0, by], 220.0, 900.0, -1.0);
    ents.push(line(cx, by - 450.0, cx, sy + r_out + 550.0, "中心线", Some(6), Some("CENTER_14JU")));

    // GJ crown settlement marker
    let crown_y = sy + r_in;
    ents.push(circle(cx, crown_y - 180.0, 140.0, "锚杆支护", Some(1)));
    ents.push(line(cx - 240.0, crown_y - 180.0, cx + 240.0, crown_y - 180.0, "锚杆支护", Some(1), None));

    // Horizontal convergence lines SL-1..N
    for i in 0..conv_lines {
        let frac = if conv_lines == 1 {
            0.55
        } else {
            0.88 - (i as f64) * (0.58 / ((conv_lines - 1) as f64))
        };
        let ly = by + wall_h_mm * frac;
        ents.push(line(cx - r_in, ly, cx + r_in, ly, "标注", Some(5), Some("CENTER_14JU")));
        ents.push(circle(cx - r_in, ly, 105.0, "标注", Some(5)));
        ents.push(circle(cx + r_in, ly, 105.0, "标注", Some(5)));
        ents.push(text_f(f, cx, ly + 220.0, &format!("SL-{} 水平收敛测线", i + 1), 1.45, "MC", "标注", 5));
    }

    // 3 Multipoint extensometers M-1 (crown 90°), M-2 (left shoulder 135°), M-3 (right shoulder 45°)
    // Clamp vertical reach strictly below the graphic scale bar (`y <= 16900`) at max tunnel height.
    let ext_max_y = 16900.0;
    let ext_draw = (ext_depth_m * 750.0)
        .clamp(1600.0, 3200.0)
        .min((ext_max_y - sy - r_out).max(900.0));
    for deg in [90.0_f64, 135.0, 45.0] {
        let a = deg.to_radians();
        let p0 = [cx + r_in * a.cos(), sy + r_in * a.sin()];
        let p1 = [cx + (r_out + ext_draw) * a.cos(), sy + (r_out + ext_draw) * a.sin()];
        ents.push(line(p0[0], p0[1], p1[0], p1[1], "标注", Some(30), None));
        for t in [0.33_f64, 0.66, 1.0] {
            let ax = cx + (r_out + ext_draw * t) * a.cos();
            let ay = sy + (r_out + ext_draw * t) * a.sin();
            ents.push(rect(ax - 95.0, ay - 95.0, 190.0, 190.0, "标注", Some(30), None));
        }
    }
    // AG bolt stress gauges (65°, 115°)
    for deg in [65.0_f64, 115.0] {
        let a = deg.to_radians();
        let p0 = [cx + r_in * a.cos(), sy + r_in * a.sin()];
        let p1 = [cx + (r_out + 1650.0) * a.cos(), sy + (r_out + 1650.0) * a.sin()];
        ents.push(line(p0[0], p0[1], p1[0], p1[1], "标注", Some(4), None));
        ents.push(circle(p1[0], p1[1], 110.0, "标注", Some(4)));
    }

    // Native DXF DIMENSION entities (1:1 mm)
    ents.push(dim_x(cx - r_in, by, cx + r_in, by, -1100.0));
    ents.push(dim_y(cx - r_in, by, cx - r_in, sy + r_in, -1250.0));
    push_section_caption_f(&mut ents, f, cx, by - 2200.0, "监控量测典型断面 (1:75)", None, 2900.0);

    // Leaders (keep M-1 shelf neatly below graphic scale bar)
    let m1_tip_y = sy + r_out + ext_draw;
    let m1_shelf_y = m1_tip_y.min(16850.0);
    push_shelf_leader_f(&mut ents, f, [cx, m1_tip_y], [15000.0, m1_shelf_y], 19000.0, "M-1 多点位移计", Some(&format!("3点深度 {ext_depth_m:.1}m")));
    push_shelf_leader_f(&mut ents, f, [cx - (r_out + ext_draw) * 0.707, sy + (r_out + ext_draw) * 0.707], [4600.0, (sy + r_out + ext_draw - 300.0).min(16700.0)], 2350.0, "M-2 左拱位移计", Some("3点测锚"));
    push_shelf_leader_f(&mut ents, f, [cx + (r_out + ext_draw) * 0.707, sy + (r_out + ext_draw) * 0.707], [15200.0, (sy + r_out + ext_draw * 0.55).min(14800.0)], 19000.0, "M-3 右拱位移计", Some("3点测锚"));
    push_shelf_leader_f(&mut ents, f, [cx, crown_y - 180.0], [15200.0, sy + 1800.0], 19000.0, "GJ 拱顶沉降点", Some("每日采集 1 次"));

    let tx0 = 20500.0;
    ents.push(text_f(f, tx0 + 4700.0, 18050.0, "监测项目及预警控制表（示意）", 2.25, "MC", "表格", 7));
    ents.push(json!({
        "type": "table",
        "at": [tx0, 17400.0],
        "cells": [
            ["测点", "监测项目", "黄/橙/红预警值", "频次"],
            ["GJ", "拱顶沉降", "15 / 22 / 30 mm", "1次/d"],
            ["SL", "周边收敛", "20 / 30 / 40 mm", "1次/d"],
            ["M1~3", format!("多点位移({ext_depth_m:.0}m)"), "10 / 16 / 24 mm", "1次/2d"],
            ["AG", "锚杆应力", "70/85/100%屈服", "1次/3d"]
        ],
        "row_height": 780,
        "column_widths": [1300, 2600, 3800, 1700],
        "layer": "表格",
        "color": 7
    }));
    push_legend_v2(
        &mut ents,
        f,
        tx0,
        9250.0,
        9400.0,
        &[
            (LegendKind::Line("锚杆支护", 1, None), "GJ 拱顶沉降测标".to_owned()),
            (LegendKind::Line("标注", 5, Some("CENTER_14JU")), "SL 水平收敛测线".to_owned()),
            (LegendKind::Line("标注", 30, None), format!("M 多点位移计 ({ext_depth_m:.1}m)")),
            (LegendKind::Line("标注", 4, None), "AG 锚杆应力计".to_owned()),
            (LegendKind::Shotcrete, format!("C25 喷射保护层 ({shot_t:.0}mm · 底板不喷)")),
        ],
    );
    push_notes_f(
        &mut ents,
        f,
        tx0,
        7950.0,
        &[
            "1. 监测断面间距 10~15m，软弱围岩加密至 5m。".to_owned(),
            "2. 开挖后 24h 内完成初始读数采集并保护测头。".to_owned(),
            "3. 达到橙色预警立即停工复核并加密支护。".to_owned(),
            "4. 阈值仅为模板示意，须经设计签审确定。".to_owned(),
        ],
        1.6,
        4.6,
    );

    spec["entities"] = Value::Array(ents);
    let mut metrics = BTreeMap::new();
    metrics.insert("ext_depth_m".into(), json!(ext_depth_m));
    metrics.insert("conv_lines".into(), json!(conv_lines));
    metrics.insert("span_mm".into(), json!(span_mm));
    Ok((spec, ParamSummary { metrics }))
}

/// 5. 通风风水管与排水断面布置 (`tunnel_mep_utilities`, A3 1:75, floor-free shotcrete!).
pub(crate) fn build_mep_utilities(
    tpl_dir: &Path,
    fields: &BTreeMap<String, String>,
    p: &RenderParams,
    today_cn: &str,
) -> Result<(Value, ParamSummary), String> {
    let span_mm = check_range("净跨 span_mm", p.span_mm.unwrap_or(6000.0), 4200.0, 9500.0)?;
    let wall_h_mm = check_range("直墙高 wall_h_mm", p.wall_h_mm.unwrap_or(3000.0), 2200.0, 5500.0)?;
    let shot_t = check_range("喷砼厚 shotcrete_mm", p.shotcrete_mm.unwrap_or(150.0), 80.0, 300.0)?;
    let vent_dia = check_range("风筒直径 vent_dia_mm", p.vent_dia_mm.unwrap_or(1000.0), 500.0, 1800.0)?;
    let ditch_w = check_range("排水沟宽 ditch_w_mm", p.ditch_w_mm.unwrap_or(450.0), 250.0, 900.0)?;
    let ditch_h = check_range("排水沟深 ditch_h_mm", p.ditch_h_mm.unwrap_or(200.0), 150.0, 600.0)?;
    let f = PaperFrame::A3;

    let r_in = span_mm * 0.5;
    let r_out = r_in + shot_t;
    let h_tot = wall_h_mm + r_in;
    if h_tot > 8600.0 {
        return Err("洞室总高超过 A3 1:75 图幅上限(8600mm)，请减小跨度或直墙高".to_owned());
    }

    let defaults = vec![
        ("project", "水利水电工程基线打样".to_owned()),
        ("subproject", "洞室施工期风水电及排水".to_owned()),
        ("contract", "14JU-TPL-12".to_owned()),
        ("phase", "示意模板(待签审)".to_owned()),
        ("title1", "隧洞施工通风风水电".to_owned()),
        ("title2", "及排水断面布置图".to_owned()),
        ("scaleLabel", "1:75".to_owned()),
        ("date", today_cn.to_owned()),
        ("drawingNo", "JD-01".to_owned()),
        ("drawer", DEFAULT_DRAWER.to_owned()),
    ];
    let (mut spec, mut ents) = load_base_spec(tpl_dir, A3_SPEC_FILE, &defaults, fields, today_cn)?;
    push_title_header_f(
        &mut ents,
        f,
        "隧洞施工通风、风水电及排水断面布置图",
        &format!("含 20t 自卸车限界校核 · 风筒 Φ{vent_dia:.0}mm · 排水沟 {ditch_w:.0}×{ditch_h:.0}mm · 1:75"),
        Some(5),
    );

    let cx = 9200.0;
    let by = (11800.0 - h_tot * 0.5).clamp(7600.0, 9600.0);
    let sy = by + wall_h_mm;
    let ring = arch_open_ring_poly(cx, by, sy, r_in, r_out, 64);
    ents.push(poly(&arch_open_path(cx, by, sy, r_in, 64), false, "喷射混凝土", Some(3), None));
    ents.push(poly(&arch_open_path(cx, by, sy, r_out, 64), false, "结构线-已开挖", Some(7), None));
    ents.push(hatch_pattern(&ring, None, "ANSI31", 5.5, 45.0, "喷射混凝土", 3));
    ents.push(line(cx - r_out - 450.0, by, cx + r_out + 450.0, by, "围岩", Some(7), None));
    push_rock_face_ticks(&mut ents, [cx - r_out - 450.0, by], [cx + r_out + 450.0, by], 220.0, 900.0, -1.0);
    ents.push(line(cx, by - 450.0, cx, sy + r_out + 500.0, "中心线", Some(6), Some("CENTER_14JU")));

    // 20t haulage truck clearance envelope (2600 x 3340)
    let truck_w = 2600.0_f64;
    let truck_h = 3340.0_f64;
    ents.push(rect(cx - truck_w * 0.5, by, truck_w, truck_h, "标注", Some(5), Some("CENTER_14JU")));
    ents.push(text_f(f, cx, by + truck_h * 0.5, &format!("运输限界 {truck_w:.0}×{truck_h:.0}"), 1.45, "MC", "标注", 5));

    // Crown suspended vent duct (offset slightly left of crown center)
    let vent_r = vent_dia * 0.5;
    let vx = cx - (r_in * 0.34).min(950.0);
    let vy = sy + (r_in * r_in - (vx - cx).powi(2)).max(1.0).sqrt() - vent_r - 220.0;
    ents.push(circle(vx, vy, vent_r, "标注", Some(30)));

    // Left wall pipes: high-pressure air (DN150), water (DN100), drain (DN150)
    let px = cx - r_in + 360.0;
    for (py_off, r_pipe, col) in [(2300.0_f64, 125.0, 1u32), (1750.0, 105.0, 3), (1200.0, 125.0, 4)] {
        ents.push(circle(px, by + py_off.min(wall_h_mm - 200.0), r_pipe, "标注", Some(col)));
    }
    // Right wall 10kV cable tray + 36V safety lamp
    let kx = cx + r_in - 320.0;
    let ky = by + (wall_h_mm * 0.72);
    ents.push(rect(kx - 160.0, ky - 110.0, 320.0, 220.0, "锚杆支护", Some(1), None));
    ents.push(circle(kx, ky + 380.0, 95.0, "标注", Some(30)));

    // Left floor drainage ditch (cut into floor, zero shotcrete!)
    ents.push(rect(cx - r_in + 160.0, by - ditch_h, ditch_w, ditch_h, "标注", Some(4), None));

    // Check vertical clearance between vent duct bottom and truck top
    let vent_clear_mm = r2(vy - vent_r - (by + truck_h));

    // Native DXF DIMENSION entities (1:1 mm)
    ents.push(dim_x(cx - r_in, by, cx + r_in, by, -1150.0));
    ents.push(dim_y(cx - r_in, by, cx - r_in, sy + r_in, -1250.0));
    let da = (-35.0_f64).to_radians();
    ents.push(dim_diameter([vx, vy], [vx + vent_r * da.cos(), vy + vent_r * da.sin()], 0.0));
    push_section_caption_f(&mut ents, f, cx, by - 2250.0, "施工风水电及排水断面 (1:75)", None, 2900.0);

    push_shelf_leader_f(&mut ents, f, [vx, vy + vent_r], [15000.0, sy + r_out + 1000.0], 19000.0, &format!("Φ{vent_dia:.0} 阻燃风筒"), Some("距掌子面 10~15m"));
    push_shelf_leader_f(&mut ents, f, [kx + 160.0, ky], [15000.0, ky + 1400.0], 19000.0, "10kV 电缆桥架", Some("配挂 36V 照明灯"));
    push_shelf_leader_f(&mut ents, f, [px, by + 1750.0_f64.min(wall_h_mm - 200.0)], [4800.0, by + wall_h_mm + 950.0], 2300.0, "供风 / 供水 / 排水管", Some("DN150 / DN100 / DN150"));
    push_shelf_leader_f(&mut ents, f, [cx - r_in + 160.0 + ditch_w * 0.5, by - ditch_h * 0.5], [4800.0, by + 400.0], 2300.0, "洞底排水沟", Some(&format!("{ditch_w:.0}×{ditch_h:.0} mm")));

    let tx0 = 20500.0;
    ents.push(text_f(f, tx0 + 4700.0, 18050.0, "施工风水电管线配置表", 2.3, "MC", "表格", 7));
    ents.push(json!({
        "type": "table",
        "at": [tx0, 17400.0],
        "cells": [
            ["系统", "规格型号", "敷设位置"],
            ["施工通风", format!("Φ{vent_dia:.0} 负压/压入风筒"), "拱肩吊挂"],
            ["高压供风", "DN150 无缝钢管", "左侧壁上层"],
            ["施工供水", "DN100 镀锌钢管", "左侧壁中层"],
            ["抽排水", format!("DN150 + 沟{ditch_w:.0}×{ditch_h:.0}"), "左侧壁下/底板"],
            ["供电照明", "10kV桥架 + 36V安全灯", "右侧壁挂架"]
        ],
        "row_height": 740,
        "column_widths": [2100, 4400, 2900],
        "layer": "表格",
        "color": 7
    }));
    push_legend_v2(
        &mut ents,
        f,
        tx0,
        8950.0,
        9400.0,
        &[
            (LegendKind::Line("标注", 30, None), "通风风筒 / 照明灯具".to_owned()),
            (LegendKind::Line("锚杆支护", 1, None), "高压供风 / 电缆桥架".to_owned()),
            (LegendKind::Line("标注", 4, None), "供水排水管 / 排水沟".to_owned()),
            (LegendKind::Line("标注", 5, Some("CENTER_14JU")), "20t 自卸车运输限界".to_owned()),
            (LegendKind::Shotcrete, format!("C25 喷射支护层 ({shot_t:.0}mm · 底板不喷)")),
        ],
    );
    let clear_note = if vent_clear_mm >= 200.0 {
        format!("净空校核：风筒底距限界顶 {vent_clear_mm:.0}mm（满足通行）。")
    } else {
        format!("【预警】风筒底距限界顶仅 {vent_clear_mm:.0}mm，建议减小风筒或扩挖！")
    };
    push_notes_f(
        &mut ents,
        f,
        tx0,
        7900.0,
        &[
            clear_note,
            "1. 动力电缆与风水管道分侧敷设，防垂落碰擦。".to_owned(),
            "2. 作业面风筒出风口距掌子面控制在 10~15m。".to_owned(),
            "3. 掌子面及潮湿段照明采用 36V 以下安全电压。".to_owned(),
        ],
        1.6,
        4.6,
    );

    spec["entities"] = Value::Array(ents);
    let mut metrics = BTreeMap::new();
    metrics.insert("vent_dia_mm".into(), json!(vent_dia));
    metrics.insert("ditch_mm".into(), json!(format!("{ditch_w:.0}x{ditch_h:.0}")));
    metrics.insert("vent_clear_mm".into(), json!(vent_clear_mm));
    Ok((spec, ParamSummary { metrics }))
}
