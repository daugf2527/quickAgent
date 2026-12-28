#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""
verify_plan_calcs.py — 全工程通用施工方案确定性计算与物理边界防呆校验器（Fail-Closed）

用途：
1. 供第3章（工序循环工效与工期闭合、主材吨位折算）与第1.5节（供风、供水、供电、通风、排水）统一调用；
2. 既支持【优先模式：复核施组/实施性策划书/临电施组既批分期公用大临系统参数】，也支持【兜底模式：单工作面独立核算】；
3. 内置6道工程物理常识硬门禁（任一违反直接退出码 2 拒算并提示具体工程错误原因）：
   - 门禁1（供电防张冠李戴）：严禁仅凭CAD平面投影猜测变压器归属，必须核验文字版《临电施组/策划书》供电范围表（地下洞室严禁误绑地面开关站/河谷进出水口专用变电站）；
   - 门禁2（供水防湿喷虚增）：严禁把洞外拌和站已加水拌制的湿喷/商品混凝土用水按上万L/h算进工作面供水管流量；
   - 门禁3（通风防短管失真）：地下工程送风管计算长度 L 严禁小于进洞主通道+支洞实际通达长度（杜绝把1500～1700m长通道拍脑袋填600m导致风压小5倍）；
   - 门禁4（排水防扬程不足与爆站）：反坡抽排水泵额定扬程必须大于反坡静高差×1.10；设计抽排流量大于单座污水处理站能力时必须写明分流/多管或二期顺坡自流大站衔接，严禁自相矛盾；
   - 门禁5（循环工效防单钻串行失真）：多台手风钻/多臂钻台车并联造孔时必须按并联台数折算钻孔时间，且加权日进尺必须在目标日历工期内闭合完成总进尺；
   - 门禁6（材料表防工程量混入）：材料计划严禁混入“石方洞挖/土方明挖”等开挖工程量项，锚杆钢筋与锚索钢绞线按几何尺寸与理论线重确定性折算吨位。
"""
from __future__ import annotations
import argparse
import json
import math
import re
import sys
from pathlib import Path


def die(msg: str) -> None:
    sys.stderr.write(f"REJECT [工程物理校核未通过]: {msg}\n")
    sys.exit(2)


def req_src(obj: dict, field_label: str) -> str:
    src = str(obj.get("source") or "").strip()
    if not src:
        die(f"{field_label} 缺少精确来源文件名/出处 (source)")
    return src


def verify_cycles(cfg: dict) -> dict:
    out = []
    warnings = []
    for idx, c in enumerate(cfg.get("items") or []):
        name = str(c.get("name") or f"工况{idx+1}").strip()
        src = req_src(c, f"循环工效[{name}]")
        if "advance_m" not in c:
            die(f"循环工效[{name}] 缺少必填字段 advance_m（每循环进尺 m；注意 cycles 仅适用于地下钻爆/掘进循环，地面钢构方案请勿传入 cycles！）")
        adv = float(c["advance_m"])
        ops = c.get("operations") or []
        if not ops:
            die(f"循环工效[{name}] 缺少 operations 工序明细")
        drill_h = 0.0
        serial_h = 0.0
        op_clean = []
        for op in ops:
            oname = str(op["name"]).strip()
            oh = float(op["hours"])
            par = bool(op.get("parallel", False))
            if oh < 0:
                die(f"循环工效[{name}] 工序 {oname} 时间不能为负")
            if "钻孔" in oname and "预裂" not in oname and not par:
                drill_h += oh
            if not par:
                serial_h += oh
            op_clean.append({"name": oname, "hours": round(oh, 2), "parallel": par})

        # Sanity warnings for unusual excavation cycle parameters (arithmetic failures remain hard rejects)
        if adv <= 5.0 and drill_h > 10.0 and not c.get("allow_long_drill", False):
            warnings.append(
                f"循环工效[{name}] 单循环钻孔时间 {drill_h}h（进尺 {adv}m）偏长，请核对是否按并联钻机台数折算。"
            )
        if adv <= 5.0 and serial_h > 28.0 and not c.get("allow_long_cycle", False):
            warnings.append(
                f"循环工效[{name}] 直线占用单循环时间 {serial_h}h（进尺 {adv}m）偏长，请核对平行工序是否误计入直线时间。"
            )

        eff_day_h = float(c.get("effective_day_hours", 24.0))
        daily_adv = float(c["override_daily_advance_m"]) if c.get("override_daily_advance_m") else round((eff_day_h / serial_h) * adv, 2)
        month_days = float(c.get("effective_month_days", 30.0))
        monthly_adv = round(daily_adv * month_days, 1)

        pf_val = None
        if c.get("charge_kg") and c.get("area_m2") and adv > 0:
            vol_m3 = float(c["area_m2"]) * adv
            pf_val = round(float(c["charge_kg"]) / vol_m3, 3)
            if (pf_val > 2.55 or pf_val < 0.18) and not c.get("allow_extreme_powder_factor", False):
                warnings.append(
                    f"循环钻爆参数[{name}] 炸药单耗 {pf_val} kg/m³ 超出常规范围（0.18～2.55 kg/m³），请核实岩性与装药量。"
                )
            if c.get("powder_factor_kg_m3") is not None:
                stated_pf = float(c["powder_factor_kg_m3"])
                if abs(pf_val - stated_pf) / max(stated_pf, 0.01) > 0.12:
                    die(
                        f"循环钻爆参数[{name}] 装药量/方量/单耗三者算术不闭合：{c['charge_kg']}kg ÷ ({c['area_m2']}m²×{adv}m) = {pf_val} kg/m³ != 所填单耗 {stated_pf} kg/m³！"
                    )

        out.append({
            "id": c.get("id", f"cycle_{idx+1}"),
            "name": name,
            "advance_m": adv,
            "area_m2": c.get("area_m2"),
            "hole_count": c.get("hole_count"),
            "charge_kg": c.get("charge_kg"),
            "powder_factor_kg_m3": pf_val,
            "serial_cycle_hours": round(serial_h, 2),
            "cycles_per_day": round(eff_day_h / serial_h, 3),
            "daily_advance_m": daily_adv,
            "monthly_advance_m": monthly_adv,
            "effective_month_days": month_days,
            "operations": op_clean,
            "source": src,
        })

    # Optional schedule closure check against bar-chart duration
    by_id = {x["id"]: x for x in out}
    closure_checks = []
    for chk in (cfg.get("schedule_checks") or []):
        cname = chk["name"]
        length_m = float(chk["length_m"])
        target_d = float(chk["target_days"])
        faces = float(chk.get("concurrent_faces", 1.0))
        weights = chk.get("mix") or []  # [{"cycle_id": "...", "ratio": 0.75}, ...]
        req_cycles = None
        if weights:
            req_days = sum((length_m * float(w["ratio"])) / (by_id[w["cycle_id"]]["daily_advance_m"] * faces) for w in weights)
            req_cycles = round(sum((length_m * float(w["ratio"])) / max(by_id[w["cycle_id"]]["advance_m"], 0.01) for w in weights), 2)
        else:
            cid = chk["cycle_id"]
            req_days = length_m / (by_id[cid]["daily_advance_m"] * faces)
            req_cycles = round(length_m / max(by_id[cid]["advance_m"], 0.01), 2)
        req_days = round(req_days, 1)
        if req_days > target_d * 1.05:
            die(
                f"工期闭合校核失败：部位[{cname}] 进尺 {length_m}m 按当前循环日进尺折算需 {req_days}d > 横道图计划工期 {target_d}d！"
                f"请复核循环时间、并联工作面数或施工组织参数。"
            )
        closure_checks.append({
            "name": cname,
            "length_m": length_m,
            "required_cycles": req_cycles,
            "concurrent_faces": faces,
            "required_days": req_days,
            "target_calendar_days": target_d,
            "margin_days": round(target_d - req_days, 1),
            "ok": True,
        })

    return {"cycles": out, "schedule_closure": closure_checks, "warnings": warnings}


def verify_air(cfg: dict, power_cfg: dict | None = None) -> dict:
    src = req_src(cfg, "1.5施工供风")
    tools = cfg.get("tools") or []
    if not tools:
        die("1.5施工供风缺少 tools 风动机具列表")
    total_q = 0.0
    tool_rows = []
    for t in tools:
        tname = str(t["name"]).strip()
        if any(bad in tname for bad in ("电动湿喷", "湿喷台车", "电动喷车")) and not t.get("confirmed_pneumatic", False):
            die(f"施工供风错误计入电动设备 [{tname}]！电动湿喷台车自带电驱或液压泵送，严禁混入集中风动凿岩耗风量公式！")
        n = float(t["count"])
        q = float(t["unit_air_m3min"])
        k1 = float(t["k1_simultaneous"])
        k2 = float(t["k2_wear"])
        k3 = float(t["k3_leak"])
        sub = round(n * q * k1 * k2 * k3, 2)
        total_q += sub
        tool_rows.append({
            "name": tname, "count": n, "unit_air_m3min": q,
            "k1": k1, "k2": k2, "k3": k3, "demand_m3min": sub,
        })
    total_q = round(total_q, 2)

    comp_rows = []
    comp_list = cfg.get("compressors") or []
    if comp_list:
        cap = 0.0
        for comp in comp_list:
            uq = float(comp["unit_m3min"])
            duty_n = float(comp.get("duty_count", 1))
            standby_n = float(comp.get("standby_count", 0))
            ukw = float(comp.get("unit_kw", 0))
            sub_cap = round(uq * duty_n, 2)
            cap += sub_cap
            comp_rows.append({
                "name": str(comp.get("name") or f"{uq:g}m³/min空压机"),
                "unit_m3min": uq,
                "duty_count": duty_n,
                "standby_count": standby_n,
                "unit_kw": ukw,
                "duty_capacity_m3min": sub_cap,
            })
        cap = round(cap, 2)
    else:
        cap = float(cfg["station_capacity_m3min"])

    # 账实防凑数交叉校验：检查 power.motors_kw 中的空压机“台数 × 单机排气量”是否与填报供风能力一致
    if power_cfg and not comp_list:
        motors_cap = 0.0
        found_motor_comp = False
        for m in (power_cfg.get("motors_kw") or []):
            mname = str(m.get("name") or "")
            if any(k in mname for k in ("空压机", "压风机")):
                m_flow = re.search(r"(\d+(?:\.\d+)?)\s*m\s*[³3]\s*/\s*min", mname, flags=re.I)
                if m_flow:
                    found_motor_comp = True
                    motors_cap += float(m.get("count", 1)) * float(m_flow.group(1))
        if found_motor_comp and cap > motors_cap + 1.0:
            die(
                f"供风站账实不符拦截（禁止凑数）：供电设备表空压机总排气量仅 {motors_cap:g} m³/min，"
                f"但供风验算填报额定容量为 {cap:g} m³/min！必须同步增加空压机配置台数与供电负荷后重算。"
            )

    if cap < total_q:
        die(f"供风站额定容量 {cap} m³/min < 计算高峰耗风量 {total_q} m³/min，不满足供风要求！请按真实设备台数增配空压机并同步计入供电负荷。")
    formula_s = f"Q_air = Σ(n·q·k1·k2·k3) = {total_q} m³/min ≤ {cap} m³/min"
    return {
        "station_location": cfg.get("station_location", ""),
        "scope_note": cfg.get("scope_note", ""),
        "compressors": comp_rows,
        "tools": tool_rows,
        "required_air_m3min": total_q,
        "station_capacity_m3min": cap,
        "formula_display": formula_s,
        "report_lines_zh": [
            f"施工供风计算：高峰耗风量按各风动设备同时工作折减系数、机具磨损系数与管路漏风系数连乘汇总为 {total_q} m³/min，供风站工作总排气能力 {cap} m³/min，满足供风要求。",
        ],
        "ok": True,
        "source": src,
    }


def verify_water(cfg: dict) -> dict:
    src = req_src(cfg, "1.5施工供水")
    items = cfg.get("items") or []
    if not items:
        die("1.5施工供水缺少 items 用水项列表")
    sigma_qp = 0.0
    rows = []
    for it in items:
        iname = str(it["name"]).strip()
        cnt = float(it["count"])
        shift_hours = float(cfg.get("shift_hours", 8.0))
        if "quota_L_per_h" in it and it["quota_L_per_h"] is not None:
            quota = float(it["quota_L_per_h"])
            quota_unit = "L/h"
        elif "quota_L_per_shift" in it and it["quota_L_per_shift"] is not None:
            if shift_hours <= 0:
                die("1.5施工供水 shift_hours 必须大于 0！")
            quota = float(it["quota_L_per_shift"]) / shift_hours
            quota_unit = "L/shift_to_h"
        else:
            die(f"施工供水项 [{iname}] 缺少 quota_L_per_h（或 quota_L_per_shift）定额字段！")
        if any(k in iname for k in ("湿喷", "喷射混凝土", "喷混", "商品混凝土")) and quota > 1500.0:
            die(
                f"施工供水常识错误：[{iname}] 用水定额填了 {quota} L/h！"
                f"湿喷混凝土由洞外拌和站加水集中拌制运入，掌子面供水管仅承担湿式钻孔、制浆及冲洗养护用水，严禁在掌子面重复计入每小时数吨混凝土拌和用水！"
            )
        sub = cnt * quota
        sigma_qp += sub
        rows.append({"name": iname, "count": cnt, "quota_L_per_h": round(quota, 2), "quota_unit": quota_unit, "hourly_L": round(sub, 1)})

    k1 = float(cfg.get("k1_loss", 1.10))
    k2 = float(cfg.get("k2_uneven", 1.35))
    # sigma_qp is already summed in L/h -> divide by 3600 s/h (NEVER divide by shift_hours again!)
    qs_L_s = round(k1 * sigma_qp * k2 / 3600.0, 3)
    v_ms = float(cfg.get("pipe_velocity_ms", 2.0))
    # Standard circular pipe Continuity formula: D(mm) = sqrt(4 * (Qs/1000) / (pi * v)) * 1000
    d_calc_mm = round(math.sqrt(4.0 * (qs_L_s / 1000.0) / (math.pi * v_ms)) * 1000.0, 1)
    adopted_dn_mm = float(cfg["adopted_main_pipe_dn_mm"])
    if adopted_dn_mm < d_calc_mm:
        die(f"选定供水主管径 DN{adopted_dn_mm} < 计算所需管径 {d_calc_mm}mm！")
    return {
        "phase_routing": cfg.get("phase_routing", ""),
        "transfer_tank": cfg.get("transfer_tank", ""),
        "items": rows,
        "sigma_hourly_L": round(sigma_qp, 1),
        "k1": k1,
        "k2": k2,
        "Qs_L_s": qs_L_s,
        "Qs_m3_h": round(qs_L_s * 3.6, 2),
        "velocity_ms": v_ms,
        "calculated_pipe_mm": d_calc_mm,
        "adopted_main_pipe_dn_mm": adopted_dn_mm,
        "formula_display": (
            f"Qs = k1 × Σ(n·q_h) × k2 / 3600 = {k1} × {round(sigma_qp, 1)} × {k2} / 3600 = {qs_L_s} L/s "
            f"({round(qs_L_s * 3.6, 2)} m³/h); D = sqrt(4·Qs/(1000·π·v))·1000 = {d_calc_mm} mm <= DN{adopted_dn_mm:g}"
        ),
        "report_lines_zh": [
            f"施工供水计算：各用水项小时耗水量合计 {round(sigma_qp, 1)} L/h，乘以未预见用水系数 {k1} 与不均匀系数 {k2} 后除以 3600 得高峰设计流量 {qs_L_s} L/s（{round(qs_L_s * 3.6, 2)} m³/h）；按流速 {v_ms} m/s 复算所需最小内径 {d_calc_mm} mm，选用主管径 DN{adopted_dn_mm:g} 满足要求。",
        ],
        "ok": True,
        "source": src,
    }


def verify_power(cfg: dict, air_cfg: dict | None = None) -> dict:
    src = req_src(cfg, "1.5施工供电")
    if not cfg.get("scope_verified_from_text_table", False):
        die(
            "施工供电安全门禁拦截：scope_verified_from_text_table 必须为 true！"
            "必须核对文字版《临时用电施工组织设计》或《实施性策划书》中的变配电站供电范围表，严禁仅看CAD总平图2D投影误把地面开关站或河谷进出水口变压器指派给地下洞室！"
        )
    if cfg.get("substation_zone_matches_workface") is False and not cfg.get("explicit_cross_zone_feed", False):
        die(f"供电分区冲突：所选变配电站 [{cfg.get('substation_desc') or ''}] 与作业区不匹配，请核对供电范围表或显式声明 explicit_cross_zone_feed=true！")
    station_desc = str(cfg.get("substation_desc") or "")

    motors = cfg.get("motors_kw") or []
    comp_total_kw = 0.0
    has_comp = False
    for m in motors:
        mname = str(m.get("name") or "")
        mkw = float(m["kw"])
        mcnt = float(m["count"])
        if any(k in mname for k in ("空压机", "压风机")):
            has_comp = True
            comp_total_kw += mcnt * mkw
            m_flow = re.search(r"(\d+(?:\.\d+)?)\s*m\s*[³3]\s*/\s*min", mname, flags=re.I)
            if m_flow:
                q_air = float(m_flow.group(1))
                if mkw < 4.0 * q_air:
                    die(
                        f"空压机电机功率常识错误：[{mname}] 单台排气量 {q_air:g} m³/min，但填报功率仅 {mkw:g} kW（<{4.0 * q_air:.1f} kW）！"
                        f"0.7～0.8MPa 螺杆/活塞空压机比功率通常为 5.0～6.5 kW/(m³/min)（如 20～22m³/min 空压机电机功率约 110～132kW），"
                        f"严禁把排气量 m³/min 误填为电机功率 kW！"
                    )
    if air_cfg and has_comp and not cfg.get("air_station_separate_substation", False):
        cap_air = float(air_cfg.get("station_capacity_m3min", 0.0) or 0.0)
        req_air = float(air_cfg.get("required_air_m3min", 0.0) or cap_air)
        min_air_ref = min(cap_air, req_air) if (cap_air > 0 and req_air > 0) else max(cap_air, req_air)
        if min_air_ref > 0 and comp_total_kw < 4.0 * min_air_ref * 0.8:
            die(
                f"空压机总装机功率与供风规模严重失配：供风参考气量 {min_air_ref:g} m³/min，"
                f"但供电负荷表中空压机总功率仅 {comp_total_kw:g} kW（低于下限 {4.0 * min_air_ref * 0.8:.1f} kW）！"
                f"请核查是否漏算台数或误将 m³/min 填成 kW（若供风站由独立变电站供电请显式声明 air_station_separate_substation=true）。"
            )
    sum_p1 = round(sum(float(m["count"]) * float(m["kw"]) for m in motors), 1)
    p2_weld_kva = float(cfg.get("welders_kva", 0.0))
    p3_indoor_kw = float(cfg.get("indoor_light_kw", 0.0))
    p4_outdoor_kw = float(cfg.get("outdoor_light_kw", 0.0))
    cos_phi = float(cfg.get("cos_phi", 0.78))
    k1 = float(cfg.get("k1_motor", 0.7))
    k2 = float(cfg.get("k2_weld", 0.6))
    k3 = float(cfg.get("k3_indoor", 0.8))
    k4 = float(cfg.get("k4_outdoor", 1.0))

    p_calc_kw = round(1.10 * (k1 * sum_p1 / cos_phi + k2 * p2_weld_kva + k3 * p3_indoor_kw + k4 * p4_outdoor_kw), 2)
    p_trans_kva = round(1.05 * p_calc_kw, 2)
    if "installed_transformer_kva" not in cfg:
        die("1.5施工供电 缺少 installed_transformer_kva（配置变压器容量 kVA）")
    installed_kva = float(cfg["installed_transformer_kva"])
    if installed_kva < p_trans_kva:
        die(f"配置变压器总容量 {installed_kva} kVA < 计算需求容量 {p_trans_kva} kVA！")

    # Gate 1b: Upstream external / Stage-1 rural grid power supply capacity ceiling check!
    phase_txt = f"{station_desc} {cfg.get('phase_switching', '')}"
    ext_limit_kva = float(cfg["external_feed_limit_kva"]) if cfg.get("external_feed_limit_kva") else None
    if ext_limit_kva is None:
        m_ext = re.search(r"(?:供电容量|农网(?:电源)?|外电(?:电源)?容量|上级电源容量)[^0-9\n]{0,12}?(\d{2,5}(?:\.\d+)?)\s*kVA", phase_txt, flags=re.I)
        if m_ext:
            ext_limit_kva = float(m_ext.group(1))

    stage1_req_kva = None
    if cfg.get("stage1_motors_kw"):
        s1_p1 = round(sum(float(m["count"]) * float(m["kw"]) for m in cfg["stage1_motors_kw"]), 1)
        s1_weld = float(cfg.get("stage1_welders_kva", p2_weld_kva))
        s1_kw = round(1.10 * (k1 * s1_p1 / cos_phi + k2 * s1_weld + k3 * p3_indoor_kw + k4 * p4_outdoor_kw), 2)
        stage1_req_kva = round(1.05 * s1_kw, 2)

    if ext_limit_kva is not None:
        check_kva = stage1_req_kva if stage1_req_kva is not None else p_trans_kva
        if check_kva > ext_limit_kva:
            die(
                f"外电/一期供电电源过载拦截：计算需求视在功率 {check_kva} kVA > 外部引接电源（如一期农网/上级馈线）供电容量上限 {ext_limit_kva} kVA！"
                f"（即使洞口箱变铭牌为 {installed_kva} kVA，实际可用功率仍受上级电源 {ext_limit_kva} kVA 限制！）"
                f"请核查单工作面错峰工序（凿岩台车钻孔、湿喷台车喷混、洞口套拱输送泵属错峰互斥作业，严禁按同时满载叠加），"
                f"或传入一期实际同时运行设备清单 `stage1_motors_kw` 确保一期计算负荷 ≤ {ext_limit_kva} kVA！"
            )

    # Gate 1c: Ensure ventilation fan total kW is NOT omitted from electrical load motors when ventilation is present
    fan_kw_expected = float(cfg.get("required_ventilation_fan_kw", 0.0))
    if fan_kw_expected > 0:
        vent_motor_kw = sum(
            float(m["count"]) * float(m["kw"])
            for m in motors
            if any(k in str(m.get("name") or "") for k in ("风机", "通风", "射流", "轴流"))
        )
        if vent_motor_kw < fan_kw_expected * 0.90:
            die(
                f"临电负荷漏算大功率通风机拦截：通风系统配置风机总功率为 {fan_kw_expected:g} kW，"
                f"但供电负荷表 motors_kw 中仅计入风机功率 {vent_motor_kw:g} kW！必须全额纳入通风机负荷重算变压器容量！"
            )

    # Gate 1d: Backup emergency power & mechanical/electrical anti-backfeed interlock
    backup_info = None
    if cfg.get("backup_power"):
        bp = cfg["backup_power"]
        bp_vent_kw = float(bp.get("ventilation_kw", 0.0))
        if (
            fan_kw_expected > 0
            and bp_vent_kw < fan_kw_expected * 0.90
            and not bp.get("single_face_evacuation_only", False)
        ):
            die(
                f"应急备用电源与并联通风面互斥拦截：供电系统配置运行通风机总功率为 {fan_kw_expected:g} kW，"
                f"但应急备用电源 ventilation_kw 仅计入 {bp_vent_kw:g} kW！"
                f"多工作面并联施工时应急电源必须覆盖全部并联风机负荷（或显式声明 single_face_evacuation_only 停工撤人单面保底逻辑）！"
            )
        emerg_kw = bp_vent_kw + float(bp.get("drainage_kw", 0.0)) + float(bp.get("lighting_kw", 0.0)) + float(bp.get("other_emergency_kw", 0.0))
        req_gen_kw = round(emerg_kw * float(bp.get("margin_factor", 1.15)), 2)
        gen_kw = float(bp.get("generator_rated_kw", 0.0))
        if gen_kw < req_gen_kw:
            die(
                f"应急备用电源容量不足拦截：应急总负荷（通风+反坡排水+应急照明）= {emerg_kw:g} kW × 裕量系数 = {req_gen_kw:g} kW "
                f"> 备用柴油发电机额定功率 {gen_kw:g} kW！"
            )
        if not bp.get("anti_backfeed_interlock", False):
            die(
                "防反送电闭锁红线拦截：启用备用发电机组必须配置“机械+电气双重防反送电闭锁（双投互锁）”，"
                "严禁与市电/网电并列运行反送电！"
            )
        backup_info = {
            "emergency_load_kw": round(emerg_kw, 2),
            "required_generator_kw": req_gen_kw,
            "generator_rated_kw": gen_kw,
            "anti_backfeed_interlock": True,
            "single_face_evacuation_only": bool(bp.get("single_face_evacuation_only", False)),
            "ok": True,
        }

    return {
        "substation_desc": station_desc,
        "phase_switching": cfg.get("phase_switching", ""),
        "sum_motor_P1_kw": sum_p1,
        "welder_P2_kva": p2_weld_kva,
        "indoor_light_P3_kw": p3_indoor_kw,
        "outdoor_light_P4_kw": p4_outdoor_kw,
        "coefficients": {
            "line_loss_factor": 1.10,
            "k1_motor": k1,
            "cos_phi": cos_phi,
            "k2_weld": k2,
            "k3_indoor": k3,
            "k4_outdoor": k4,
            "transformer_factor": 1.05,
        },
        "formula_display": (
            f"P_calc = 1.10 × ({k1} × {sum_p1} / {cos_phi} + {k2} × {p2_weld_kva} + {k3} × {p3_indoor_kw} + {k4} × {p4_outdoor_kw}) "
            f"= {p_calc_kw} kW; S_req = 1.05 × {p_calc_kw} = {p_trans_kva} kVA <= {installed_kva:g} kVA"
        ),
        "P_calc_kw": p_calc_kw,
        "P_transformer_req_kva": p_trans_kva,
        "installed_transformer_kva": installed_kva,
        "external_feed_limit_kva": ext_limit_kva,
        "stage1_transformer_req_kva": stage1_req_kva,
        "backup_power": backup_info,
        "load_ratio": round(p_trans_kva / installed_kva, 3),
        "hv_cable": cfg.get("hv_cable", ""),
        "lv_main_cable": cfg.get("lv_main_cable", ""),
        "lv_branch_cable": cfg.get("lv_branch_cable", ""),
        "report_lines_zh": [
            f"施工用电负荷计算：电动机总装机功率 {sum_p1} kW（需要系数 {k1}、功率因数 {cos_phi}），电焊机容量 {p2_weld_kva} kVA（需要系数 {k2}），室内照明 {p3_indoor_kw} kW（系数 {k3}），室外照明 {p4_outdoor_kw} kW（系数 {k4}）；综合线路损耗系数 1.10 后计算总负荷为 {p_calc_kw} kW；按变压器容量系数 1.05 复算所需容量 {p_trans_kva} kVA，小于配置变压器容量 {installed_kva:g} kVA（负荷率 {round(p_trans_kva / installed_kva, 3)}），满足供电要求。",
        ] + ([
            f"应急备用电源与防反送电闭锁：应急总负荷 {backup_info['emergency_load_kw']} kW，乘裕量系数后需备用发电容量 {backup_info['required_generator_kw']} kW，配置柴油发电机额定功率 {backup_info['generator_rated_kw']} kW，并设置机械与电气双重防反送电互锁装置，严禁与网电并列运行。"
        ] if backup_info else []),
        "ok": True,
        "source": src,
    }


def verify_ventilation(cfg: dict) -> dict:
    src = req_src(cfg, "1.5施工通风")
    if "duct_length_m" not in cfg:
        die("1.5施工通风 缺少 duct_length_m（最不利送风管长度 m）")
    L_m = float(cfg["duct_length_m"])
    min_channel_m = float(cfg.get("min_access_channel_length_m", 0.0))
    if min_channel_m > 0 and L_m < min_channel_m * 0.95:
        die(
            f"施工通风管长严重失真：输入风管长度 L={L_m}m < 进洞通道实际通达长度 {min_channel_m}m！"
            f"风管还没走到工作面就断了，必须采用《实施性策划书/通风规划》真实送风距离（含主通道+支洞+工作面全长）！"
        )

    m_people = float(cfg.get("max_people", 25))
    k_per = float(cfg.get("k_person", 1.2))
    Q1 = round(3.0 * k_per * m_people, 1)

    # Tolerate common field aliases so verify_ventilation NEVER crashes with raw Python KeyError!
    raw_area = cfg.get("excav_area_m2") or cfg.get("area_m2") or cfg.get("section_area_m2")
    width_m = float(cfg["tunnel_width_m"]) if cfg.get("tunnel_width_m") else (float(cfg["span_m"]) if cfg.get("span_m") else None)
    height_m = float(cfg["tunnel_height_m"]) if cfg.get("tunnel_height_m") else None
    if raw_area is None and width_m and height_m:
        raw_area = round(width_m * height_m, 2)
    if raw_area is None:
        die("1.5施工通风 缺少开挖断面积字段 `excav_area_m2`（或 `area_m2` / `tunnel_width_m`+`tunnel_height_m`）！")
    S_m2 = float(raw_area)
    t_min = float(cfg.get("smoke_time_min", 30.0))
    if cfg.get("blast_charge_kg"):
        G_kg = float(cfg["blast_charge_kg"])
        Ls_m = float(cfg.get("smoke_throw_m", 150.0))
        Q2 = round((7.8 / t_min) * ((G_kg * ((S_m2 * Ls_m) ** 2)) ** (1.0 / 3.0)), 1)
        q2_formula = "cube_root_charge"
    else:
        seg_len = float(cfg.get("exchange_segment_m", 50.0))
        n_ex = float(cfg.get("exchange_times", 2.0))
        Q2 = round((S_m2 * seg_len * n_ex) / t_min, 1)
        q2_formula = "volume_exchange"

    v_min = float(cfg.get("v_min_ms", 0.30))
    Q3 = round(60.0 * v_min * S_m2, 1)

    diesel_kw = float(cfg.get("diesel_total_kw", 0.0))
    # Sanity gate on simultaneous in-tunnel diesel equipment in small single-lane tunnels (S <= 45 m2)
    if S_m2 <= 45.0 and diesel_kw > 650.0 and not cfg.get("allow_high_diesel_in_small_tunnel", False):
        die(
            f"小断面隧洞（断面积 S={S_m2}m²）洞内同时运行内燃机械功率填了 {diesel_kw} kW 严重失真！"
            f"单车道中小隧洞出渣期间洞内仅能同时容纳 1 台装渣设备 + 1～2 辆自卸车（其余运渣车在洞外往返途中），"
            f"严禁把全队所有洞外运输车辆功率全部累加进单掌子面需风量（导致算出的风筒比车还大）！"
        )
    k_util = float(cfg.get("diesel_utilization", 1.0))
    if k_util < 1.0 and not cfg.get("allow_diesel_discount", False):
        die(
            f"施工通风内燃机械需风量折减拦截：diesel_utilization={k_util} < 1.0！"
            f"按水工地下开挖规范（每千瓦每分钟 4 m³ 并与同时工作人员需风量相加），"
            f"无批复设计依据严禁擅自乘 0.60 折减（若确有批复依据须显式传 allow_diesel_discount=true）！"
        )
    q_per_kw = float(cfg.get("air_per_kw_m3min", 4.0))
    q4_base = diesel_kw * q_per_kw * k_util + (Q1 if (diesel_kw > 0 and cfg.get("diesel_add_personnel", True)) else 0.0)
    site_elev_m = float(cfg.get("site_elevation_m", 0.0))
    alt_k = float(cfg.get("altitude_flow_factor", 1.0)) if site_elev_m >= 1000.0 else 1.0
    altitude_flow_check_note = ""
    if site_elev_m >= 1000.0 and "altitude_flow_factor" not in cfg:
        altitude_flow_check_note = (
            f"洞/井口海拔 {site_elev_m:g}m（≥1000m），请按现行地下开挖规范核对高海拔风量修正系数并复核风机选型！"
        )
    Q4 = round(q4_base * alt_k, 1)

    Qmax = round(max(Q1, Q2, Q3, Q4), 1)
    beta_100m = float(cfg.get("leak_rate_per_100m", 0.01))
    # Support both standard exponential 1/(1-beta)^(L/100) and upstream linear/approved fan flow
    Qfan_exp = round(Qmax / ((1.0 - beta_100m) ** (L_m / 100.0)), 1)
    Qfan = float(cfg["approved_fan_flow_m3min"]) if cfg.get("approved_fan_flow_m3min") else Qfan_exp

    if "duct_diameter_m" not in cfg:
        die("1.5施工通风 缺少 duct_diameter_m（送风筒直径，单位 m，如 1.0 / 1.2 / 1.5）")
    D_m = float(cfg["duct_diameter_m"])
    if D_m > 10.0:
        D_m = round(D_m / 1000.0, 3)

    # Gate 3b: Tunnel net clearance vs ventilation duct diameter physical upper bound!
    eff_width_m = width_m if width_m else round(math.sqrt(S_m2), 2)
    max_duct_m = round(min(0.30 * width_m, 2.0) if width_m else max(0.80, 0.24 * math.sqrt(S_m2)), 2)
    if S_m2 <= 38.0:
        max_duct_m = min(max_duct_m, 1.25)
    if D_m > max_duct_m and not cfg.get("allow_oversize_duct", False):
        die(
            f"风筒净空干涉拦截：隧洞断面积 {S_m2}m²（等效洞宽约 {eff_width_m}m），所选单根风筒直径高达 φ{int(D_m*1000)}mm（>{int(max_duct_m*1000)}mm 物理净空上限）！"
            f"悬挂 φ{int(D_m*1000)}mm 巨型风筒后出渣车与台车根本无法通行！中小断面隧洞（S≤38m² 或洞宽≤5.0m）单根风筒直径应控制在 φ800～φ1200mm（长距离大风量可采用双风筒或接力通风）。"
        )
    A_duct = math.pi * ((D_m / 2.0) ** 2)
    # Use average flow sqrt(Qmax * Qfan) or Qfan for duct velocity
    q_for_vel = math.sqrt(Qmax * Qfan) if cfg.get("use_mean_flow_velocity", True) else Qfan
    v_duct = q_for_vel / (60.0 * A_duct)
    # High-altitude air-density correction (DL/T 5099 standard atmospheric model)
    if site_elev_m > 0:
        # Barometric formula: P/P0 = (1 - 2.25577e-5 * h)^5.25588; rho ~ 1.293 * (P/P0) * (273.15 / (273.15 + T))
        temp_c = float(cfg.get("ambient_temp_c", 20.0))
        p_ratio = max(0.3, (1.0 - 2.25577e-5 * site_elev_m) ** 5.25588)
        rho_auto = round(1.293 * p_ratio * (273.15 / (273.15 + temp_c)), 3)
        rho = float(cfg["air_density_kgm3"]) if cfg.get("air_density_kgm3") else rho_auto
        elev_factor = round(1.0 / p_ratio, 3) if site_elev_m >= 1000.0 else 1.0
    else:
        rho = float(cfg.get("air_density_kgm3", 1.12))
        elev_factor = 1.0
    lam = float(cfg.get("friction_lambda", 0.02))
    loc_ratio = float(cfg.get("local_loss_ratio", 0.10))

    h_dyn = round(0.5 * rho * ((Qfan / (60.0 * A_duct)) ** 2), 1)
    h_fric = round(0.5 * lam * rho * (v_duct ** 2) * (L_m / D_m), 1) if not cfg.get("approved_h_fric_pa") else float(cfg["approved_h_fric_pa"])
    h_loc = round(h_fric * loc_ratio, 1)
    p_total = round(h_dyn + h_fric + h_loc, 1)
    fan_rated_pa = float(cfg.get("fan_rated_pressure_pa", 0.0))
    if fan_rated_pa > 0 and fan_rated_pa < p_total:
        die(
            f"风机全压不足拦截：所选风机额定全压 {fan_rated_pa:g} Pa < 计算送风系统总阻力 {p_total:g} Pa"
            f"（风管长 {L_m:g}m，修正空气密度 ρ={rho} kg/m³）！必须提高风机全压等级或增大风筒直径/接力通风！"
        )

    return {
        "phase_plan": cfg.get("phase_plan", ""),
        "duct_length_m": L_m,
        "duct_diameter_m": D_m,
        "site_elevation_m": site_elev_m,
        "altitude_correction_factor": elev_factor,
        "altitude_flow_factor": alt_k,
        "altitude_flow_check_note": altitude_flow_check_note,
        "diesel_utilization": k_util,
        "diesel_add_personnel": bool(cfg.get("diesel_add_personnel", True)),
        "air_density_kgm3": rho,
        "Q1_people_m3min": Q1,
        "Q2_blast_m3min": Q2,
        "Q2_mode": q2_formula,
        "Q3_minvel_m3min": Q3,
        "Q4_diesel_m3min": Q4,
        "Qmax_workface_m3min": Qmax,
        "Qmax_workface_m3s": round(Qmax / 60.0, 2),
        "Qfan_m3min": Qfan,
        "Qfan_m3s": round(Qfan / 60.0, 2),
        "h_dynamic_pa": h_dyn,
        "h_friction_pa": h_fric,
        "h_local_pa": h_loc,
        "P_total_pa": p_total,
        "fan_rated_pressure_pa": fan_rated_pa or None,
        "fan_config": cfg.get("fan_config", ""),
        "report_lines_zh": [
            f"施工通风计算：人员需风量 {Q1} m³/min、爆破排烟需风量 {Q2} m³/min、最小风速控制需风量 {Q3} m³/min、洞内同时运行内燃机械需风量 {Q4} m³/min（高海拔风量修正系数 {alt_k}），取最大值为 {Qmax} m³/min；按风管长 {L_m:g} m、漏风率计得风机风量 {Qfan} m³/min，空气密度 {rho} kg/m³，管路系统总阻力 {p_total} Pa"
            + (f"，小于所选风机额定全压 {fan_rated_pa:g} Pa，满足通风要求。" if fan_rated_pa else "。"),
        ],
        "ok": True,
        "source": src,
    }


def verify_drainage(cfg: dict) -> dict:
    src = req_src(cfg, "1.5施工排水")
    q_norm_d = float(cfg["normal_inflow_m3d"])
    q_max_d = float(cfg["max_inflow_m3d"])
    q_design_h = float(cfg.get("design_drain_m3h") or round((q_max_d / 24.0) * 1.20, 1))
    q_design_s = round(q_design_h / 3600.0, 4)

    phases = cfg.get("phases") or []
    if not phases:
        die("1.5施工排水必须提供 phases（单期或一期/二期排水方式、高差与污水处理去向）！")

    phase_results = []
    for ph in phases:
        pname = str(ph["name"]).strip()
        mode = str(ph["mode"]).strip()  # "pumping" or "gravity"
        station_cap = float(ph["treatment_capacity_m3h"])
        allow_staged = bool(ph.get("staged_or_emergency_overflow_explained", False))

        if mode == "pumping":
            static_h = float(ph.get("static_head_m", 0.0))
            pump_h = float(ph["pump_rated_head_m"])
            series_stages = max(1, int(ph.get("series_stages", 1)))
            if ph.get("single_stage_rated_head_m") is not None:
                single_h = float(ph["single_stage_rated_head_m"])
                total_rated_h = round(single_h * series_stages, 2)
                if abs(pump_h - total_rated_h) > max(0.5, total_rated_h * 0.05):
                    die(
                        f"排水阶段[{pname}] 扬程算术不闭合：单级额定扬程 {single_h:g}m × 串联级数 {series_stages} = {total_rated_h:g}m "
                        f"≠ 填报 pump_rated_head_m={pump_h:g}m！"
                    )
            if static_h > 0 and pump_h < static_h * 1.10:
                die(
                    f"排水阶段[{pname}] 水泵扬程严重不足：水泵额定扬程 {pump_h}m < 反坡静高差 {static_h}m × 1.10！"
                    f"低扬程小潜水泵顶不上长反坡高差，必须选用高扬程主排水泵或分级接力泵站！"
                )
            raw_inst = ph.get("installed_pump_count")
            raw_duty = ph.get("duty_pump_count")
            raw_stby = ph.get("standby_pump_count")
            if raw_inst is None and raw_duty is None and raw_stby is None:
                die(
                    f"排水阶段[{pname}] 缺少水泵台数结构化字段：必须提供 installed_pump_count、duty_pump_count 与 standby_pump_count！"
                )
            inst_cnt = int(raw_inst) if raw_inst is not None else None
            duty_cnt_i = int(raw_duty) if raw_duty is not None else None
            stby_cnt = int(raw_stby) if raw_stby is not None else None
            if inst_cnt is not None and duty_cnt_i is not None and stby_cnt is not None:
                if inst_cnt != duty_cnt_i + stby_cnt:
                    die(
                        f"排水阶段[{pname}] 水泵台数恒等式不闭合：installed_pump_count={inst_cnt} ≠ duty_pump_count={duty_cnt_i} + standby_pump_count={stby_cnt}！"
                    )
            elif inst_cnt is not None and duty_cnt_i is not None:
                stby_cnt = inst_cnt - duty_cnt_i
            elif duty_cnt_i is not None and stby_cnt is not None:
                inst_cnt = duty_cnt_i + stby_cnt
            elif inst_cnt is not None and stby_cnt is not None:
                duty_cnt_i = inst_cnt - stby_cnt
            else:
                die(
                    f"排水阶段[{pname}] 水泵台数信息不全：请至少提供 installed_pump_count、duty_pump_count、standby_pump_count 中的两项！"
                )
            if duty_cnt_i < 1 or stby_cnt < 0 or inst_cnt != duty_cnt_i + stby_cnt:
                die(
                    f"排水阶段[{pname}] 水泵台数非法：装机 {inst_cnt} 台、工作 {duty_cnt_i} 台、备用 {stby_cnt} 台（须满足工作≥1、备用≥0且装机=工作+备用）！"
                )
            if stby_cnt < 1 and not bool(ph.get("allow_no_standby", False)):
                die(
                    f"排水阶段[{pname}] 抽排水缺少备用泵：standby_pump_count={stby_cnt} < 1（若确无需备用请显式传 allow_no_standby=true）！"
                )
            duty_flow_h = float(ph["total_duty_pump_flow_m3h"])
            single_q = float(ph["single_pump_flow_m3h"]) if ph.get("single_pump_flow_m3h") is not None else None
            if single_q is not None and abs(duty_flow_h - single_q * duty_cnt_i) > 0.5:
                die(
                    f"排水阶段[{pname}] 工作泵排量算术矛盾：单台流量 {single_q:g} m³/h × 工作台数 {duty_cnt_i} = {single_q * duty_cnt_i:g} m³/h ≠ 输入工作泵总排量 {duty_flow_h:g} m³/h（严禁将备用泵计入同时工作流量）！"
                )
            if duty_flow_h < q_design_h:
                die(f"排水阶段[{pname}] 工作泵总排量 {duty_flow_h} m³/h < 设计最大排水流量 {q_design_h} m³/h！")

            pipes = ph.get("pipes") or []  # [{"label": "DN150污水管", "dn_mm": 150, "velocity_ms": 3.0}, ...]
            pipe_q_sum_s = 0.0
            pipe_details = []
            for pp in pipes:
                dn_m = float(pp["dn_mm"]) / 1000.0
                vel = float(pp.get("velocity_ms", 2.5))
                area = round(math.pi * ((dn_m / 2.0) ** 2), 4)
                qs = round(area * vel, 4)
                pipe_q_sum_s += qs
                pipe_details.append({"label": pp["label"], "dn_mm": pp["dn_mm"], "area_m2": area, "velocity_ms": vel, "capacity_m3s": qs})
            if pipes and pipe_q_sum_s < q_design_s * 0.98:
                die(f"排水阶段[{pname}] 管道总输水能力 {pipe_q_sum_s:.4f} m³/s < 设计流量 {q_design_s:.4f} m³/s！")
            if q_design_h > station_cap and not allow_staged:
                die(
                    f"排水阶段[{pname}] 前后自相矛盾：设计抽排流量 {q_design_h} m³/h > 接入污水处理站规模 {station_cap} m³/h，"
                    f"且未说明清污分流/洞内调蓄错峰/二期大站或应急引排分流措施！"
                )
            phase_results.append({
                "name": pname,
                "mode": "反坡抽排",
                "static_head_m": static_h,
                "pump_rated_head_m": pump_h,
                "installed_pump_count": inst_cnt,
                "duty_pump_count": duty_cnt_i,
                "standby_pump_count": stby_cnt,
                "single_pump_flow_m3h": single_q,
                "total_duty_pump_flow_m3h": duty_flow_h,
                "pipes": pipe_details,
                "pipes_total_capacity_m3s": round(pipe_q_sum_s, 4),
                "treatment_capacity_m3h": station_cap,
                "ok": True,
            })
        elif mode == "gravity":
            if station_cap < (q_max_d / 24.0) and not allow_staged:
                die(f"排水阶段[{pname}] 洞口污水处理站规模 {station_cap} m³/h < 最大涌水量小时值 {q_max_d/24.0:.1f} m³/h！")
            phase_results.append({
                "name": pname,
                "mode": "顺坡排水沟自流",
                "treatment_capacity_m3h": station_cap,
                "ok": True,
            })
        else:
            die(f"未知的排水 mode={mode}，仅支持 pumping 或 gravity")

    pump_lines = [
        f"阶段[{pr['name']}]：配置水泵 {pr['installed_pump_count']} 台（{pr['duty_pump_count']} 用 {pr['standby_pump_count']} 备）"
        + (f"，单台流量 {pr['single_pump_flow_m3h']:g} m³/h" if pr.get("single_pump_flow_m3h") is not None else "")
        + f"，工作泵总排量 {pr['total_duty_pump_flow_m3h']:g} m³/h，额定扬程 {pr['pump_rated_head_m']:g} m。"
        for pr in phase_results
        if pr.get("mode") == "反坡抽排"
    ]
    return {
        "normal_inflow_m3d": q_norm_d,
        "max_inflow_m3d": q_max_d,
        "design_drain_m3h": q_design_h,
        "design_drain_m3s": q_design_s,
        "phases": phase_results,
        "report_lines_zh": [
            f"施工排水计算：正常涌水量 {q_norm_d:g} m³/d、最大涌水量 {q_max_d:g} m³/d，设计排水能力 {q_design_h:g} m³/h（{q_design_s:.4f} m³/s）；各排水阶段水泵额定扬程、工作泵总排量、管道输水能力与污水处理规模均复算合格。",
            *pump_lines,
        ],
        "ok": True,
        "source": src,
    }


def verify_materials(cfg: dict) -> dict:
    """Deterministic material tonnage converter & excavation-row blocker."""
    out = {}
    for forbidden_row in (cfg.get("proposed_material_names") or []):
        if any(bad in forbidden_row for bad in ("石方洞挖", "土石方开挖", "土方明挖", "石方明挖")):
            die(f"表3.3-1 施工材料计划表严禁把开挖工程量项 [{forbidden_row}] 当成施工材料列入！")

    # Rebar bolts tonnage: N * L * (0.00617 * d^2) / 1000
    bolt_groups = cfg.get("rebar_bolts") or []
    by_dia = {}
    per_spec = []
    for b in bolt_groups:
        if not isinstance(b, dict) or "diameter_mm" not in b or "count" not in b or "length_m" not in b:
            die(f"materials.rebar_bolts 元素格式错误：{b!r}！必须为对象 {{\"diameter_mm\": 25, \"count\": 1000, \"length_m\": 4.5}}，无锚杆工程请省略 rebar_bolts。")
        d = int(b["diameter_mm"])
        cnt = int(b["count"])
        length_m = float(b["length_m"])
        unit_kg_m = 0.00617 * (d ** 2)
        tons = (cnt * length_m * unit_kg_m) / 1000.0
        by_dia[d] = round(by_dia.get(d, 0.0) + tons, 2)
        per_spec.append({
            "label": b.get("label", f"Φ{d} L={length_m}m"),
            "diameter_mm": d,
            "length_m": length_m,
            "count": cnt,
            "tons": round(tons, 2),
        })
    out["bolt_rebar_per_spec"] = per_spec
    out["bolt_rebar_tonnage_by_diameter_mm"] = by_dia

    # Prestressed anchor cable strand tonnage: bundles * strands * (hole_depth + working_extra_m) * 1.101 / 1000
    cable_groups = cfg.get("anchor_cables") or []
    strand_tons = 0.0
    for cb in cable_groups:
        bundles = int(cb["bundles"])
        strands = int(cb["strands_per_bundle"])
        cut_len_m = float(cb["hole_depth_m"]) + float(cb.get("working_extra_m", 1.5))
        unit_kg_m = float(cb.get("strand_unit_kg_m", 1.101))
        strand_tons += (bundles * strands * cut_len_m * unit_kg_m) / 1000.0
    if cable_groups:
        out["anchor_strand_total_tons"] = round(strand_tons, 2)

    return out


def verify_geometry(cfg: dict) -> dict:
    """
    空间几何与分层闭合校验（纯正交投影公理与凸包几何不变式，零经验魔数）：
    1. 正交投影视图公理：纵剖面/纵断面不投影横断面跨度 span_width_m；
    2. 高程—总高—分层层高代数恒等闭合；
    3. 全宽分层断面面积—外接包络框几何相容检查（拦截误填跨度或未声明的新旧断面混用）。
    """
    src = req_src(cfg, "空间几何台账[geometry]")
    if re.search(r"纵剖|纵断", src) and not re.search(r"横断|横剖|平面|分层断面", src):
        die(
            f"正交投影视图公理拦截：span_width_m 来源「{src}」仅为纵剖/纵断面，"
            "纵剖面不投影横断面跨度 B，必须从横断面图或三维尺寸说明取值！"
        )

    span_w = cfg.get("span_width_m")
    if span_w is None or float(span_w) <= 0:
        die("空间几何台账[geometry] 缺少有效正数 span_width_m（主结构横断面开挖跨度/宽度 m）")
    span_w_f = float(span_w)

    alt_legacy_raw = cfg.get("alt_legacy_span_width_m")
    alt_legacy_f = float(alt_legacy_raw) if alt_legacy_raw not in (None, "") else None
    legacy_note = str(cfg.get("legacy_span_note") or "").strip()

    top_el = cfg.get("top_el_m")
    bot_el = cfg.get("bottom_el_m")
    tot_h = cfg.get("total_height_m")
    if top_el is not None and bot_el is not None:
        top_f, bot_f = float(top_el), float(bot_el)
        if top_f <= bot_f:
            die(f"高程矛盾：top_el_m ({top_f}) 必须大于 bottom_el_m ({bot_f})！")
        el_diff = round(top_f - bot_f, 3)
        if tot_h is not None and abs(el_diff - float(tot_h)) > 0.08:
            die(
                f"高程—总高不闭合：EL{top_f} - EL{bot_f} = {el_diff} m != total_height_m ({float(tot_h)} m)！"
            )
        if tot_h is None:
            tot_h = el_diff
    tot_h_f = float(tot_h) if tot_h is not None else None

    layer_checks = []
    main_h_sum = 0.0
    main_cnt = 0
    for idx, ly in enumerate(cfg.get("layers") or []):
        lname = str(ly.get("name") or f"层{idx+1}").strip()
        lh = float(ly["height_m"])
        if lh <= 0:
            die(f"分层[{lname}] 层高 height_m 必须为正数！")
        if ly.get("top_el_m") is not None and ly.get("bottom_el_m") is not None:
            lt, lb = float(ly["top_el_m"]), float(ly["bottom_el_m"])
            if abs((lt - lb) - lh) > 0.08:
                die(
                    f"分层[{lname}] 高程与层高不闭合：EL{lt} - EL{lb} = {round(lt - lb, 3)} m != height_m ({lh} m)！"
                )
        is_sub = bool(ly.get("is_sublayer_or_bench", False))
        if not is_sub:
            main_h_sum += lh
            main_cnt += 1

        sec_type = str(ly.get("section_type") or cfg.get("section_type") or "arch").strip().lower()
        area_val = ly.get("excav_area_m2")
        mean_w = None
        fill_ratio = None
        ref_w = span_w_f
        if bool(ly.get("full_width", False)) and area_val not in (None, "") and float(area_val) > 0:
            area_f = float(area_val)
            uses_leg = bool(ly.get("area_uses_legacy_span", False))
            if uses_leg:
                if alt_legacy_f is None or alt_legacy_f <= 0 or not legacy_note:
                    die(
                        f"分层[{lname}] 声明 area_uses_legacy_span=true，但缺少 alt_legacy_span_width_m 或 legacy_span_note 新旧跨度说明！"
                    )
                ref_w = alt_legacy_f
            mean_w = round(area_f / lh, 2)
            fill_ratio = round(area_f / (ref_w * lh), 3)
            if sec_type not in ("trapezoidal", "composite_irregular") and not (0.55 <= fill_ratio <= 1.12):
                die(
                    f"几何包络不相容拦截：分层[{lname}] 全宽断面面积 {area_f} m² ÷ 层高 {lh} m → 等效平均宽 {mean_w} m，"
                    f"相对参考跨度 {ref_w} m 的外接矩形填充率为 {fill_ratio}（超出合理几何界 [0.55, 1.12]）！"
                    "请排查是否误将洞高/纵向柱距填作跨度，或旧版参数表断面与新版施工图混用未声明！"
                )
        layer_checks.append({
            "name": lname,
            "height_m": lh,
            "is_sublayer_or_bench": is_sub,
            "full_width": bool(ly.get("full_width", False)),
            "excav_area_m2": float(area_val) if area_val not in (None, "") else None,
            "ref_span_width_m": ref_w,
            "mean_width_m": mean_w,
            "bbox_fill_ratio": fill_ratio,
            "ok": True,
        })

    if bool(cfg.get("check_total_height_closure", True)) and tot_h_f is not None and main_cnt > 0 and abs(main_h_sum - tot_h_f) > 0.12:
        die(
            f"分层总高不闭合：主分层层高之和 {round(main_h_sum, 3)} m != total_height_m ({tot_h_f} m)！"
        )

    return {
        "span_width_m": span_w_f,
        "alt_legacy_span_width_m": alt_legacy_f,
        "legacy_span_note": legacy_note,
        "length_m": float(cfg["length_m"]) if cfg.get("length_m") not in (None, "") else None,
        "top_el_m": float(top_el) if top_el is not None else None,
        "bottom_el_m": float(bot_el) if bot_el is not None else None,
        "total_height_m": tot_h_f,
        "main_layers_height_sum_m": round(main_h_sum, 3),
        "layers": layer_checks,
        "source": src,
        "ok": True,
    }


def selftest() -> int:
    sample = {
        "cycles": {
            "items": [
                {
                    "id": "c_III", "name": "Ⅰ层Ⅲ类半幅", "advance_m": 3.0, "area_m2": 92.92, "hole_count": 189, "charge_kg": 279.04,
                    "operations": [
                        {"name": "测量放线", "hours": 1.0}, {"name": "钻孔", "hours": 5.0}, {"name": "装药爆破", "hours": 2.0},
                        {"name": "通风散烟", "hours": 1.0}, {"name": "安全处理", "hours": 1.0}, {"name": "出渣", "hours": 5.0},
                        {"name": "围岩支护", "hours": 6.0}, {"name": "清底", "hours": 1.0}
                    ],
                    "override_daily_advance_m": 3.0,
                    "effective_month_days": 30,
                    "source": "selftest-cycle"
                }
            ],
            "schedule_checks": [
                {"name": "Ⅰ-1半幅", "length_m": 136.45, "target_days": 85, "concurrent_faces": 1.0, "cycle_id": "c_III"}
            ]
        },
        "air": {
            "station_location": "洞内集中供风站",
            "station_capacity_m3min": 144.0,
            "tools": [{"name": "YT-28手风钻", "count": 48, "unit_air_m3min": 3.0, "k1_simultaneous": 0.7, "k2_wear": 1.15, "k3_leak": 1.1}],
            "source": "selftest-air"
        },
        "water": {
            "adopted_main_pipe_dn_mm": 100,
            "pipe_velocity_ms": 2.0,
            "k1_loss": 1.1, "k2_uneven": 1.35,
            "items": [{"name": "YT-28风钻", "count": 18, "quota_L_per_h": 270}, {"name": "双臂凿岩台车", "count": 1, "quota_L_per_h": 1200}],
            "source": "selftest-water"
        },
        "power": {
            "scope_verified_from_text_table": True,
            "is_underground_workface": True,
            "substation_desc": "通风兼安全洞与6#支洞交岔口3#变配电站",
            "installed_transformer_kva": 2400.0,
            "motors_kw": [{"name": "双臂台车及喷锚排水设备", "count": 1, "kw": 260.0}],
            "welders_kva": 60.0,
            "outdoor_light_kw": 30.0,
            "source": "selftest-power"
        },
        "ventilation": {
            "duct_length_m": 1700.0,
            "min_access_channel_length_m": 1450.0,
            "duct_diameter_m": 1.8,
            "max_people": 40,
            "excav_area_m2": 64.0,
            "blast_charge_kg": 200.0,
            "smoke_throw_m": 150.0,
            "smoke_time_min": 30.0,
            "v_min_ms": 0.3,
            "diesel_total_kw": 1005.0,
            "diesel_utilization": 1.0,
            "air_per_kw_m3min": 4.0,
            "approved_fan_flow_m3min": 4500.0,
            "allow_oversize_duct": True,
            "approved_h_fric_pa": 2712.0,
            "source": "selftest-vent"
        },
        "drainage": {
            "normal_inflow_m3d": 1976.0,
            "max_inflow_m3d": 4348.0,
            "design_drain_m3h": 200.0,
            "phases": [
                {
                    "name": "一期通风兼安全洞反坡抽排",
                    "mode": "pumping",
                    "static_head_m": 86.0,
                    "pump_rated_head_m": 105.0,
                    "installed_pump_count": 2,
                    "duty_pump_count": 1,
                    "standby_pump_count": 1,
                    "single_pump_flow_m3h": 240.0,
                    "total_duty_pump_flow_m3h": 240.0,
                    "pipes": [
                        {"label": "DN150污水管", "dn_mm": 150, "velocity_ms": 3.0},
                        {"label": "DN100清水管", "dn_mm": 100, "velocity_ms": 3.0}
                    ],
                    "treatment_capacity_m3h": 100.0,
                    "staged_or_emergency_overflow_explained": True
                },
                {
                    "name": "二期进厂交通洞顺坡自流",
                    "mode": "gravity",
                    "treatment_capacity_m3h": 600.0
                }
            ],
            "source": "selftest-drainage"
        },
        "materials": {
            "proposed_material_names": ["系统砂浆锚杆钢筋", "预应力钢绞线"],
            "rebar_bolts": [
                {"diameter_mm": 28, "count": 1940, "length_m": 5.0},
                {"diameter_mm": 28, "count": 1935, "length_m": 7.0},
                {"diameter_mm": 28, "count": 428, "length_m": 6.0},
                {"diameter_mm": 25, "count": 704, "length_m": 4.5}
            ],
            "anchor_cables": [
                {"bundles": 63, "strands_per_bundle": 13, "hole_depth_m": 20.0, "working_extra_m": 1.5},
                {"bundles": 65, "strands_per_bundle": 13, "hole_depth_m": 25.0, "working_extra_m": 1.5},
                {"bundles": 9, "strands_per_bundle": 10, "hole_depth_m": 20.0, "working_extra_m": 1.5},
                {"bundles": 8, "strands_per_bundle": 10, "hole_depth_m": 25.0, "working_extra_m": 1.5}
            ]
        },
        "calc_audit": {
            "support_frame_audit": {
                "member_profile": "I18",
                "effective_length_mm": 2000.0,
                "area_mm2": 3060.0,
                "gyration_radius_mm": 73.7,
                "section_modulus_mm3": 185000.0,
                "moment_of_inertia_mm4": 16600000.0,
                "dead_load_kn_per_m": 4.0,
                "live_load_kn_per_m": 6.0,
                "line_load_kn_per_m": 14.2,
                "service_line_load_kn_per_m": 10.0,
                "beam_span_mm": 3000.0,
                "allow_stress_mpa": 215.0,
                "deflection_limit_ratio": 250.0
            },
            "crane_load_chart_audit": {
                "case_name": "典型构件吊装",
                "chart_rows": [
                    {"radius_m": 6.0, "rated_t": 25.0},
                    {"radius_m": 8.0, "rated_t": 18.0},
                    {"radius_m": 10.0, "rated_t": 13.0}
                ],
                "member_weight_t": 6.0,
                "rigging_weight_t": 0.5,
                "load_factor": 1.1,
                "working_rated_t": 13.0,
                "min_safety_factor": 1.25
            }
        }
    }
    geom_ok = verify_geometry({
        "span_width_m": 10.0,
        "alt_legacy_span_width_m": 12.0,
        "legacy_span_note": "新版施工图断面缩窄至10.0m，旧参数表仍按12.0m测算",
        "top_el_m": 530.0,
        "bottom_el_m": 500.0,
        "total_height_m": 30.0,
        "layers": [
            {"name": "L1", "height_m": 8.0, "top_el_m": 530.0, "bottom_el_m": 522.0, "full_width": True, "excav_area_m2": 82.0, "area_uses_legacy_span": True},
            {"name": "L2", "height_m": 6.0, "top_el_m": 522.0, "bottom_el_m": 516.0},
            {"name": "L3", "height_m": 5.0, "top_el_m": 516.0, "bottom_el_m": 511.0},
            {"name": "L4", "height_m": 5.0, "top_el_m": 511.0, "bottom_el_m": 506.0},
            {"name": "L5", "height_m": 6.0, "top_el_m": 506.0, "bottom_el_m": 500.0},
        ],
        "source": "分层横断面图",
    })
    geom_bad_caught = False
    try:
        verify_geometry({
            "span_width_m": 22.0,
            "layers": [{"name": "L1", "height_m": 6.0, "full_width": True, "excav_area_m2": 58.0}],
            "source": "横断面图",
        })
    except SystemExit as exc:
        geom_bad_caught = (exc.code == 2)
    if not geom_bad_caught:
        die("selftest 失败：verify_geometry 未拦截几何包络不相容样例！")
    res = {
        "geometry": geom_ok,
        "geometry_negative_caught": geom_bad_caught,
        "cycles": verify_cycles(sample["cycles"]),
        "air": verify_air(sample["air"]),
        "water": verify_water(sample["water"]),
        "power": verify_power(sample["power"]),
        "ventilation": verify_ventilation(sample["ventilation"]),
        "drainage": verify_drainage(sample["drainage"]),
        "materials": verify_materials(sample["materials"]),
        "calc_audit": verify_calc_audit(sample["calc_audit"]),
    }
    print(json.dumps({"selftest": "PASS", "sample_results": res}, ensure_ascii=False, indent=2))
    return 0


# Standard GB/T 706 & GB/T 11263 hot-rolled section property reference: (A_mm2, ix_mm, Wx_mm3, Ix_mm4)
STANDARD_STEEL_SECTIONS = {
    "I10": (1430.0, 41.2, 49000.0, 2.45e6),
    "I12.6": (1810.0, 51.4, 77500.0, 4.88e6),
    "I14": (2150.0, 57.6, 102000.0, 7.12e6),
    "I16": (2610.0, 65.8, 141000.0, 1.13e7),
    "I18": (3060.0, 73.7, 185000.0, 1.66e7),
    "I20A": (3550.0, 81.9, 237000.0, 2.37e7),
    "I20B": (3960.0, 80.1, 250000.0, 2.50e7),
    "I22A": (4200.0, 90.0, 309000.0, 3.40e7),
    "I22B": (4650.0, 88.2, 323000.0, 3.55e7),
    "I25A": (4850.0, 102.0, 402000.0, 5.02e7),
    "I25B": (5360.0, 100.0, 423000.0, 5.28e7),
    "I28A": (5550.0, 113.0, 508000.0, 7.11e7),
    "I28B": (6110.0, 111.0, 534000.0, 7.48e7),
    "I32A": (6710.0, 129.0, 692000.0, 1.11e8),
    "I32B": (7360.0, 127.0, 726000.0, 1.16e8),
    "I36A": (7640.0, 144.0, 875000.0, 1.58e8),
    "I36B": (8370.0, 142.0, 919000.0, 1.65e8),
    "I40A": (8610.0, 159.0, 1090000.0, 2.17e8),
    "I40B": (9400.0, 157.0, 1140000.0, 2.28e8),
    "I45A": (10240.0, 178.0, 1430000.0, 3.22e8),
    "I45B": (11100.0, 176.0, 1500000.0, 3.38e8),
    "I50A": (11900.0, 197.0, 1860000.0, 4.65e8),
    "I56A": (13500.0, 219.0, 2340000.0, 6.56e8),
    "I63A": (15400.0, 245.0, 2970000.0, 9.37e8),
    "[8": (1020.0, 31.3, 25300.0, 1.01e6),
    "[10": (1270.0, 39.5, 39700.0, 1.98e6),
    "[12.6": (1570.0, 49.9, 62100.0, 3.91e6),
    "[14A": (1850.0, 55.4, 80500.0, 5.64e6),
    "[16A": (2200.0, 63.3, 108000.0, 8.66e6),
    "[18A": (2570.0, 71.1, 141000.0, 1.27e7),
    "[20A": (2880.0, 79.1, 178000.0, 1.78e7),
    "[22A": (3180.0, 87.0, 218000.0, 2.39e7),
    "[25A": (3490.0, 98.4, 270000.0, 3.37e7),
    "[28A": (4010.0, 109.0, 342000.0, 4.78e7),
    "[32A": (4850.0, 123.0, 456000.0, 7.29e7),
    "[36A": (6080.0, 136.0, 628000.0, 1.13e8),
    "[40A": (7500.0, 150.0, 838000.0, 1.68e8),
    "HM300X200": (7100.0, 126.0, 756000.0, 1.11e8),
    "HM350X250": (9950.0, 148.0, 1250000.0, 2.12e8),
    "HM400X300": (13300.0, 170.0, 1980000.0, 3.79e8),
    "HW200X200": (6350.0, 86.2, 472000.0, 4.72e7),
    "HW250X250": (9140.0, 108.0, 867000.0, 1.07e8),
    "HW300X300": (11800.0, 130.0, 1360000.0, 2.02e8),
    "HN300X150": (4680.0, 124.0, 481000.0, 7.21e7),
    "HN350X175": (6290.0, 146.0, 771000.0, 1.35e8),
    "HN400X200": (8340.0, 168.0, 1180000.0, 2.35e8),
}


def _normalize_steel_key(raw: str) -> str:
    s = re.sub(r"\s+", "", str(raw or "").upper()).replace("×", "X").replace("*", "X").replace("号工字钢", "").replace("工字钢", "")
    m_i = re.match(r"^(I\d+(?:\.\d+)?[ABC]?)", s)
    if m_i:
        return m_i.group(1)
    m_ib = re.match(r"^(\d+(?:\.\d+)?[ABC]?)$", s)
    if m_ib and ("I" + m_ib.group(1)) in STANDARD_STEEL_SECTIONS:
        return "I" + m_ib.group(1)
    m_c = re.match(r"^(\[\d+(?:\.\d+)?[ABC]?)", s.replace("槽钢", ""))
    if m_c:
        return m_c.group(1)
    m_h = re.match(r"^(H[MWN]\d+X\d+)", s)
    if m_h:
        return m_h.group(1)
    return ""


def verify_calc_audit(cfg: dict) -> dict:
    """
    48号文附件计算书与起重机性能表独立体检模块：
    1. support_frame_audit: 核对 GB/T 706 / GB/T 11263 标准型钢表 + 复算长细比/抗弯/挠度；
    2. crane_load_chart_audit: 校验同臂长下额定起重量严格单调不增，并校核全工况安全裕度 K >= min_K。
    """
    out: dict = {"ok": True}
    if cfg.get("support_frame_audit"):
        sf = cfg["support_frame_audit"]
        member_profile = str(sf.get("member_profile") or "")
        l0_mm = float(sf["effective_length_mm"])
        radius_i_mm = float(sf["gyration_radius_mm"])
        area_mm2 = float(sf["area_mm2"]) if sf.get("area_mm2") is not None else None
        W_mm3 = float(sf["section_modulus_mm3"])
        I_mm4 = float(sf["moment_of_inertia_mm4"])
        sec_key = _normalize_steel_key(member_profile)
        if sec_key in STANDARD_STEEL_SECTIONS:
            ref_a, ref_i, ref_w, ref_ix = STANDARD_STEEL_SECTIONS[sec_key]
            bad_props = []
            if abs(radius_i_mm - ref_i) / ref_i > 0.15:
                bad_props.append(f"i={radius_i_mm:g}mm(标准{ref_i:g}mm)")
            if abs(W_mm3 - ref_w) / ref_w > 0.15:
                bad_props.append(f"W={W_mm3:g}mm³(标准{ref_w:g}mm³)")
            if abs(I_mm4 - ref_ix) / ref_ix > 0.15:
                bad_props.append(f"I={I_mm4:g}mm⁴(标准{ref_ix:g}mm⁴)")
            if area_mm2 is not None and abs(area_mm2 - ref_a) / ref_a > 0.15:
                bad_props.append(f"A={area_mm2:g}mm²(标准{ref_a:g}mm²)")
            if bad_props:
                die(f"型钢截面参数偏差拦截（GB/T 706/11263 标准库）：[{member_profile}] {', '.join(bad_props)}，严禁抄入失真参数！")
        lam_limit = float(sf.get("slenderness_limit", 150.0))
        lam_calc = round(l0_mm / max(radius_i_mm, 0.01), 2)
        if lam_calc > lam_limit:
            die(f"计算书体检拦截[长细比超限]：λ = {l0_mm}/{radius_i_mm} = {lam_calc} > 限值 [{lam_limit}]！")
        # Derive ULS/SLS line loads purely via dimensional identity: 1 kN/m === 1000 N / 1000 mm === 1.0 N/mm
        has_parts = (sf.get("dead_load_kn_per_m") is not None) or (sf.get("live_load_kn_per_m") is not None)
        q_uls_parts = None
        q_sls_parts = None
        if has_parts:
            g_dead = float(sf.get("dead_load_kn_per_m", 0.0))
            q_live = float(sf.get("live_load_kn_per_m", 0.0))
            gamma_d = float(sf.get("gamma_dead", 1.3))
            gamma_l = float(sf.get("gamma_live", 1.5))
            q_uls_parts = round(gamma_d * g_dead + gamma_l * q_live, 4)
            q_sls_parts = round(g_dead + q_live, 4)

        has_kn = sf.get("line_load_kn_per_m") is not None
        has_nmm = sf.get("line_load_n_per_mm") is not None
        if has_kn and has_nmm:
            if abs(float(sf["line_load_kn_per_m"]) - float(sf["line_load_n_per_mm"])) > 1e-3:
                die(
                    f"计算书体检拦截[线荷载量纲换算矛盾]：line_load_kn_per_m={sf['line_load_kn_per_m']} "
                    f"与 line_load_n_per_mm={sf['line_load_n_per_mm']} 不相等（物理恒等式 1 kN/m ≡ 1 N/mm）！"
                )
            q_uls = float(sf["line_load_kn_per_m"])
        elif has_kn:
            q_uls = float(sf["line_load_kn_per_m"])
        elif has_nmm:
            q_uls = float(sf["line_load_n_per_mm"])
        elif q_uls_parts is not None:
            q_uls = q_uls_parts
        else:
            die("计算书体检拦截[缺失线荷载]：support_frame_audit 须提供 line_load_kn_per_m 或分项荷载 dead_load_kn_per_m/live_load_kn_per_m！")

        if q_uls_parts is not None and (has_kn or has_nmm) and abs(q_uls - q_uls_parts) > max(0.05 * q_uls_parts, 1e-3):
            die(
                f"计算书体检拦截[分项荷载与总荷载不闭合]：γ_G×G+γ_Q×Q={q_uls_parts:g} kN/m ≠ 填报线荷载 {q_uls:g} kN/m！"
            )
        if q_uls <= 0:
            die(f"计算书体检拦截[线荷载非法]：设计线荷载 q_uls={q_uls:g} kN/m 必须大于 0！")

        has_sls_kn = sf.get("service_line_load_kn_per_m") is not None
        has_sls_nmm = sf.get("service_line_load_n_per_mm") is not None
        if has_sls_kn and has_sls_nmm and abs(float(sf["service_line_load_kn_per_m"]) - float(sf["service_line_load_n_per_mm"])) > 1e-3:
            die(
                f"计算书体检拦截[正常使用线荷载量纲矛盾]：service_line_load_kn_per_m={sf['service_line_load_kn_per_m']} "
                f"与 service_line_load_n_per_mm={sf['service_line_load_n_per_mm']} 不相等（1 kN/m ≡ 1 N/mm）！"
            )
        if has_sls_kn:
            q_sls = float(sf["service_line_load_kn_per_m"])
        elif has_sls_nmm:
            q_sls = float(sf["service_line_load_n_per_mm"])
        elif q_sls_parts is not None:
            q_sls = q_sls_parts
        else:
            q_sls = q_uls
        span_mm = float(sf["beam_span_mm"])
        E_mpa = float(sf.get("E_mpa", 206000.0))
        f_allow = float(sf["allow_stress_mpa"])
        w_limit_ratio = float(sf.get("deflection_limit_ratio", 250.0))
        # ULS strength uses q_uls; SLS deflection uses q_sls (defaults to q_uls if omitted)
        M_nmm = q_uls * (span_mm ** 2) / 8.0
        sigma_mpa = round(M_nmm / max(W_mm3, 0.01), 2)
        w_mm = round(5.0 * q_sls * (span_mm ** 4) / (384.0 * E_mpa * max(I_mm4, 0.01)), 3)
        w_allow_mm = round(span_mm / w_limit_ratio, 3)
        if sigma_mpa > f_allow:
            die(f"计算书体检拦截[抗弯应力超限]：σ = {sigma_mpa} MPa > [f] = {f_allow} MPa！")
        if w_mm > w_allow_mm:
            die(f"计算书体检拦截[挠度超限]：w = {w_mm} mm > L/{int(w_limit_ratio)} = {w_allow_mm} mm！")
        out["support_frame_audit"] = {
            "member_profile": member_profile,
            "lambda": lam_calc,
            "lambda_limit": lam_limit,
            "q_uls_n_per_mm": q_uls,
            "q_sls_n_per_mm": q_sls,
            "sigma_mpa": sigma_mpa,
            "allow_stress_mpa": f_allow,
            "deflection_mm": w_mm,
            "allow_deflection_mm": w_allow_mm,
            "formula_display": (
                f"λ = {l0_mm}/{radius_i_mm} = {lam_calc} <= {lam_limit}; "
                f"M_ULS = {q_uls}×{span_mm}²/8 = {round(M_nmm, 1)} N·mm, σ = {sigma_mpa} MPa <= {f_allow} MPa; "
                f"w_SLS = 5×{q_sls}×{span_mm}⁴/(384×{E_mpa}×{I_mm4}) = {w_mm} mm <= {w_allow_mm} mm"
            ),
            "ok": True,
        }
    if cfg.get("crane_load_chart_audit"):
        cr = cfg["crane_load_chart_audit"]
        rows = sorted(cr.get("chart_rows") or [], key=lambda x: float(x["radius_m"]))
        anomalies = []
        for prev, curr in zip(rows, rows[1:], strict=False):
            if float(curr["rated_t"]) > float(prev["rated_t"]) + 1e-6:
                anomalies.append(
                    f"幅度 {prev['radius_m']}m 额定 {prev['rated_t']}t → {curr['radius_m']}m 反增至 {curr['rated_t']}t（疑似抄表跳变错行！）"
                )
        if anomalies:
            die(f"起重性能表体检拦截[单调性异常]：{'; '.join(anomalies)}")
        def _eval_hoist_case(label: str, c_obj: dict) -> dict:
            lf = float(c_obj.get("load_factor", 1.0))
            q_raw = float(c_obj.get("member_weight_t", 0.0)) + float(c_obj.get("rigging_weight_t", 0.0))
            q_design = round(q_raw * lf, 3)
            q_rated = float(c_obj.get("working_rated_t", 0.0))
            mk = float(c_obj.get("min_safety_factor", cr.get("min_safety_factor", 1.25)))
            if q_design > 0 and q_rated > 0:
                kv = round(q_rated / q_design, 3)
                if kv < mk:
                    die(
                        f"起重性能表体检拦截[吊装安全裕度不足:{label}]："
                        f"K = {q_rated}/({q_raw}×{lf}) = {kv} < {mk}！必须升级起重机吨位或缩小回转半径重算！"
                    )
                return {
                    "name": label,
                    "raw_load_t": round(q_raw, 3),
                    "load_factor": lf,
                    "design_load_t": q_design,
                    "working_rated_t": q_rated,
                    "safety_factor_K": kv,
                    "min_K": mk,
                    "formula_display": f"{label}: K = {q_rated} / ({round(q_raw, 3)} × {lf}) = {kv} >= {mk}",
                    "ok": True,
                }
            return {"name": label, "ok": True}

        main_res = _eval_hoist_case(str(cr.get("case_name") or "主吊工况"), cr)
        extra_res = []
        for idx_ec, ec in enumerate(cr.get("extra_cases") or [], 1):
            extra_res.append(_eval_hoist_case(str(ec.get("name") or f"附加工况{idx_ec}"), ec))
        cr_out = {"anomalies": [], "ok": True}
        cr_out.update(main_res)
        if extra_res:
            cr_out["extra_cases"] = extra_res
        out["crane_load_chart_audit"] = cr_out
    return out


def verify_concurrent_workfaces(cfg: dict, receipts: dict) -> dict | None:
    """Ensure air/ventilation scale covers peak concurrent workfaces N declared in schedule/topology."""
    n_faces = int(cfg.get("concurrent_workfaces", 1))
    if n_faces <= 1:
        return None
    checks = {"concurrent_workfaces": n_faces, "ok": True}
    if "ventilation" in receipts:
        fans = int((cfg.get("ventilation") or {}).get("installed_fan_sets", 1))
        if fans < n_faces and not (cfg.get("ventilation") or {}).get("shared_duct_for_multi_faces", False):
            die(
                f"多工作面资源脱节拦截：进度计划存在 {n_faces} 个并行工作面，"
                f"但通风配置仅 {fans} 套独立通风机组（且未声明共风管分风核算）！"
            )
        checks["ventilation_fan_sets"] = fans
    if "air" in receipts:
        drills_per_face = int((cfg.get("air") or {}).get("drills_per_face", 0))
        total_drills = sum(int(t.get("count", 0)) for t in (cfg.get("air") or {}).get("tools") or [])
        if drills_per_face > 0 and total_drills < drills_per_face * n_faces:
            die(
                f"多工作面供风钻机脱节拦截：{n_faces} 个并行面 × 每面 {drills_per_face} 台 = {drills_per_face * n_faces} 台，"
                f"大于供风表实配总台数 {total_drills} 台！"
            )
        checks["total_air_tools"] = total_drills
    return checks


def main() -> None:
    ap = argparse.ArgumentParser(description="全工程通用施工方案确定性计算与物理边界防呆校验器")
    ap.add_argument("--input", help="输入 JSON 路径")
    ap.add_argument("--out", help="输出回执 JSON 路径")
    ap.add_argument("--selftest", action="store_true", help="运行内置物理防呆回归自检")
    args = ap.parse_args()

    if args.selftest:
        sys.exit(selftest())
    if not args.input:
        die("必须提供 --input <json> 或 --selftest")

    cfg = json.loads(Path(args.input).read_text(encoding="utf-8"))
    receipts = {"ok": True}
    if "geometry" in cfg:
        receipts["geometry"] = verify_geometry(cfg["geometry"])
    if "cycles" in cfg:
        receipts["cycles"] = verify_cycles(cfg["cycles"])
    if "air" in cfg:
        receipts["air"] = verify_air(cfg["air"], cfg.get("power"))
    if "water" in cfg:
        receipts["water"] = verify_water(cfg["water"])
    if "power" in cfg:
        receipts["power"] = verify_power(cfg["power"], cfg.get("air"))
    if "ventilation" in cfg:
        receipts["ventilation"] = verify_ventilation(cfg["ventilation"])
    if "drainage" in cfg:
        receipts["drainage"] = verify_drainage(cfg["drainage"])
    if "materials" in cfg:
        receipts["materials"] = verify_materials(cfg["materials"])
    if "calc_audit" in cfg:
        receipts["calc_audit"] = verify_calc_audit(cfg["calc_audit"])
    cw_chk = verify_concurrent_workfaces(cfg, receipts)
    if cw_chk is not None:
        receipts["concurrent_workfaces_check"] = cw_chk

    if args.out:
        out_p = Path(args.out)
        out_p.parent.mkdir(parents=True, exist_ok=True)
        out_p.write_text(json.dumps(receipts, ensure_ascii=False, indent=2), encoding="utf-8")
    print(json.dumps(receipts, ensure_ascii=False, indent=2))


if __name__ == "__main__":
    main()
