#!/usr/bin/env python3
# -*- coding: utf-8 -*-
"""岩土与地质灾害治理可研：稳定系数判定、分项工程量与投资校核（fsr-geotech 配套）。

三个模式：
  --fs     给安全等级与各工况稳定系数，判是否达标
  --qty    给分项工程量与单价，汇总投资并校核单位治理成本
  --dir    扫章节 Markdown，检查 10 项必答内容

用法：
    python fsr_geotech_check.py --fs --level 二级 --natural 1.12 --storm 0.96 --quake 1.03
    python fsr_geotech_check.py --qty qty.json
    python fsr_geotech_check.py --dir <工程目录>
    python fsr_geotech_check.py --template > qty.json

退出码：0 = 通过；1 = 有告警/不达标；2 = 参数错误
"""
import argparse
import glob
import json
import os
import re
import sys

# 安全等级 → (天然, 暴雨, 地震) 要求值
FS_REQ = {
    "一级": (1.35, 1.25, 1.15),
    "二级": (1.30, 1.20, 1.10),
    "三级": (1.25, 1.15, 1.05),
}

# 分项单价参考（元/单位，经验区间，须以当地造价信息校核）
UNIT_PRICE = {
    "削坡土方": (25, 55, "m³"),
    "削坡石方": (60, 120, "m³"),
    "抗滑桩": (2500, 4500, "m³"),
    "桩钢筋": (4500, 5500, "t"),
    "锚索": (300, 600, "m"),
    "锚杆": (150, 350, "m"),
    "格构梁": (400, 700, "m²"),
    "护坡": (120, 350, "m²"),
    "截水沟": (300, 600, "m"),
    "排水沟": (200, 450, "m"),
    "拦挡坝": (500, 1200, "m³"),
    "排导槽": (600, 1200, "m³"),
    "主动防护网": (120, 260, "m²"),
    "被动防护网": (400, 900, "m²"),
    "注浆充填": (180, 420, "m³"),
    "监测": (8000, 25000, "点"),
}

# 单位治理成本区间（按滑动体体积，元/m³）
UNIT_COST = {
    "滑坡": (300, 1200),
    "崩塌": None,          # 按坡面面积计，另判
    "泥石流": None,
}

CHECKS = [
    ("三工况稳定性", [r"暴雨", r"地震"], "只算天然工况不能支撑治理必要性"),
    ("安全等级", [r"一级|二级|三级", r"安全等级"], "未定安全等级，安全系数无判据"),
    ("抗剪强度来源", [r"饱和", r"试验|快剪|三轴"], "须说明天然/饱和值与试验来源"),
    ("滑面依据", [r"钻孔|ZK\d|勘察|测斜|裂缝"], "滑面位置须有勘察依据"),
    ("威胁对象", [r"户|人\s*\d|人口|房屋|耕地"], "威胁对象须量化（户/人/财产）"),
    ("方案比选", [r"比选|方案比较"], "治理方案须 ≥2 方案比选"),
    ("避险搬迁", [r"搬迁|避让"], "搬迁应作为独立方案参与比选"),
    ("工程量计算", [r"断面|方量|工程量"], "工程量须按断面法算，不许按比例估"),
    ("土石方分开", [r"土方", r"石方"], "土石方须分列，单价差 2–3 倍"),
    ("监测闭环", [r"阈值|预警", r"处置|撤离|响应"], "监测须含阈值与处置流程"),
]


def f(x):
    try:
        return float(x)
    except (TypeError, ValueError):
        return None


def check_fs(level, nat, storm, quake):
    if level not in FS_REQ:
        print(f"[ERROR] --level 须为 一级/二级/三级，收到「{level}」")
        return 2
    req = FS_REQ[level]
    got = [("天然", nat), ("暴雨", storm), ("地震", quake)]
    print("=" * 62)
    print(f"稳定系数判定　安全等级：{level}")
    print("=" * 62)
    print(f"  {'工况':<8}{'计算值':>10}{'要求值':>10}{'富余':>10}  判定")
    ok_all, bad = True, []
    for (name, v), r in zip(got, req):
        if v is None:
            print(f"  {name:<8}{'未提供':>10}{r:>10.2f}{'—':>10}  ★缺")
            bad.append(name)
            ok_all = False
            continue
        margin = v - r
        ok = margin >= -0.001
        if not ok:
            ok_all = False
            bad.append(name)
        print(f"  {name:<8}{v:>10.2f}{r:>10.2f}{margin:>+10.2f}  {'达标' if ok else '★不达标'}")
    print("-" * 62)
    if not ok_all:
        print(f"⚠ {'、'.join(bad)} 未达标 —— 若治理必要性论证需要，这是支撑材料；"
              f"若已计入治理，须复核方案是否足够。")
        return 1
    print("✅ 三工况全部达标。若项目以治理为目的，须说明治理前不达标的工况与数值。")
    return 0


def check_qty(data):
    body = f(data.get("滑动体体积"))
    kind = data.get("类型", "滑坡")
    items = data.get("分项") or {}
    if not items:
        print("[ERROR] 分项为空。用 --template 生成模板后填数。")
        return 2
    total, rows, warn = 0.0, [], []
    for name, v in items.items():
        if not isinstance(v, dict):
            continue
        qty, price = f(v.get("量")), f(v.get("单价"))
        if qty is None or price is None:
            continue
        amt = qty * price / 1e4      # 万元
        total += amt
        ref = UNIT_PRICE.get(name)
        if ref:
            lo, hi, unit = ref
            if not (lo <= price <= hi):
                warn.append(f"{name} 单价 {price:g} 元/{unit} 不在参考区间 {lo}–{hi}，须以造价信息校核")
        rows.append((name, qty, price, amt))

    print("=" * 66)
    print("分项工程量与投资汇总")
    print("=" * 66)
    print(f"  {'分项':<12}{'工程量':>12}{'单价(元)':>12}{'金额(万元)':>14}")
    for name, qty, price, amt in rows:
        print(f"  {name:<12}{qty:>12.2f}{price:>12.0f}{amt:>14.2f}")
    print("-" * 66)
    print(f"  合计（未含其他费与预备费）　{total:>28.2f} 万元")
    # 其他费与预备费粗估
    other = total * 0.12
    cont = (total + other) * 0.10
    grand = total + other + cont
    print(f"  工程建设其他费（按 12%）　{other:>28.2f} 万元")
    print(f"  预备费（按 10%）　　　　　{cont:>28.2f} 万元")
    print(f"  估算合计　　　　　　　　　{grand:>28.2f} 万元")

    if kind in UNIT_COST and UNIT_COST[kind] and body:
        unit = grand * 1e4 / body
        lo, hi = UNIT_COST[kind]
        ok = lo <= unit <= hi
        print("-" * 66)
        print(f"  单位治理成本　{unit:.0f} 元/m³（区间 {lo}–{hi}）"
              f"　{'OK' if ok else '★超区间'}")
        if not ok:
            warn.append(f"单位治理成本 {unit:.0f} 元/m³ 超出 {lo}–{hi}，"
                        f"核对是否漏项（临时工程/弃土场/监测/青苗）或单价偏离")
    if warn:
        print("-" * 66)
        for i, w in enumerate(warn, 1):
            print(f"  [{i}] {w}")
        return 1
    print("-" * 66)
    print("✅ 分项与指标均在参考区间。仍需与当地同类工程结算价比对。")
    return 0


def scan(dirpath):
    ch = os.path.join(dirpath, "chapters")
    files = sorted(glob.glob(os.path.join(ch, "*.md"))) if os.path.isdir(ch) else \
        [p for p in sorted(glob.glob(os.path.join(dirpath, "*.md")))
         if os.path.basename(p) not in ("README.md", "CHANGELOG.md", "LICENSE.md", "SKILL.md")]
    if not files:
        print(f"[ERROR] {dirpath} 下找不到章节 md")
        return 2
    text = ""
    for p in files:
        with open(p, encoding="utf-8") as fh:
            text += fh.read() + "\n"
    print("=" * 66)
    print(f"地灾可研 · 必答项扫描（{len(files)} 文件，"
          f"{len(re.findall(r'[一-龥]', text))} 字）")
    print("=" * 66)
    miss = []
    for name, pats, why in CHECKS:
        hit = all(re.search(p, text) for p in pats)
        print(f"  [{'OK' if hit else '缺'}] {name}")
        if not hit:
            print(f"        {why}")
            miss.append(name)
    print("-" * 66)
    if miss:
        print(f"⚠ 缺 {len(miss)} 项：{'、'.join(miss)}")
        print("  关键词未命中≠一定没写，但每缺一项都要回原文确认。")
        return 1
    print("✅ 10 项必答内容均有对应表述。数值与依据仍需人工核。")
    return 0


def template():
    return {
        "_说明": "类型取 滑坡/崩塌/泥石流；滑动体体积 m³；分项量按各自单位（m³/m/m²/t/点）",
        "类型": "滑坡",
        "安全等级": "二级",
        "滑动体体积": None,
        "分项": {k: {"量": None, "单价": (v[0] + v[1]) / 2} for k, v in UNIT_PRICE.items()},
    }


def main(argv):
    ap = argparse.ArgumentParser(description="地灾治理可研：稳系判定 / 工程量投资校核 / 必答扫描")
    ap.add_argument("--fs", action="store_true", help="判稳定系数是否达标")
    ap.add_argument("--level", default="二级", help="安全等级：一级/二级/三级")
    ap.add_argument("--natural", help="天然工况稳定系数")
    ap.add_argument("--storm", help="暴雨工况稳定系数")
    ap.add_argument("--quake", help="地震工况稳定系数")
    ap.add_argument("--qty", help="分项工程量 JSON")
    ap.add_argument("--dir", help="扫描工程目录")
    ap.add_argument("--template", action="store_true", help="输出工程量模板")
    args = ap.parse_args(argv[1:])

    if args.template:
        print(json.dumps(template(), ensure_ascii=False, indent=2))
        return 0
    if args.fs:
        return check_fs(args.level, f(args.natural), f(args.storm), f(args.quake))
    if args.qty:
        if not os.path.exists(args.qty):
            print(f"[ERROR] 文件不存在：{args.qty}")
            return 2
        try:
            with open(args.qty, encoding="utf-8") as fh:
                return check_qty(json.load(fh))
        except Exception as e:
            print(f"[ERROR] 解析失败：{e}")
            return 2
    if args.dir:
        return scan(args.dir)
    ap.print_help()
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))
