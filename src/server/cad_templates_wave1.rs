//! Pure-Rust Wave-1 high-frequency Bureau 14 CAD builders derived from real Fumin / Meizhou P2 /
//! Xulong drawings (1,192 DWGs + 438 real scheme figure captions).
//!
//! 1. `tunnel_steel_arch_pipe_shed` — 1:1 `KM-A4891E-S44-01-18/19_x`
//! 2. `vertical_shaft_blast`        — 1:1 `10-24 引水隧洞上、下竖井开挖爆破设计图`
//! 3. `cavern_bench_blast`          — 1:1 `11.1-20 主厂房Ⅴ层深孔梯段开挖爆破设计图`
//! 4. `tunnel_concrete_lining_stage`— 1:1 `11.2-9 钢模台车浇筑段施工方法示意图` (A2 1:100)
//! 5. `tunnel_plug_blocks`          — 1:1 `9.2.3-5 6#施工支洞堵头混凝土分块分层及浇筑程序示意图`
//! 6. `process_flowchart`           — covers 27% of all real Bureau 14 scheme figures (119/438)!

use std::{collections::BTreeMap, f64::consts::PI, path::Path};

use serde_json::{Value, json};

use crate::server::{
    cad_templates_param::{ParamSummary, RenderParams},
    cad_templates_symbols::{
        A2_SPEC_FILE, A3_SPEC_FILE, DEFAULT_DRAWER, LegendKind, PaperFrame, arc, arch_open_path,
        arch_open_ring_poly, arch_poly, check_range, circle, dim_aligned, dim_diameter, dim_x,
        dim_y, hatch_pattern, line, load_base_spec, load_gold_block, load_gold_master, poly,
        polygon_area_mm2, push_legend_v2, push_notes_f, push_rock_face_ticks,
        push_section_caption_f, push_shelf_leader_f, push_solid_dot, push_title_header_f, r2, r3,
        rect, resolve_steel_arch, sanitize_short, text_f,
    },
};

/// 1. Ⅳ/Ⅴ类钢拱架+超前管棚支护 (1:1 `KM-A4891E-S44-01-18/19_x`).
pub(crate) fn build_steel_arch_pipe_shed(
    tpl_dir: &Path,
    fields: &BTreeMap<String, String>,
    p: &RenderParams,
    today_cn: &str,
) -> Result<(Value, ParamSummary), String> {
    let span_mm = check_range("净跨 span_mm", p.span_mm.unwrap_or(6400.0), 4000.0, 9500.0)?;
    let wall_h_mm = check_range("直墙高 wall_h_mm", p.wall_h_mm.unwrap_or(3200.0), 1500.0, 5500.0)?;
    let shot_mm = check_range("喷砼厚 shotcrete_mm", p.shotcrete_mm.unwrap_or(200.0), 100.0, 400.0)?;
    let arch_sp_m = check_range("钢拱架间距 arch_spacing_m", p.arch_spacing_m.unwrap_or(0.75), 0.4, 1.5)?;
    let pipe_len_m = check_range("管棚/小导管长 pipe_len_m", p.pipe_len_m.unwrap_or(4.5), 2.5, 12.0)?;
    let pipe_dip_deg = check_range("外插角 pipe_dip_deg", p.pipe_dip_deg.unwrap_or(12.0), 1.0, 25.0)?;
    let pipe_count = p.pipe_count.unwrap_or(21);
    if !(7..=45).contains(&pipe_count) {
        return Err(format!("超前管棚/小导管根数 pipe_count 须在 7 ~ 45 范围内（收到 {pipe_count}）"));
    }
    let steel = resolve_steel_arch(p.steel_model.as_deref());
    let f = PaperFrame::A3;
    let r_in = span_mm * 0.5;
    let r_out = r_in + shot_mm;
    let h_tot = wall_h_mm + r_in;

    let defaults = vec![
        ("project", "水利水电工程基线打样".to_owned()),
        ("subproject", "Ⅳ/Ⅴ类围岩超前支护".to_owned()),
        ("contract", "14JU-TPL-09".to_owned()),
        ("phase", "示意模板(待签审)".to_owned()),
        ("title1", "超前支护与钢拱架".to_owned()),
        ("title2", "立面纵剖及节点大样图".to_owned()),
        ("scaleLabel", "见 图".to_owned()),
        ("date", today_cn.to_owned()),
        ("drawingNo", "ZH-04".to_owned()),
        ("drawer", DEFAULT_DRAWER.to_owned()),
    ];
    let (mut spec, mut ents) = load_base_spec(tpl_dir, A3_SPEC_FILE, &defaults, fields, today_cn)?;

    let subtitle = format!(
        "Ⅳ/Ⅴ类围岩 · 净空 {:.1}×{:.1}m · {}@{}m · 喷砼 {:.0}mm · 超前 {}根 L={:.1}m(外插{:.0}°) · 示意模板(待签审)",
        span_mm / 1000.0,
        h_tot / 1000.0,
        steel.label,
        arch_sp_m,
        shot_mm,
        pipe_count,
        pipe_len_m,
        pipe_dip_deg
    );
    push_title_header_f(&mut ents, f, "Ⅳ/Ⅴ类围岩超前支护与钢拱架布置图", &subtitle, Some(3));

    // ---- Left View: Elevation (立面图, arch+walls ONLY — ZERO bottom-slab shotcrete!) ----
    let cx = 7450.0;
    let by = 9950.0;
    let sy = by + wall_h_mm;
    let net_pts = arch_poly(cx, by, sy, r_in, 100);
    let shot_ring = arch_open_ring_poly(cx, by, sy, r_in, r_out, 100);
    let exc_open = arch_open_path(cx, by, sy, r_out, 100);
    ents.push(hatch_pattern(&shot_ring, None, "ANSI31", 5.0, 45.0, "喷射混凝土", 3));
    ents.push(poly(&exc_open, false, "喷射混凝土", Some(3), None));
    ents.push(poly(&net_pts, true, "结构线-已开挖", Some(7), None));
    // Floor rock line & 10mm steel base plates under both arch feet (matching S44-01-18_x)
    ents.push(line(cx - r_out - 450.0, by, cx + r_out + 450.0, by, "围岩", Some(8), None));
    for sgn in [-1.0_f64, 1.0_f64] {
        let px_foot = if sgn < 0.0 { cx - r_in - shot_mm * 0.85 } else { cx + r_in + shot_mm * 0.1 };
        ents.push(rect(px_foot, by - 45.0, shot_mm * 0.75, 45.0, "锚杆支护", Some(1), None));
    }
    // Steel arch center rib line (open U-arch, red)
    let steel_pts = arch_open_path(cx, by, sy, r_in + shot_mm * 0.48, 80);
    ents.push(poly(&steel_pts, false, "锚杆支护", Some(1), None));
    ents.push(line(cx, by - 400.0, cx, sy + r_out + 1200.0, "中心线", Some(6), Some("CENTER_14JU")));

    // 124° pipe-shed / forepole umbrella circles around crown
    let ang_lo = 28.0_f64;
    let ang_hi = 152.0_f64;
    for i in 0..pipe_count {
        let deg = ang_lo + (ang_hi - ang_lo) * (i as f64) / ((pipe_count - 1).max(1) as f64);
        let rad = deg * PI / 180.0;
        let px = cx + (r_out + 165.0) * rad.cos();
        let py = sy + (r_out + 165.0) * rad.sin();
        ents.push(circle(px, py, 105.0, "结构线-未开挖", Some(4)));
    }
    ents.push(arc(cx, sy, r_out + 620.0, ang_lo, ang_hi, "标注", 5));
    ents.push(text_f(f, cx, sy + r_out + 930.0, &format!("124° · {pipe_count}根超前管"), 1.75, "MC", "标注", 5));

    // 45° lock-foot anchor bolts at springline & foot (left & right; strictly inside inner frame even at max span!)
    let lock_dx = ((cx - (r_in + shot_mm * 0.48)) - 2200.0).clamp(450.0, 950.0);
    for yb_lock in [sy - 150.0, by + 250.0] {
        for sgn in [-1.0_f64, 1.0_f64] {
            let x0 = cx + sgn * (r_in + shot_mm * 0.48);
            let x1 = x0 + sgn * lock_dx;
            let y1 = yb_lock - lock_dx;
            ents.push(line(x0, yb_lock, x1, y1, "锚杆支护", Some(30), None));
            ents.push(circle(x1, y1, 75.0, "锚杆支护", Some(30)));
        }
    }
    ents.push(dim_x(cx - r_out, by, cx + r_out, by, -920.0));
    ents.push(dim_y(cx + r_out, by, cx + r_out, sy + r_out, 1180.0));
    push_shelf_leader_f(&mut ents, f, [cx - r_out - 130.0, sy + r_out * 0.72], [cx - r_out - 850.0, sy + r_out + 1650.0], 2650.0, &format!("超前管棚 {pipe_count}根"), Some(&format!("L={pipe_len_m:.1}m 外插{pipe_dip_deg:.0}°")));
    push_shelf_leader_f(&mut ents, f, [cx - r_out - 620.0, sy - 760.0], [cx - r_out - 920.0, by + 1750.0], 2200.0, "锁脚锚杆 45°", Some("4Φ25/榀 L=3.5m"));
    push_section_caption_f(&mut ents, f, cx, by - 1950.0, "超前支护与钢拱架立面图", Some("拱墙喷砼，底板不喷(设钢垫板)"), 2600.0);

    // ---- Middle View: Longitudinal profile (纵剖图, pitch ticks + shaded forepole bands!) ----
    let lx0 = 14350.0;
    let ly0 = by;
    let lw = 6800.0;
    let lh = h_tot;
    ents.push(rect(lx0, ly0, lw, lh, "喷射混凝土", Some(3), None));
    let n_ribs = ((lw / (arch_sp_m * 1000.0)).floor() as usize).clamp(4, 14);
    let dx_rib = lw / (n_ribs as f64);
    for i in 0..=n_ribs {
        let rx = lx0 + (i as f64) * dx_rib;
        ents.push(line(rx, ly0, rx, ly0 + lh, "锚杆支护", Some(1), None));
        // Bottom spacing tick matching S44-01-18_x `0.75|0.75|...`
        ents.push(line(rx, ly0 - 380.0, rx, ly0, "标注", Some(5), None));
    }
    ents.push(line(lx0, ly0 - 260.0, lx0 + lw, ly0 - 260.0, "标注", Some(5), None));
    for j in 1..7 {
        let ty = ly0 + lh * (j as f64) / 7.0;
        ents.push(line(lx0, ty, lx0 + lw, ty, "围岩", Some(8), None));
    }
    // Two overlapping angled forepole umbrella bands on crown + 3.0m ring span indicator
    let dy_dip = (lw * 0.48) * (pipe_dip_deg * PI / 180.0).tan();
    for x_start in [lx0 + 250.0, lx0 + lw * 0.42] {
        ents.push(line(x_start, ly0 + lh, x_start + lw * 0.48, ly0 + lh + dy_dip, "结构线-未开挖", Some(4), None));
        ents.push(line(x_start, ly0 + lh + 160.0, x_start + lw * 0.48, ly0 + lh + dy_dip + 160.0, "结构线-未开挖", Some(4), None));
    }
    // Top 3.0m ring spacing bracket
    ents.push(line(lx0 + 250.0, ly0 + lh + dy_dip + 300.0, lx0 + lw * 0.42, ly0 + lh + dy_dip + 300.0, "标注", Some(5), None));
    push_rock_face_ticks(&mut ents, [lx0, ly0], [lx0 + lw, ly0], 260.0, 950.0, -1.0);
    ents.push(text_f(f, lx0 + lw * 0.52, ly0 + lh + dy_dip + 560.0, &format!("外插角 {pipe_dip_deg:.0}° · 环距3.0m 搭接≥1.0m"), 1.65, "MC", "结构线-未开挖", 4));
    ents.push(text_f(f, lx0 + lw * 0.5, ly0 - 580.0, &format!("{} @ {:.2}m（纵向Φ25连接筋）", steel.label, arch_sp_m), 1.65, "MC", "锚杆支护", 1));
    ents.push(dim_y(lx0, ly0, lx0, ly0 + lh, -650.0));
    push_section_caption_f(&mut ents, f, lx0 + lw * 0.5, by - 1950.0, "超前支护与钢拱架纵剖图", None, 2700.0);

    // ---- Right Column: 3 REAL SANITIZED S44-01-18_x DESIGN-INSTITUTE BLOCKS (`INSERT`!) ----
    let (blk_lock, w_lock, h_lock) = load_gold_block(tpl_dir, "s44_lock_foot_detail")?;
    let (blk_conn, w_conn, h_conn) = load_gold_block(tpl_dir, "s44_conn_plate_detail")?;
    let (blk_tie, w_tie, h_tie) = load_gold_block(tpl_dir, "s44_tie_bar_detail")?;
    spec["blocks"] = json!([blk_lock, blk_conn, blk_tie]);

    // Insert 1: 锁脚锚杆与钢支撑连接大样 (real U-bent rod + rounded-fillet I18!)
    let s1 = (3800.0 / w_lock).min(2300.0 / h_lock);
    let x1_ins = 22150.0;
    let y1_ins = 14800.0;
    ents.push(json!({"type": "insert", "block": "s44_lock_foot_detail", "at": [r2(x1_ins), r2(y1_ins)], "scale": r3(s1), "rotation_deg": 0, "layer": "锚杆支护"}));
    push_section_caption_f(&mut ents, f, x1_ins + w_lock * s1 * 0.5, y1_ins - 420.0, "锁脚锚杆连接大样(真块)", Some("双面焊 · S44原图提取"), 1950.0);

    // Insert 2: I18 工字钢及纵向连接筋大样 (real rounded-fillet I-beam + welded tie bar!)
    let s2 = (2800.0 / w_tie).min(2500.0 / h_tie);
    let x2_ins = 27200.0;
    let y2_ins = 14650.0;
    ents.push(json!({"type": "insert", "block": "s44_tie_bar_detail", "at": [r2(x2_ins), r2(y2_ins)], "scale": r3(s2), "rotation_deg": 0, "layer": "锚杆支护"}));
    push_section_caption_f(&mut ents, f, x2_ins + w_tie * s2 * 0.5, y2_ins - 280.0, &format!("{}与纵向连接筋(真块)", steel.label), Some("参数参考S44原型"), 1750.0);

    // Insert 3: 14mm厚连接钢板与 M24 螺栓节点大样 (real 4-bolt flange plate + splice!)
    let s3 = (4500.0 / w_conn).min(2200.0 / h_conn);
    let x3_ins = 24000.0;
    let y3_ins = 11250.0;
    ents.push(json!({"type": "insert", "block": "s44_conn_plate_detail", "at": [r2(x3_ins), r2(y3_ins)], "scale": r3(s3), "rotation_deg": 0, "layer": "锚杆支护"}));
    push_section_caption_f(&mut ents, f, x3_ins + w_conn * s3 * 0.5, y3_ins - 400.0, "14mm连接钢板节点大样(真块)", Some("4×M24螺栓 · S44原图提取"), 2300.0);

    // Detail 4: 超前注浆钢管大样 (shifted cleanly to bottom-right slot above legend/notes)
    let d3x = 23650.0;
    let d3y = 8250.0;
    let pl = 6300.0;
    let ph = 380.0;
    ents.push(poly(
        &[[d3x, d3y - ph * 0.5], [d3x + pl - 580.0, d3y - ph * 0.5], [d3x + pl, d3y], [d3x + pl - 580.0, d3y + ph * 0.5], [d3x, d3y + ph * 0.5]],
        true,
        "结构线-未开挖",
        Some(4),
        None,
    ));
    for k in 0..6 {
        let hx = d3x + 1950.0 + (k as f64) * 620.0;
        let hy = d3y + if k % 2 == 0 { ph * 0.2 } else { -ph * 0.2 };
        ents.push(circle(hx, hy, 54.0, "锚杆支护", Some(1)));
    }
    ents.push(line(d3x, d3y - 460.0, d3x, d3y + 220.0, "标注", Some(5), None));
    ents.push(line(d3x + 1350.0, d3y - 460.0, d3x + 1350.0, d3y + 300.0, "标注", Some(5), None));
    ents.push(line(d3x, d3y - 380.0, d3x + 1350.0, d3y - 380.0, "标注", Some(5), None));
    ents.push(text_f(f, d3x + 675.0, d3y - 590.0, "止浆段≥500mm", 1.45, "MC", "标注", 5));
    ents.push(text_f(f, d3x + 3850.0, d3y + 470.0, "Φ6~8 出浆孔 @150~200", 1.45, "MC", "文字说明", 7));
    ents.push(text_f(f, d3x + pl - 220.0, d3y - 490.0, "锥头", 1.45, "MC", "文字说明", 7));
    push_section_caption_f(&mut ents, f, d3x + pl * 0.5, d3y - 1080.0, "超前注浆钢管大样", None, 2100.0);

    // ---- Bottom-left: Exact arch+wall-only BOQ table (NO floor-slab shotcrete!) ----
    let net_m2 = (wall_h_mm * span_mm + 0.5 * PI * r_in * r_in) / 1e6;
    let shot_m3_analytic = (2.0 * wall_h_mm * shot_mm + 0.5 * PI * (r_out * r_out - r_in * r_in)) / 1e6;
    let shot_m3_poly = polygon_area_mm2(&shot_ring) / 1e6;
    let shot_err_pct = if shot_m3_analytic > 1e-6 {
        ((shot_m3_poly - shot_m3_analytic).abs() / shot_m3_analytic) * 100.0
    } else {
        0.0
    };
    let shot_m3 = shot_m3_analytic;
    let exc_m2 = net_m2 + shot_m3;
    let steel_arc_m = (wall_h_mm * 2.0 + PI * (r_in + shot_mm * 0.48)) / 1000.0;
    let steel_kg_m = (1.0 / arch_sp_m) * steel_arc_m * steel.kg_per_m;
    let tie_bar_kg_m = (12.0 / arch_sp_m) * 0.95 * 3.85; // 12 tie bars Φ25 (3.85 kg/m)
    let pipe_m_per_m = (pipe_count as f64) * pipe_len_m / 3.0; // ring pitch 3.0m

    let bx0 = 2450.0;
    ents.push(text_f(f, bx0 + 5500.0, 6750.0, "超前支护与钢拱架工程量表（每延米）", 2.55, "MC", "表格", 7));
    ents.push(json!({
        "type": "table",
        "at": [bx0, 6300.0],
        "cells": [
            ["项目名称", "计算公式 / 设计参数", "每延米量"],
            ["喷射混凝土 C25", format!("厚 {:.0}mm (净{net_m2:.2}/开挖{exc_m2:.2}m²)", shot_mm), format!("{shot_m3:.2} m³/m")],
            ["钢拱架支撑", format!("1/{arch_sp_m:.2}×{steel_arc_m:.2}m×{:.2}kg/m ({})", steel.kg_per_m, steel.label), format!("{steel_kg_m:.2} kg/m")],
            ["纵向连接筋", format!("12根/榀×Φ25 ({arch_sp_m:.2}m 排距)"), format!("{tie_bar_kg_m:.2} kg/m")],
            ["超前管棚/小导管", format!("{pipe_count}根 L={pipe_len_m:.1}m @环距3m 外插{pipe_dip_deg:.0}°"), format!("{pipe_m_per_m:.2} m/m")],
            ["连接钢板/螺栓", "240×200×14mm + 4×M24", "按实计"]
        ],
        "row_height": 620,
        "column_widths": [2800, 5600, 2600],
        "layer": "表格",
        "color": 7
    }));

    // ---- Bottom-center: Shared Bureau 14 Legend v2 + Notes ----
    push_legend_v2(
        &mut ents,
        f,
        14250.0,
        4350.0,
        8950.0,
        &[
            (LegendKind::Shotcrete, format!("C25 喷射混凝土 ({:.0}mm)", shot_mm)),
            (LegendKind::SteelArch, format!("{} 工字钢拱架 (@{arch_sp_m:.2}m)", steel.label)),
            (LegendKind::Line("结构线-未开挖", 4, Some("DASHED_14JU")), "超前管棚/注浆小导管".to_owned()),
            (LegendKind::Bolt, "锁脚锚杆 (45° 双面焊)".to_owned()),
            (LegendKind::RockFace, "开挖轮廓/岩面线".to_owned()),
        ],
    );
    push_notes_f(
        &mut ents,
        f,
        14250.0,
        3480.0,
        &[
            "1. 遵循“管超前、严注浆、短开挖、强支护、快封闭”原则。".to_owned(),
            "2. 钢拱架接头钢板双面满焊，锁脚锚杆与钢架可靠焊牢。".to_owned(),
            "3. 本图为参数化示意模板，钢材/注浆参数须回链设计并待签审。".to_owned(),
        ],
        1.75,
        4.6,
    );

    spec["entities"] = Value::Array(ents);
    let mut metrics = BTreeMap::new();
    metrics.insert("steel_model".into(), json!(steel.label));
    metrics.insert("steel_kg_per_m".into(), json!(r2(steel_kg_m)));
    metrics.insert("shotcrete_m3_per_m".into(), json!(r2(shot_m3)));
    metrics.insert("shotcrete_area_err_pct".into(), json!(r3(shot_err_pct)));
    metrics.insert("blocks_inserted".into(), json!(3));
    metrics.insert("pipe_m_per_m".into(), json!(r2(pipe_m_per_m)));
    metrics.insert("arch_spacing_m".into(), json!(r2(arch_sp_m)));
    metrics.insert("exc_m2".into(), json!(r2(exc_m2)));
    Ok((spec, ParamSummary { metrics }))
}

/// 2. 竖井导井扩挖爆破设计图 (1:1 mm true scale on A2 1:100, aligned with `10-24`).
pub(crate) fn build_vertical_shaft_blast(
    tpl_dir: &Path,
    fields: &BTreeMap<String, String>,
    p: &RenderParams,
    today_cn: &str,
) -> Result<(Value, ParamSummary), String> {
    let dia_mm = check_range("井筒净径 span_mm", p.span_mm.unwrap_or(11200.0), 4000.0, 14000.0)?;
    let pilot_dia_m = check_range("中心导井直径 pilot_dia_m", p.pilot_dia_m.unwrap_or(2.5), 1.2, 4.5)?;
    let advance_m = check_range("预期进尺 advance_m", p.advance_m.unwrap_or(2.5), 1.0, 4.0)?;
    let perim_sp_mm = check_range("周边孔距 perim_spacing_mm", p.perim_spacing_mm.unwrap_or(600.0), 400.0, 900.0)?;
    let f = PaperFrame::A2;

    let defaults = vec![
        ("project", "水利水电工程基线打样".to_owned()),
        ("subproject", "竖井/闸门井扩挖施工".to_owned()),
        ("contract", "14JU-TPL-19".to_owned()),
        ("phase", "示意模板(待签审)".to_owned()),
        ("title1", "竖井导井扩挖".to_owned()),
        ("title2", "开挖爆破设计图".to_owned()),
        ("scaleLabel", "1:100".to_owned()),
        ("date", today_cn.to_owned()),
        ("drawingNo", "SJ-BP".to_owned()),
        ("drawer", DEFAULT_DRAWER.to_owned()),
    ];
    let (mut spec, mut ents) = load_base_spec(tpl_dir, A2_SPEC_FILE, &defaults, fields, today_cn)?;

    let r_true = dia_mm * 0.5;
    let exc_area_m2 = PI * (r_true / 1000.0).powi(2);
    let pilot_area_m2 = PI * (pilot_dia_m * 0.5).powi(2);
    let net_blast_m2 = (exc_area_m2 - pilot_area_m2).max(0.1);
    let r_pilot_true = pilot_dia_m * 500.0;
    if r_pilot_true >= r_true - 900.0 {
        return Err("导井直径过大，须小于井筒净径至少 1.8m".to_owned());
    }

    push_title_header_f(
        &mut ents,
        f,
        "竖井导井扩挖爆破设计图",
        &format!("净径 {:.1}m · 导井 Φ{:.1}m · 预期进尺 {:.1}m · 1:100 (真比例原生标注) · 示意模板(待签审)", dia_mm / 1000.0, pilot_dia_m, advance_m),
        Some(5),
    );

    // 1:1 mm true-scale placement on A2 1:100 left zone (fits Φ4m..Φ14m with zero scaling!)
    let cx = 14800.0;
    let cy = 21200.0;

    let delays: [(&str, &str, f64, bool); 5] = [
        ("MS1", "50ms", 0.22, false),
        ("MS3", "100ms", 0.42, false),
        ("MS5", "150ms", 0.62, false),
        ("MS7", "200ms", 0.81, false),
        ("MS9", "250ms", 1.00, true),
    ];
    let main_depth_cm = ((advance_m * 100.0 / 0.80) / 10.0).round() * 10.0;
    let inner_depth_cm = main_depth_cm + 20.0;
    let stem_cm = 80.0;
    let inner_chg_cm = (inner_depth_cm - stem_cm).max(40.0);
    let main_chg_cm = (main_depth_cm - stem_cm).max(40.0);
    let inner_single = r2((inner_chg_cm / 100.0) * 0.80);
    let main_single = r2((main_chg_cm / 100.0) * 0.80);
    let perim_single = r2((main_chg_cm / 100.0) * 0.25);

    struct ShaftRow {
        grp: &'static str,
        delay: &'static str,
        time_ms: &'static str,
        depth_cm: f64,
        spacing_cm: f64,
        burden_cm: f64,
        count: u32,
        cart_mm: u32,
        chg_cm: f64,
        single_kg: f64,
        line_d: Option<f64>,
    }
    let mut rows = Vec::new();
    let mut prev_r_true = r_pilot_true;
    let align_target_degs = [64.0_f64, 52.0, 40.0, 28.0, 16.0];
    let leader_degs = [132.0_f64, 146.0, 160.0, 198.0, 214.0];
    let leader_ys = [cy + 4600.0, cy + 3100.0, cy + 1650.0, cy - 2350.0, cy - 3850.0];
    for (idx, (ms, tms, frac, is_perim)) in delays.iter().enumerate() {
        let rr_true = r_pilot_true + (r_true - r_pilot_true) * frac;
        let circum_mm = 2.0 * PI * rr_true;
        let sp_target = if *is_perim { perim_sp_mm } else { 700.0 + (idx as f64) * 100.0 };
        let count = ((circum_mm / sp_target).round() as u32).clamp(12, 80);
        let burden_cm = ((rr_true - prev_r_true) / 10.0).round();
        let sp_cm = (circum_mm / (count as f64) / 10.0).round();

        ents.push(circle(cx, cy, rr_true, if *is_perim { "结构线-已开挖" } else { "锚杆支护" }, Some(if *is_perim { 7 } else { 1 })));
        let step_a = 2.0 * PI / (count as f64);
        for k in 0..count {
            let a = (k as f64) * step_a;
            push_solid_dot(&mut ents, cx + rr_true * a.cos(), cy + rr_true * a.sin(), 110.0, "锚杆支护", if *is_perim { 7 } else { 1 });
        }
        // Native horizontal-axis ring-burden linear DIMENSION (left side, matching `10-24`!)
        if rr_true > prev_r_true + 180.0 {
            ents.push(dim_x(cx - rr_true, cy, cx - prev_r_true, cy, -520.0));
        }
        // Native upper-right arc hole-spacing aligned DIMENSION between two adjacent dots!
        let k_al = ((align_target_degs[idx].to_radians()) / step_a).round() as u32;
        let a0 = (k_al as f64) * step_a;
        let a1 = ((k_al + 1) as f64) * step_a;
        let p0 = [cx + rr_true * a0.cos(), cy + rr_true * a0.sin()];
        let p1 = [cx + rr_true * a1.cos(), cy + rr_true * a1.sin()];
        ents.push(dim_aligned(p0, p1, -(r_true - rr_true + 920.0)));
        prev_r_true = rr_true;

        // Clean non-overlapping left-side MS leader stack (clear of horizontal burden dims at cy-520)
        let k_mid = ((leader_degs[idx].to_radians()) / step_a).floor();
        let snap_a = (k_mid + 0.5) * step_a;
        let tx_ring = cx + rr_true * snap_a.cos();
        let ty_ring = cy + rr_true * snap_a.sin();
        let y_lbl = leader_ys[idx];
        let x_shelf = cx - r_true - 2550.0;
        ents.push(circle(tx_ring, ty_ring, 75.0, "标注", Some(5)));
        ents.push(poly(&[[tx_ring, ty_ring], [x_shelf + 450.0, y_lbl], [x_shelf - 1250.0, y_lbl]], false, "引线", Some(5), None));
        ents.push(text_f(f, x_shelf - 1200.0, y_lbl + 270.0, ms, 2.3, "ML", "标注", 7));
        rows.push(ShaftRow {
            grp: if *is_perim { "周边孔" } else { "主爆孔" },
            delay: ms,
            time_ms: tms,
            depth_cm: if idx <= 1 { inner_depth_cm } else { main_depth_cm },
            spacing_cm: sp_cm,
            burden_cm,
            count,
            cart_mm: if *is_perim { 25 } else { 32 },
            chg_cm: if idx <= 1 { inner_chg_cm } else { main_chg_cm },
            single_kg: if *is_perim { perim_single } else if idx <= 1 { inner_single } else { main_single },
            line_d: if *is_perim { Some(0.25) } else { None },
        });
    }
    // Central pilot raise bore (导井) + native diameter DIMENSION
    ents.push(circle(cx, cy, r_pilot_true, "结构线-已开挖", Some(7)));
    ents.push(line(cx - r_true - 500.0, cy, cx + r_true + 500.0, cy, "中心线", Some(6), Some("CENTER_14JU")));
    ents.push(line(cx, cy - r_true - 500.0, cx, cy + r_true + 500.0, "中心线", Some(6), Some("CENTER_14JU")));
    ents.push(text_f(f, cx, cy + 480.0, "导井", 2.8, "MC", "文字说明", 7));
    let pd_ang = (-45.0_f64).to_radians();
    ents.push(dim_diameter(
        [cx, cy],
        [cx + r_pilot_true * pd_ang.cos(), cy + r_pilot_true * pd_ang.sin()],
        0.0,
    ));
    // Overall native diameter linear DIMENSION (1:1 mm)
    ents.push(dim_x(cx - r_true, cy, cx + r_true, cy, -(r_true + 1900.0)));
    push_section_caption_f(&mut ents, f, cx, cy - r_true - 3450.0, "竖井导井扩挖炮孔布置图 (1:100)", Some("环距/孔距/井径均为真比例原生标注(mm)"), 5400.0);

    // ---- Right top: 2-tier 14-col `竖井扩挖爆破设计参数` ----
    let total_holes: u32 = rows.iter().map(|r| r.count).sum();
    let mut total_charge_kg = 0.0_f64;
    let mut max_delay_label = "";
    let mut max_delay_kg = 0.0_f64;
    for r in &rows {
        let dq = r2((r.count as f64) * r.single_kg);
        total_charge_kg += dq;
        if dq > max_delay_kg {
            max_delay_kg = dq;
            max_delay_label = r.delay;
        }
    }
    let blast_vol = net_blast_m2 * advance_m;
    let pf = total_charge_kg / blast_vol;
    let eff = ((advance_m * 100.0 / main_depth_cm) * 100.0).clamp(0.0, 100.0);

    let tx0 = 25800.0;
    let cw: [f64; 14] = [2350.0, 1800.0, 2000.0, 1800.0, 1800.0, 1800.0, 2300.0, 1800.0, 1850.0, 2400.0, 2350.0, 2400.0, 2550.0, 2550.0];
    let tw: f64 = cw.iter().sum();
    let mut cx_a = [0.0_f64; 15];
    cx_a[0] = tx0;
    for i in 0..14 {
        cx_a[i + 1] = cx_a[i] + cw[i];
    }
    let ty_top = 31000.0;
    let hg = 1200.0;
    let hs = 1800.0;
    let hr = 1220.0;
    let ty_bot = ty_top - hg - hs - ((rows.len() + 1) as f64) * hr;
    push_section_caption_f(&mut ents, f, tx0 + tw * 0.5, 32600.0, "竖井扩挖爆破设计参数", None, 6200.0);
    ents.push(rect(tx0, ty_bot, tw, ty_top - ty_bot, "表格", Some(7), None));
    for i in 1..14 {
        let ys = if i == 1 || i == 3 || i == 8 { ty_top } else { ty_top - hg };
        ents.push(line(cx_a[i], ys, cx_a[i], ty_bot, "表格", Some(7), None));
    }
    ents.push(line(cx_a[1], ty_top - hg, cx_a[14], ty_top - hg, "表格", Some(7), None));
    ents.push(line(tx0, ty_top - hg - hs, cx_a[14], ty_top - hg - hs, "表格", Some(7), None));
    ents.push(text_f(f, (cx_a[0] + cx_a[1]) * 0.5, ty_top - (hg + hs) * 0.5, "炮孔名称", 2.35, "MC", "表格", 7));
    ents.push(text_f(f, (cx_a[1] + cx_a[3]) * 0.5, ty_top - hg * 0.5, "起爆时序", 2.5, "MC", "表格", 7));
    ents.push(text_f(f, (cx_a[3] + cx_a[8]) * 0.5, ty_top - hg * 0.5, "钻 孔 参 数", 2.6, "MC", "表格", 7));
    ents.push(text_f(f, (cx_a[8] + cx_a[14]) * 0.5, ty_top - hg * 0.5, "装 药 参 数", 2.6, "MC", "表格", 7));
    let sub = [
        ("顺序", ""), ("时间", "(ms)"), ("孔径", "(mm)"), ("孔深", "(cm)"), ("孔距", "(cm)"), ("抵抗线", "(cm)"), ("孔数", "(个)"),
        ("药径", "(mm)"), ("装药长", "(cm)"), ("堵塞长", "(cm)"), ("单孔药量", "(kg)"), ("线密度", "(kg/m)"), ("段药量", "(kg)"),
    ];
    for (k, (l1, l2)) in sub.iter().enumerate() {
        let mxx = (cx_a[k + 1] + cx_a[k + 2]) * 0.5;
        let myy = ty_top - hg - hs * 0.5;
        ents.push(text_f(f, mxx, myy + 280.0, l1, 2.1, "MC", "表格", 7));
        if !l2.is_empty() {
            ents.push(text_f(f, mxx, myy - 310.0, l2, 1.85, "MC", "表格", 8));
        }
    }
    for (ri, r) in rows.iter().enumerate() {
        let y_hi = ty_top - hg - hs - (ri as f64) * hr;
        let y_lo = y_hi - hr;
        let same_next = ri + 1 < rows.len() && rows[ri + 1].grp == r.grp;
        ents.push(line(if same_next { cx_a[1] } else { cx_a[0] }, y_lo, cx_a[14], y_lo, "表格", Some(7), None));
        let dq = r2((r.count as f64) * r.single_kg);
        let vals = [
            r.delay.to_owned(),
            r.time_ms.to_owned(),
            "42".to_owned(),
            format!("{:.0}", r.depth_cm),
            format!("{:.0}", r.spacing_cm),
            format!("{:.0}", r.burden_cm),
            r.count.to_string(),
            r.cart_mm.to_string(),
            format!("{:.0}", r.chg_cm),
            format!("{:.0}", stem_cm),
            format!("{:.2}", r.single_kg),
            r.line_d.map(|v| format!("{v:.2}")).unwrap_or_default(),
            format!("{dq:.2}"),
        ];
        for (ci, v) in vals.iter().enumerate() {
            if !v.is_empty() {
                ents.push(text_f(f, (cx_a[ci + 1] + cx_a[ci + 2]) * 0.5, (y_hi + y_lo) * 0.5, v, 2.15, "MC", "表格", 7));
            }
        }
    }
    ents.push(text_f(f, (cx_a[0] + cx_a[1]) * 0.5, ty_top - hg - hs - 2.0 * hr, "主爆孔", 2.3, "MC", "表格", 7));
    ents.push(text_f(f, (cx_a[0] + cx_a[1]) * 0.5, ty_top - hg - hs - 4.5 * hr, "周边孔", 2.3, "MC", "表格", 7));
    ents.push(line(tx0, ty_bot + hr, cx_a[14], ty_bot + hr, "表格", Some(7), None));
    ents.push(text_f(f, (cx_a[0] + cx_a[1]) * 0.5, ty_bot + hr * 0.5, "合 计", 2.3, "MC", "表格", 7));
    ents.push(text_f(f, (cx_a[7] + cx_a[8]) * 0.5, ty_bot + hr * 0.5, &total_holes.to_string(), 2.25, "MC", "表格", 7));
    ents.push(text_f(f, (cx_a[13] + cx_a[14]) * 0.5, ty_bot + hr * 0.5, &format!("{total_charge_kg:.2}"), 2.25, "MC", "表格", 7));

    // ---- Right bottom: `爆破设计主要技术参数` ----
    let mt_x = 27600.0;
    let mt_y = 15800.0;
    let mt_cw: [f64; 7] = [4100.0, 3500.0, 3900.0, 3900.0, 4200.0, 3100.0, 3400.0];
    let mt_w: f64 = mt_cw.iter().sum();
    push_section_caption_f(&mut ents, f, mt_x + mt_w * 0.5, mt_y + 1500.0, "爆破设计主要技术参数", None, 5600.0);
    ents.push(json!({
        "type": "table",
        "at": [mt_x, mt_y],
        "cells": [
            ["扩挖断面(m²)", "钻孔总数(个)", "爆破方量(m³)", "总装药量(kg)", "炸药单耗(kg/m³)", "爆破效率", "预期进尺(m)"],
            [
                format!("{net_blast_m2:.3}"),
                total_holes.to_string(),
                format!("{blast_vol:.2}"),
                format!("{total_charge_kg:.2}"),
                format!("{pf:.3}"),
                format!("{eff:.0}%"),
                format!("{advance_m:.1}")
            ]
        ],
        "row_height": 1350,
        "column_widths": mt_cw,
        "layer": "表格",
        "color": 7
    }));

    let mut shaft_notes = vec![
        "1. 反井导井扩挖方案，起爆顺序由导井向外逐圈扩爆；图中标注单位为 mm，参数表为 cm。".to_owned(),
        format!("2. 周边孔间隔装药(0.25kg/m)；最大单段：{max_delay_label} {max_delay_kg:.2}kg。"),
    ];
    if max_delay_kg > 30.0 {
        shaft_notes.push("   提示：单段药量偏大，须按质点振速控制，必要时分半圈起爆。".to_owned());
    }
    shaft_notes.push("3. 采用数码电子雷管分段起爆（每圈 50ms 递增）。".to_owned());
    shaft_notes.push("4. 【重要】示意模板，须经爆破工程师验算签审后执行。".to_owned());
    push_notes_f(&mut ents, f, 26000.0, 9600.0, &shaft_notes, 2.2, 6.2);

    spec["entities"] = Value::Array(ents);
    let mut metrics = BTreeMap::new();
    metrics.insert("net_blast_m2".into(), json!(r3(net_blast_m2)));
    metrics.insert("total_holes".into(), json!(total_holes));
    metrics.insert("blast_vol_m3".into(), json!(r2(blast_vol)));
    metrics.insert("total_charge_kg".into(), json!(r2(total_charge_kg)));
    metrics.insert("powder_factor_kg_m3".into(), json!(r3(pf)));
    metrics.insert("max_delay_label".into(), json!(max_delay_label));
    metrics.insert("max_delay_kg".into(), json!(r2(max_delay_kg)));
    Ok((spec, ParamSummary { metrics }))
}

/// 3. 地下厂房深孔梯段爆破设计图 (1:1 mm true scale on A2 1:100, aligned with `11.1-20`).
pub(crate) fn build_cavern_bench_blast(
    tpl_dir: &Path,
    fields: &BTreeMap<String, String>,
    p: &RenderParams,
    today_cn: &str,
) -> Result<(Value, ParamSummary), String> {
    let span_mm = check_range("梯段宽度 span_mm", p.span_mm.unwrap_or(26500.0), 8000.0, 29000.0)?;
    let span_m = span_mm / 1000.0;
    let bench_h_m = check_range("梯段高度 bench_h_m", p.bench_h_m.unwrap_or(6.5), 3.0, 12.0)?;
    let hole_sp_m = check_range("孔距 hole_sp_m", p.hole_sp_m.unwrap_or(2.5), 1.2, 4.0)?;
    let row_sp_m = check_range("排距 row_sp_m", p.row_sp_m.unwrap_or(2.5), 1.2, 4.0)?;
    let presplit_sp_m = check_range("预裂孔距 perim_spacing_mm", p.perim_spacing_mm.unwrap_or(800.0), 500.0, 1200.0)? / 1000.0;
    let f = PaperFrame::A2;

    let defaults = vec![
        ("project", "水利水电工程基线打样".to_owned()),
        ("subproject", "地下厂房梯段开挖".to_owned()),
        ("contract", "14JU-TPL-20".to_owned()),
        ("phase", "示意模板(待签审)".to_owned()),
        ("title1", "地下厂房深孔梯段".to_owned()),
        ("title2", "开挖爆破设计图".to_owned()),
        ("scaleLabel", "1:100".to_owned()),
        ("date", today_cn.to_owned()),
        ("drawingNo", "CF-BP".to_owned()),
        ("drawer", DEFAULT_DRAWER.to_owned()),
    ];
    let (mut spec, mut ents) = load_base_spec(tpl_dir, A2_SPEC_FILE, &defaults, fields, today_cn)?;

    let cols = ((span_m / hole_sp_m).floor() as u32).clamp(4, 16);
    let prod_holes = cols * 2;
    let buffer_holes = (cols / 2).max(3);
    let presplit_holes = ((span_m / presplit_sp_m).round() as u32).clamp(10, 48);
    let total_holes = prod_holes + buffer_holes + presplit_holes;

    let pre_h = bench_h_m * 2.0;
    let subdrill_m = 0.5;
    let main_depth = bench_h_m + subdrill_m;
    let stem_m = 2.0;
    let main_chg = (main_depth - stem_m).max(1.5);
    let pre_chg = (pre_h - 1.5).max(3.0);
    let pre_single = r2(pre_chg * 0.40);
    let main_single = r2(main_chg * 3.85);
    let buf_single = r2(main_chg * 1.96);
    let pre_tot = r2(presplit_holes as f64 * pre_single);
    let main_tot = r2(prod_holes as f64 * main_single);
    let buf_tot = r2(buffer_holes as f64 * buf_single);
    let grand_tot = r2(pre_tot + main_tot + buf_tot);
    let vol_m3 = r2(span_m * bench_h_m * (row_sp_m * 3.0));
    let pf = grand_tot / vol_m3.max(1.0);

    push_title_header_f(
        &mut ents,
        f,
        "地下厂房深孔梯段开挖爆破设计图",
        &format!("宽 {span_m:.1}m · 梯段高 {bench_h_m:.1}m · 孔距 {hole_sp_m:.1}m × 排距 {row_sp_m:.1}m · 1:100 (真比例原生标注) · 示意模板(待签审)"),
        Some(10),
    );

    let ex0 = 4800.0;
    let eh = bench_h_m * 1000.0;
    let ey0 = 32600.0 - eh;
    let ew = span_mm;
    let hole_sp_mm = hole_sp_m * 1000.0;
    let row_sp_mm = row_sp_m * 1000.0;
    let subdrill_mm = subdrill_m * 1000.0;
    let group_span_w = ((cols - 1) as f64) * hole_sp_mm;
    let start_hx = ex0 + (ew - group_span_w) * 0.5;

    ents.push(rect(ex0, ey0, ew, eh, "结构线-已开挖", Some(7), None));
    ents.push(line(ex0, ey0 - subdrill_mm, ex0, ey0 + eh + 500.0, "预裂线", Some(3), None));
    ents.push(line(ex0 + ew, ey0 - subdrill_mm, ex0 + ew, ey0 + eh + 500.0, "预裂线", Some(3), None));
    let mut hx_list = Vec::with_capacity(cols as usize);
    for c in 0..cols {
        let hx = start_hx + (c as f64) * hole_sp_mm;
        hx_list.push(hx);
        ents.push(line(hx, ey0 - subdrill_mm, hx, ey0 + eh, "锚杆支护", Some(1), None));
    }
    ents.push(dim_x(ex0, ey0, ex0 + ew, ey0, -1700.0));
    ents.push(dim_y(ex0, ey0, ex0, ey0 + eh, -1100.0));
    ents.push(dim_y(ex0 + ew, ey0 - subdrill_mm, ex0 + ew, ey0, 1050.0));
    if hx_list.len() >= 2 {
        ents.push(dim_x(hx_list[0], ey0 + eh, hx_list[1], ey0 + eh, 850.0));
    }
    push_section_caption_f(&mut ents, f, ex0 + ew * 0.5, 34950.0, "典型梯段爆破立面布置图 (1:100)", None, 6200.0);

    let px0 = ex0;
    let ph = (row_sp_mm * 3.0).min(12500.0);
    let r_step = if row_sp_mm * 3.0 <= 12500.0 { row_sp_mm } else { ph / 3.0 };
    let py_top = (ey0 - 4400.0).min(19800.0);
    let py0 = py_top - ph;
    ents.push(rect(px0, py0, ew, ph, "结构线-已开挖", Some(7), None));
    ents.push(text_f(f, px0 + ew * 0.5, py0 - 750.0, "临 空 面", 2.5, "MC", "文字说明", 7));
    let mut row_ys = [0.0_f64; 3];
    for r in 0..3 {
        let ry = py0 + r_step * (r as f64 + 0.5);
        row_ys[r] = ry;
        ents.push(line(px0, ry, px0 + ew, ry, "预裂线", Some(if r == 2 { 3 } else { 8 }), None));
        let n_here = if r == 2 { buffer_holes } else { cols };
        let row_span = ((n_here - 1) as f64) * (if r == 2 { ew / (n_here as f64) } else { hole_sp_mm });
        let sx = px0 + (ew - row_span) * 0.5;
        for c in 0..n_here {
            let hx = if r == 2 {
                px0 + ew * ((c as f64) + 0.5) / (n_here as f64)
            } else {
                sx + (c as f64) * hole_sp_mm
            };
            let col_aci = if r == 2 { 3 } else if r == 1 { 5 } else { 1 };
            push_solid_dot(&mut ents, hx, ry, 175.0, "标注", col_aci);
            let seq = (r as u32) * cols + c + 1;
            ents.push(text_f(f, hx, ry + 560.0, &seq.to_string(), 1.9, "MC", "标注", 5));
        }
    }
    ents.push(line(px0 + ew * 0.5, py0 - 250.0, px0 + ew * 0.5, row_ys[2], "预裂线", Some(3), None));
    ents.push(dim_x(px0, py0, px0 + ew, py0, -1950.0));
    if hx_list.len() >= 2 {
        ents.push(dim_x(hx_list[0], py_top, hx_list[1], py_top, 950.0));
    }
    ents.push(dim_y(px0, row_ys[0], px0, row_ys[1], -1100.0));
    ents.push(dim_y(px0, row_ys[1], px0, row_ys[2], -1100.0));
    push_section_caption_f(&mut ents, f, px0 + ew * 0.5, py_top + 2250.0, "典型梯段爆破平面布置图（起爆网路 · 1:100）", None, 7200.0);

    let rx0 = (ex0 + ew + 2600.0).max(33600.0);
    let rw = (56800.0 - rx0).max(20000.0);
    let details: [(&str, &str, &str, u32); 3] = [
        ("预裂爆破孔装药结构示意图", &format!("Φ32 间隔导爆索 {:.1}m", pre_chg), "堵塞 1.5m", 3),
        ("主炮孔装药结构示意图", &format!("Φ70 连续乳化装药 {:.1}m", main_chg), "堵塞 2.0m", 1),
        ("缓冲爆破孔装药结构示意图", &format!("Φ50 间隔/减弱装药 {:.1}m", main_chg), "堵塞 2.0m", 5),
    ];
    let det_w = (rw - 4400.0).clamp(13500.0, 17500.0);
    let stem_l = det_w * 0.25;
    for (i, (title, chg_lbl, stem_lbl, col)) in details.iter().enumerate() {
        let dy = 32400.0 - (i as f64) * 4300.0;
        let dx0 = rx0 + 400.0;
        let h_b = 580.0;
        ents.push(rect(dx0, dy - h_b * 0.5, det_w, h_b, "结构线-已开挖", Some(7), None));
        ents.push(hatch_pattern(
            &[[dx0, dy - h_b * 0.5], [dx0 + det_w - stem_l, dy - h_b * 0.5], [dx0 + det_w - stem_l, dy + h_b * 0.5], [dx0, dy + h_b * 0.5]],
            None,
            "ANSI37",
            10.0,
            0.0,
            "标注",
            *col,
        ));
        ents.push(line(dx0 + det_w - stem_l, dy - 650.0, dx0 + det_w - stem_l, dy + 650.0, "标注", Some(5), None));
        ents.push(line(dx0 + det_w, dy - h_b * 0.5, dx0 + det_w + 1350.0, dy - 380.0, "预裂线", Some(3), None));
        ents.push(text_f(f, dx0 + (det_w - stem_l) * 0.5, dy + 680.0, chg_lbl, 2.05, "MC", "文字说明", 7));
        ents.push(text_f(f, dx0 + det_w - stem_l * 0.5, dy + 680.0, stem_lbl, 2.05, "MC", "标注", 5));
        ents.push(text_f(f, dx0 + det_w + 1480.0, dy - 380.0, "数码雷管", 1.95, "ML", "预裂线", 3));
        push_section_caption_f(&mut ents, f, dx0 + det_w * 0.5, dy + 1780.0, title, Some("非按比例示意，段长以参数表为准"), 4500.0);
    }

    let t_scale = rw / 15100.0;
    let cw: Vec<f64> = [1750.0, 1650.0, 1150.0, 1450.0, 1350.0, 2150.0, 1600.0, 2100.0, 1900.0]
        .iter()
        .map(|w| r2(w * t_scale))
        .collect();
    ents.push(text_f(f, rx0 + rw * 0.5, 20200.0, "梯段爆破参数表", 3.2, "MC", "表格", 7));
    ents.push(json!({
        "type": "table",
        "at": [rx0, 19400.0],
        "cells": [
            ["炮孔名称", "梯段高(m)", "孔数", "孔径(mm)", "孔深(m)", "孔×排距(m)", "单孔(kg)", "总药量(kg)", "单耗(kg/m³)"],
            ["预裂孔", format!("{pre_h:.1}"), presplit_holes.to_string(), "90", format!("{pre_h:.1}"), format!("{presplit_sp_m:.2}/—"), format!("{pre_single:.2}"), format!("{pre_tot:.2}"), "—"],
            ["主爆孔", format!("{bench_h_m:.1}"), prod_holes.to_string(), "90", format!("{main_depth:.1}"), format!("{hole_sp_m:.1}×{row_sp_m:.1}"), format!("{main_single:.2}"), format!("{main_tot:.2}"), "—"],
            ["缓冲孔", format!("{bench_h_m:.1}"), buffer_holes.to_string(), "90", format!("{main_depth:.1}"), format!("{hole_sp_m:.1}/—"), format!("{buf_single:.2}"), format!("{buf_tot:.2}"), "—"],
            ["合 计", "—", total_holes.to_string(), "—", "—", "—", "—", format!("{grand_tot:.2}"), format!("{pf:.3}")]
        ],
        "row_height": 1080,
        "column_widths": cw,
        "layer": "表格",
        "color": 7
    }));
    let scw: Vec<f64> = [3800.0, 3200.0, 4050.0, 4050.0].iter().map(|w| r2(w * t_scale)).collect();
    ents.push(json!({
        "type": "table",
        "at": [rx0, 12800.0],
        "cells": [
            ["预估爆破方量(m³)", "钻孔总数(个)", "总装药量(kg)", "炸药单耗(kg/m³)"],
            [format!("{vol_m3:.1}"), total_holes.to_string(), format!("{grand_tot:.2}"), format!("{pf:.3}")]
        ],
        "row_height": 1080,
        "column_widths": scw,
        "layer": "表格",
        "color": 7
    }));
    push_notes_f(
        &mut ents,
        f,
        4800.0,
        5600.0,
        &[
            "1. 预裂孔优先起爆，主爆孔由临空面向内按编号微差起爆；立/平面均为 1:100 真比例原生标注(mm)。".to_owned(),
            "2. 采用数码电子雷管，实际药量以现场生产性试验确定。".to_owned(),
            "3. 【重要】示意模板，须经爆破工程师验算签审后执行。".to_owned(),
        ],
        2.25,
        6.2,
    );

    spec["entities"] = Value::Array(ents);
    let mut metrics = BTreeMap::new();
    metrics.insert("total_holes".into(), json!(total_holes));
    metrics.insert("blast_vol_m3".into(), json!(vol_m3));
    metrics.insert("total_charge_kg".into(), json!(grand_tot));
    metrics.insert("powder_factor_kg_m3".into(), json!(r3(pf)));
    metrics.insert("bench_h_m".into(), json!(bench_h_m));
    Ok((spec, ParamSummary { metrics }))
}

/// 4. 钢模台车衬砌浇筑段施工方法示意图 — SANITIZED `11.2-9` GOLD MASTER (1,791 real vector entities!).
pub(crate) fn build_concrete_lining_stage(
    tpl_dir: &Path,
    fields: &BTreeMap<String, String>,
    p: &RenderParams,
    today_cn: &str,
) -> Result<(Value, ParamSummary), String> {
    let span_mm = check_range("净跨 span_mm", p.span_mm.unwrap_or(5300.0), 3500.0, 12000.0)?;
    let wall_h_mm = check_range("直墙高 wall_h_mm", p.wall_h_mm.unwrap_or(2650.0), 1500.0, 6000.0)?;
    let lining_t_mm = check_range("二衬厚 lining_t_mm", p.lining_t_mm.unwrap_or(400.0), 250.0, 900.0)?;
    let seg_len_m = check_range("台车段长 seg_len_m", p.seg_len_m.unwrap_or(9.0), 6.0, 15.0)?;
    let tunnel_len_m = check_range("衬砌总长 tunnel_len_m", p.tunnel_len_m.unwrap_or(180.0), 18.0, 1500.0)?;

    let defaults = vec![
        ("project", "水利水电工程（金母版）".to_owned()),
        ("subproject", "平洞二次衬砌施工专项".to_owned()),
        ("contract", "14JU-GOLD-01".to_owned()),
        ("phase", "示意模板(待签审)".to_owned()),
        ("title1", "平洞混凝土钢模台车".to_owned()),
        ("title2", "浇筑段施工方法示意图".to_owned()),
        ("scaleLabel", "见 图".to_owned()),
        ("date", today_cn.to_owned()),
        ("drawingNo", "CQ-GM01".to_owned()),
        ("drawer", "CAD金母版".to_owned()),
    ];
    let (mut spec, mut ents) = load_gold_master(tpl_dir, "gold_lining_jumbo_11_2_9.json", &defaults, fields, today_cn)?;

    // Keep gold master note #2 and elevation length callout strictly consistent with `seg_len_m`.
    for e in &mut ents {
        if e.get("type").and_then(Value::as_str) != Some("text") {
            continue;
        }
        let val = e.get("value").and_then(Value::as_str).unwrap_or("");
        if val.contains("钢模台车有效长度") {
            e["value"] = Value::String(format!(
                "2、隧洞边顶拱混凝土采用简易钢模台车施工，钢模台车有效长度{seg_len_m:.1}m。"
            ));
        } else if val == "900(cm)" {
            let lbl = if (seg_len_m - 9.0).abs() > 0.05 {
                format!("{:.0}(cm)(示意)", seg_len_m * 100.0)
            } else {
                "900(cm)".to_owned()
            };
            e["value"] = Value::String(lbl);
        }
    }

    let r_in = span_mm * 0.5;
    let r_out = r_in + lining_t_mm;
    let h_tot = wall_h_mm + r_in;
    // Exact open arch+wall lining area (ZERO bottom-slab concrete!)
    let ring_area_m2 = ((2.0 * wall_h_mm * lining_t_mm + 0.5 * PI * (r_out * r_out - r_in * r_in)) / 1e6).max(0.5);
    let seg_vol_m3 = r2(ring_area_m2 * seg_len_m);
    let n_segs = (tunnel_len_m / seg_len_m).ceil() as u32;
    let total_vol_m3 = r2(ring_area_m2 * tunnel_len_m);

    // Compact dynamic BOQ table tucked cleanly into open white area above title block (`y=4200..6050`)
    ents.push(json!({
        "type": "table",
        "at": [19700.0, 6000.0],
        "cells": [
            ["参数 / 工程量", "设计计算值", "备注"],
            ["净空 / 二衬厚", format!("{:.1}×{:.1}m / {:.0}mm", span_mm / 1000.0, h_tot / 1000.0, lining_t_mm), "拱墙实算"],
            ["每延米 / 单仓", format!("{ring_area_m2:.2} m³/m / {seg_vol_m3:.1} m³"), format!("{seg_len_m:.1}m/仓")],
            ["总长 / 仓数 / 总方量", format!("{tunnel_len_m:.0}m · {n_segs}仓 · {total_vol_m3:.1}m³"), "11.2-9金母版"]
        ],
        "row_height": 420,
        "column_widths": [3650, 5000, 2450],
        "layer": "表格",
        "color": 7
    }));

    spec["entities"] = Value::Array(ents);
    let mut metrics = BTreeMap::new();
    metrics.insert("ring_area_m2".into(), json!(r2(ring_area_m2)));
    metrics.insert("seg_vol_m3".into(), json!(seg_vol_m3));
    metrics.insert("n_segs".into(), json!(n_segs));
    metrics.insert("total_vol_m3".into(), json!(total_vol_m3));
    metrics.insert("gold_master".into(), json!("11.2-9"));
    Ok((spec, ParamSummary { metrics }))
}

/// 5. 施工支洞堵头混凝土分块分层及浇筑程序示意图 — SANITIZED `9.2.3-5` GOLD MASTER!
pub(crate) fn build_plug_blocks(
    tpl_dir: &Path,
    fields: &BTreeMap<String, String>,
    p: &RenderParams,
    today_cn: &str,
) -> Result<(Value, ParamSummary), String> {
    let span_mm = check_range("支洞净宽 span_mm", p.span_mm.unwrap_or(7500.0), 4000.0, 11000.0)?;
    let wall_h_mm = check_range("支洞净高 wall_h_mm", p.wall_h_mm.unwrap_or(6700.0), 4000.0, 10000.0)?;
    let plug_len_m = check_range("堵头总长 plug_len_m", p.plug_len_m.unwrap_or(23.0), 6.0, 45.0)?;
    let blocks = p.plug_blocks.unwrap_or(2);
    if !(1..=5).contains(&blocks) {
        return Err(format!("分仓段数 plug_blocks 须在 1 ~ 5 范围内（收到 {blocks}）"));
    }
    let lifts = p.plug_lifts.unwrap_or(3);
    if !(2..=5).contains(&lifts) {
        return Err(format!("分层数 plug_lifts 须在 2 ~ 5 范围内（收到 {lifts}）"));
    }

    let defaults = vec![
        ("project", "水利水电工程（金母版）".to_owned()),
        ("subproject", "施工支洞封堵施工专项".to_owned()),
        ("contract", "14JU-GOLD-03".to_owned()),
        ("phase", "示意模板(待签审)".to_owned()),
        ("title1", "施工支洞堵头混凝土".to_owned()),
        ("title2", "分块分层及浇筑程序图".to_owned()),
        ("scaleLabel", "见 图".to_owned()),
        ("date", today_cn.to_owned()),
        ("drawingNo", "DT-GM01".to_owned()),
        ("drawer", "CAD金母版".to_owned()),
    ];
    let (mut spec, mut ents) = load_gold_master(tpl_dir, "gold_plug_blocks_9_2_3_5.json", &defaults, fields, today_cn)?;

    let r_arch = span_mm * 0.5;
    let h_wall = (wall_h_mm - r_arch).max(0.0);
    let sec_area_m2 = polygon_area_mm2(&arch_poly(0.0, 0.0, h_wall, r_arch, 80)) / 1e6;
    let total_vol_m3 = r2(sec_area_m2 * plug_len_m);
    let blk_len_m = r2(plug_len_m / (blocks as f64));

    ents.push(json!({
        "type": "table",
        "at": [20200.0, 5650.0],
        "cells": [
            ["堵头参数 / 工程量", "计算结果", "来源"],
            ["断面净空 / 面积", format!("{:.1}×{:.1}m ({sec_area_m2:.2}m²)", span_mm / 1000.0, wall_h_mm / 1000.0), "圆拱实算"],
            ["总长 / 分仓×分层 / 总方量", format!("{plug_len_m:.1}m · {blocks}仓({blk_len_m:.1}m)×{lifts}层 · {total_vol_m3:.1}m³"), "9.2.3-5金母版"]
        ],
        "row_height": 470,
        "column_widths": [3650, 4800, 2200],
        "layer": "表格",
        "color": 7
    }));

    spec["entities"] = Value::Array(ents);
    let mut metrics = BTreeMap::new();
    metrics.insert("plug_len_m".into(), json!(plug_len_m));
    metrics.insert("plug_blocks".into(), json!(blocks));
    metrics.insert("plug_lifts".into(), json!(lifts));
    metrics.insert("total_vol_m3".into(), json!(total_vol_m3));
    metrics.insert("gold_master".into(), json!("9.2.3-5"));
    Ok((spec, ParamSummary { metrics }))
}

/// 5b. 纯压式、循环式灌浆施工工艺流程图 (P&ID) — SANITIZED `15-3` GOLD MASTER (`921` real entities!).
pub(crate) fn build_grouting_pid(
    tpl_dir: &Path,
    fields: &BTreeMap<String, String>,
    today_cn: &str,
) -> Result<(Value, ParamSummary), String> {
    let defaults = vec![
        ("project", "水利水电工程（金母版）".to_owned()),
        ("subproject", "地下洞室灌浆工程施工".to_owned()),
        ("contract", "14JU-GOLD-02".to_owned()),
        ("phase", "示意模板(待签审)".to_owned()),
        ("title1", "纯压式、循环式灌浆".to_owned()),
        ("title2", "施工工艺流程图(P&ID)".to_owned()),
        ("scaleLabel", "见 图".to_owned()),
        ("date", today_cn.to_owned()),
        ("drawingNo", "GJ-GM01".to_owned()),
        ("drawer", "CAD金母版".to_owned()),
    ];
    let (mut spec, ents) = load_gold_master(tpl_dir, "gold_grout_pid_15_3.json", &defaults, fields, today_cn)?;
    spec["entities"] = Value::Array(ents);
    let mut metrics = BTreeMap::new();
    metrics.insert("gold_master".into(), json!("15-3"));
    metrics.insert("mode".into(), json!("纯压式+循环式+孔内循环样图"));
    Ok((spec, ParamSummary { metrics }))
}

/// 6. 万能参数化施工工艺流程图 (covers 119/438 = 27% of ALL real Bureau 14 scheme figures!).
pub(crate) fn build_process_flowchart(
    tpl_dir: &Path,
    fields: &BTreeMap<String, String>,
    p: &RenderParams,
    today_cn: &str,
) -> Result<(Value, ParamSummary), String> {
    let preset = p.flow_preset.as_deref().unwrap_or("excav_3").trim();
    let (chart_title, default_steps, qa_note): (&str, Vec<&str>, &str) = match preset {
        "excav_45" => (
            "Ⅳ、Ⅴ类围岩开挖支护施工工艺流程图",
            vec!["超前地质预报", "超前管棚/小导管", "测量放样", "弱爆破/短进尺", "通风排烟", "找顶及初喷", "架设钢拱架", "锁脚锚杆及挂网", "复喷至设计厚", "收敛量测验收"],
            "严格执行“管超前、严注浆、短进尺、强支护、快封闭”。",
        ),
        "shotcrete" => (
            "挂网喷射混凝土施工工艺流程图",
            vec!["受喷面清理冲洗", "岩面检查签认", "钢筋网片绑扎", "埋设喷厚控制标志", "湿喷机就位调试", "分层分段喷射", "喷层厚度抽检", "洒水养护验收"],
            "喷层强度与回弹率按现行有效规范抽检。",
        ),
        "bolt" => (
            "先注浆后插锚杆施工工艺流程图",
            vec!["测量布孔标记", "钻机造孔成孔", "高压风清孔检查", "砂浆拌制检定", "注浆管插底注浆", "缓慢插入锚杆", "孔口封堵稳固", "强度达标安垫板"],
            "孔位偏差与抗拔试验按设计及现行规范抽检。",
        ),
        "steel_arch" => (
            "钢拱架安装施工工艺流程图",
            vec!["型钢加工检验", "拱架试拼验收", "基础清理及垫板", "测量中线高程", "分节起吊就位", "螺栓/焊缝连接", "打设锁脚锚杆", "焊接纵向连接筋", "分层喷砼封闭"],
            "每榀钢架间距、垂直度及焊接质量须三检合格。",
        ),
        "grout" => (
            "纯压/循环式灌浆施工工艺流程图",
            vec!["施工准备/制浆", "钻孔及测斜", "裂隙冲洗", "压水试验", "分段升压灌浆", "记录压力流量", "闭浆待凝", "封孔质量检查"],
            "终止压力与注入率标准按设计及现行规范执行。",
        ),
        "emergency" => (
            "地下洞室突发险情应急响应流程图",
            vec!["发现险情报警", "启动应急预案", "撤离危险区人员", "切断危险源", "现场警戒封控", "抢险救援实施", "医疗救护与转运", "复查评估与汇报"],
            "具体责任人与联络电话须按项目应急预案填报。",
        ),
        _ => (
            "Ⅲ类围岩开挖支护施工工艺流程图",
            vec!["施工准备", "测量放样", "钻孔作业", "装药联网爆破", "通风散烟", "安全找顶排险", "出渣运输", "系统锚杆喷砼", "断面超欠挖测量", "进入下一循环"],
            "循环进尺与支护时机须回链设计图纸并待签审。",
        ),
    };

    let custom_steps = p.flow_steps.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let steps: Vec<String> = match custom_steps {
        Some(raw) => raw
            .split('|')
            .map(|s| sanitize_short(s, 20))
            .filter(|s| !s.is_empty())
            .take(12)
            .collect(),
        None => default_steps.into_iter().map(str::to_owned).collect(),
    };
    let effective_title = if custom_steps.is_some() {
        "施工工艺流程图（自定义）"
    } else {
        chart_title
    };
    let effective_qa_note = if custom_steps.is_some() {
        "工序参数、质检标准与安全措施须回链专项方案并待签审。"
    } else {
        qa_note
    };
    if steps.len() < 3 {
        return Err("流程节点 flow_steps 至少需要 3 个（用 | 分隔）".to_owned());
    }

    let (tb_line1, tb_line2): (String, String) = if let Some(idx) = effective_title.find('（') {
        (effective_title[..idx].to_owned(), effective_title[idx..].to_owned())
    } else {
        (effective_title.chars().take(9).collect(), effective_title.chars().skip(9).collect())
    };
    let f = PaperFrame::A3;
    let defaults = vec![
        ("project", "水利水电工程基线打样".to_owned()),
        ("subproject", "专项施工方案附图".to_owned()),
        ("contract", "14JU-TPL-FC".to_owned()),
        ("phase", "示意模板(待签审)".to_owned()),
        ("title1", tb_line1),
        ("title2", tb_line2),
        ("scaleLabel", "无比例".to_owned()),
        ("date", today_cn.to_owned()),
        ("drawingNo", "LC-01".to_owned()),
        ("drawer", DEFAULT_DRAWER.to_owned()),
    ];
    let (mut spec, mut ents) = load_base_spec(tpl_dir, A3_SPEC_FILE, &defaults, fields, today_cn)?;
    push_title_header_f(&mut ents, f, effective_title, &format!("共 {} 道工序 · 双行蛇形工艺流程框图 · 示意模板(待签审)", steps.len()), None);

    // Clean 2-row snake layout centered in A3 canvas
    let n = steps.len();
    let r1 = n.div_ceil(2);
    let r2_cnt = n - r1;
    let area_x0 = 3350.0;
    let area_w = 25900.0;
    let box_w = ((area_w - ((r1 - 1) as f64) * 1400.0) / (r1 as f64)).clamp(3100.0, 5200.0);
    let gap = if r1 > 1 { (area_w - (r1 as f64) * box_w) / ((r1 - 1) as f64) } else { 0.0 };
    let box_h = 2250.0;
    let y_row1 = 12800.0;
    let y_row2 = 7700.0;

    let mut centers = Vec::with_capacity(n);
    for i in 0..r1 {
        let bx = area_x0 + (i as f64) * (box_w + gap);
        centers.push((bx, y_row1, true));
    }
    for j in 0..r2_cnt {
        // Right-to-left snake flow matching classic Chinese construction flowcharts!
        let col = r1 - 1 - j;
        let bx = area_x0 + (col as f64) * (box_w + gap);
        centers.push((bx, y_row2, false));
    }

    for (i, (bx, by, _)) in centers.iter().enumerate() {
        let is_end = i == 0 || i == n - 1;
        let col = if is_end { 5 } else { 7 };
        ents.push(rect(*bx, *by, box_w, box_h, "表格", Some(col), None));
        if is_end {
            ents.push(rect(*bx + 120.0, *by + 120.0, box_w - 240.0, box_h - 240.0, "标注", Some(5), None));
        }
        ents.push(text_f(f, bx + box_w * 0.5, by + box_h * 0.5 + 310.0, &format!("{:02}", i + 1), 2.0, "MC", "标注", 5));
        ents.push(text_f(f, bx + box_w * 0.5, by + box_h * 0.5 - 260.0, &steps[i], 2.65, "MC", "文字说明", 7));
    }

    // Arrows between consecutive boxes
    for i in 0..(n - 1) {
        let (x1, y1, row1_a) = centers[i];
        let (x2, y2, row1_b) = centers[i + 1];
        if row1_a && row1_b {
            let sx = x1 + box_w;
            let ex = x2;
            let ym = y1 + box_h * 0.5;
            ents.push(line(sx, ym, ex, ym, "标注", Some(5), None));
            ents.push(poly(&[[ex - 260.0, ym + 150.0], [ex, ym], [ex - 260.0, ym - 150.0]], true, "标注", Some(5), None));
        } else if row1_a && !row1_b {
            let xm = x1 + box_w * 0.5;
            ents.push(line(xm, y1, xm, y2 + box_h, "标注", Some(5), None));
            ents.push(poly(&[[xm - 150.0, y2 + box_h + 260.0], [xm, y2 + box_h], [xm + 150.0, y2 + box_h + 260.0]], true, "标注", Some(5), None));
        } else {
            let sx = x1;
            let ex = x2 + box_w;
            let ym = y1 + box_h * 0.5;
            ents.push(line(sx, ym, ex, ym, "标注", Some(5), None));
            ents.push(poly(&[[ex + 260.0, ym + 150.0], [ex, ym], [ex + 260.0, ym - 150.0]], true, "标注", Some(5), None));
        }
    }

    push_notes_f(
        &mut ents,
        f,
        3450.0,
        4550.0,
        &[
            format!("1. {effective_qa_note}"),
            "2. 可通过参数自定义流程预设或输入竖线（|）分隔的工序清单。".to_owned(),
            "3. 本图为无比例方案附图，正式施工须按项目审查制度签审后执行。".to_owned(),
        ],
        2.0,
        5.4,
    );

    spec["entities"] = Value::Array(ents);
    let mut metrics = BTreeMap::new();
    metrics.insert("step_count".into(), json!(n));
    metrics.insert("preset".into(), json!(preset));
    Ok((spec, ParamSummary { metrics }))
}
