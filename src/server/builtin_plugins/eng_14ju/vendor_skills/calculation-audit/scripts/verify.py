# -*- coding: utf-8 -*-
"""
施工方案公式验算脚本
用法: python verify.py --formula "N/(phi*A)" --params N=15200,phi=0.526,A=489 --limit 205 --limit-desc "f=205 N/mm2(Q235)"
      python verify.py --batch verify_cases.json
"""
import argparse
import json
import sys
import sympy
from sympy.parsing.sympy_parser import parse_expr, standard_transformations, implicit_multiplication_application

# 施工方案常用变量名（覆盖sympy内置符号）
VAR_NAMES = [
    'N','A','f','phi','q','l','E','I','M','W','sigma','nu','v',
    'Nlw','N0','Rc','G','Q','gamma_0','gamma_G','gamma_Q',
    'lam','i','l0','b','h','t','d','P','fa','R','Mw','tw','S',
    'N_Gk','N_Qk','q_Gk','q_Qk','An','fv','fbt','K',
    'l1','l2','l3','h1','h2','A1','A2','W1','W2','I1','I2',
    'q1','q2','N1','N2','M1','M2','V1','V2','P1','P2',
]

# 预定义符号字典
LOCAL_DICT = {name: sympy.Symbol(name) for name in VAR_NAMES}
TRANSFORMATIONS = standard_transformations + (implicit_multiplication_application,)


def verify_single(formula_str, params, limit_val, limit_desc="", item_name=""):
    """
    验算单个公式
    :param formula_str: 数学表达式字符串，如 'N/(phi*A)'
    :param params: dict，参数键值对
    :param limit_val: 限值数值
    :param limit_desc: 限值描述
    :param item_name: 验算项名称
    :return: dict 验算结果
    """
    try:
        # 合并用户参数到local_dict
        ld = dict(LOCAL_DICT)
        for k in params:
            if k not in ld:
                ld[k] = sympy.Symbol(k)
        
        expr = parse_expr(formula_str, local_dict=ld, transformations=TRANSFORMATIONS)
        
        subs_list = [(ld[k], v) for k, v in params.items()]
        result = float(expr.subs(subs_list))
        
        passed = result <= limit_val
        ratio = result / limit_val if limit_val != 0 else float('inf')
        
        # 问题分级
        if not passed:
            severity = "🔴 严重"
        elif ratio > 0.85:
            severity = "🟡 一般"
        else:
            severity = "🟢 正常"
        
        return {
            "item": item_name or formula_str,
            "formula": formula_str,
            "params": params,
            "result": round(result, 4),
            "limit": limit_val,
            "limit_desc": limit_desc,
            "ratio": round(ratio, 4),
            "passed": passed,
            "verdict": "满足" if passed else "不满足",
            "severity": severity,
            "error": None
        }
    except Exception as e:
        return {
            "item": item_name or formula_str,
            "formula": formula_str,
            "params": params,
            "result": None,
            "limit": limit_val,
            "limit_desc": limit_desc,
            "ratio": None,
            "passed": None,
            "verdict": "解析失败",
            "severity": "❓ 存疑",
            "error": str(e)
        }


def verify_batch(cases):
    """批量验算"""
    results = []
    for case in cases:
        r = verify_single(
            formula_str=case["formula"],
            params=case["params"],
            limit_val=case["limit"],
            limit_desc=case.get("limit_desc", ""),
            item_name=case.get("name", "")
        )
        results.append(r)
    return results


def format_report(results):
    """格式化输出报告"""
    lines = []
    lines.append("=" * 60)
    lines.append("施工方案计算复核报告")
    lines.append("=" * 60)
    lines.append("")
    
    for i, r in enumerate(results, 1):
        lines.append(f"[{i}] {r['item']}")
        lines.append(f"    公式: {r['formula']}")
        
        if r['params']:
            param_str = ", ".join(f"{k}={v}" for k, v in r['params'].items())
            lines.append(f"    参数: {param_str}")
        
        if r['error']:
            lines.append(f"    ❌ 解析失败: {r['error']}")
        else:
            lines.append(f"    计算: {r['result']}")
            lines.append(f"    限值: {r['limit']} ({r['limit_desc']})")
            lines.append(f"    比值: {r['ratio']}")
            icon = "✅" if r['passed'] else "❌"
            lines.append(f"    判定: {icon} {r['verdict']} [{r['severity']}]")
        
        lines.append("")
    
    # 统计
    total = len(results)
    passed = sum(1 for r in results if r['passed'] is True)
    failed = sum(1 for r in results if r['passed'] is False)
    errors = sum(1 for r in results if r['passed'] is None)
    
    lines.append("-" * 60)
    lines.append(f"统计: 共{total}项 | ✅满足{passed} | ❌不满足{failed} | ❓存疑{errors}")
    
    if failed > 0:
        lines.append("⚠️ 有不满足项，需修改方案！")
    
    return "\n".join(lines)


def main():
    parser = argparse.ArgumentParser(description="施工方案公式验算工具")
    parser.add_argument("--formula", help="数学表达式，如 N/(phi*A)")
    parser.add_argument("--params", help="参数，格式: N=15200,phi=0.526,A=489")
    parser.add_argument("--limit", type=float, help="限值")
    parser.add_argument("--limit-desc", default="", help="限值描述")
    parser.add_argument("--name", default="", help="验算项名称")
    parser.add_argument("--batch", help="批量验算JSON文件路径")
    args = parser.parse_args()
    
    if args.batch:
        with open(args.batch, 'r', encoding='utf-8') as f:
            cases = json.load(f)
        results = verify_batch(cases)
    elif args.formula:
        params = {}
        if args.params:
            for pair in args.params.split(','):
                k, v = pair.split('=')
                try:
                    params[k.strip()] = float(v.strip())
                except ValueError:
                    params[k.strip()] = v.strip()
        
        results = [verify_single(
            formula_str=args.formula,
            params=params,
            limit_val=args.limit,
            limit_desc=args.limit_desc,
            item_name=args.name
        )]
    else:
        parser.print_help()
        sys.exit(1)
    
    print(format_report(results))
    
    # JSON输出到stderr供程序化调用
    print("\n---JSON---", file=sys.stderr)
    print(json.dumps(results, ensure_ascii=False, indent=2), file=sys.stderr)


if __name__ == "__main__":
    main()
