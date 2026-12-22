//! Conservative checks on explicit electrical calculations in engineering replies.
use regex::Regex;
use std::sync::LazyLock;

static DIV: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)(\d+(?:\.\d+)?)\s*(?:kw)?\s*(?:÷|/|除以)\s*(\d+(?:\.\d+)?)\s*(?:=|＝|≈)\s*(\d+(?:\.\d+)?)\s*kva"
).unwrap()
});
static MIX: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\d\s*k(?:w|va)\s*(?:<|>|≤|≥|=|＝|＜|＞|小于|大于)\s*\d+(?:\.\d+)?\s*k(?:va|w)")
        .unwrap()
});
static PRIOR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)(?:电机|分项|动力|单项|已除|已折|已经折).{0,55}(?:÷|/|除以|折算|功率因数|cos|已除)",
    )
    .unwrap()
});

static ESTIMATE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)(\d+(?:\.\d+)?)\s*(?:为|是)?\s*kw.{0,32}(?:cosφ|功率因数|折算).{0,15}(0\.\d+).{0,8}(?:约|≈|=)\s*(\d+(?:\.\d+)?)\s*kva"
).unwrap()
});
static MIXED_ROWS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?:其余|余行|其他行|其它行|有的行).{0,8}(?:未除|没除|未折算)|口径不一|混合口径|口径已混",
    )
    .unwrap()
});

pub(super) fn has_equation(text: &str) -> bool {
    let clean = text.replace("**", "").replace('／', "/");
    DIV.is_match(&clean) || ESTIMATE.is_match(&clean)
}

pub(super) fn warnings(text: &str) -> Vec<&'static str> {
    let mut out = Vec::new();
    let mut bad = false;
    let mut twice = false;
    let mut mixed = false;
    for line in text.split(['\n', '。', '；', ';']) {
        let clean = line.replace("**", "").replace('／', "/");
        let negated = [
            "不能再",
            "不可再",
            "不能将",
            "禁止再",
            "不得再",
            "不应再",
            "错误示例",
            "反例：",
            "不可重复",
            "禁止对",
            "不得对",
        ]
        .iter()
        .any(|w| clean.contains(w));
        if !negated
            && ![
                "不能直接",
                "不可直接",
                "不能只",
                "不能据",
                "不得直接",
                "无法直接",
                "不应直接",
                "单位不同",
                "量纲不同",
            ]
            .iter()
            .any(|w| clean.contains(w))
        {
            mixed |= MIX.find_iter(&clean).any(|m| {
                let m = m.as_str().to_ascii_lowercase();
                m.contains("kva") && m.contains("kw")
            });
        }
        for c in DIV
            .captures_iter(&clean)
            .chain(ESTIMATE.captures_iter(&clean))
        {
            if negated {
                continue;
            }
            let (Ok(p), Ok(f), Ok(s)) = (
                c[1].parse::<f64>(),
                c[2].parse::<f64>(),
                c[3].parse::<f64>(),
            ) else {
                continue;
            };
            let digits = c[3].split_once('.').map_or(0, |(_, a)| a.len().min(8));
            bad |= f <= 0. || f > 1. || (p / f - s).abs() > 0.500001 * 10f64.powi(-(digits as i32));
            twice |= MIXED_ROWS.is_match(text)
                || ESTIMATE.is_match(&clean)
                || (PRIOR.is_match(text)
                    && (text.contains("合计") || text.contains("汇总") || text.contains("总负荷")));
        }
    }
    if mixed {
        out.push("发现 kW 与 kVA 直接比较，请按原表分项核对单位，不能仅凭数值确认选型。");
    }
    if bad {
        out.push("视在功率算式与结果不符或功率因数超出范围，请核验 P、S、cosφ 的单位与算式。");
    }
    if twice {
        out.push("请确认折算前的功率口径，汇总可能重复折算功率因数。核实每行是否已折算，禁止对混合口径合计再次整体除以功率因数。");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn checks_power_dimensions_and_rounding() {
        for reply in [
            "360.65÷0.75≈480.9 kVA，余行未除0.75",
            "360.65为kW，须按cosφ折算（如0.75则约480.9 kVA）",
            "360.65÷0.75≈480.87 kVA，电机行已折算、其余行未除0.75",
        ] {
            assert!(warnings(reply).iter().any(|r| r.contains("重复折算")));
        }
        assert!(warnings("错误示例：100 kW ÷ 0.75 = 145 kVA").is_empty());
        assert!(
            !warnings("错误示例：100 kW ÷ 0.75 = 145 kVA。结论 100 kW ÷ 0.75 = 144 kVA").is_empty()
        );
        assert!(warnings("100 kW ÷ 0.75 ≈ 133.3 kVA").is_empty());
        assert!(!warnings("100 kW / 0.75 = 145 kVA").is_empty());
        assert!(!warnings("100 kW / 1.25 = 80 kVA").is_empty());
        assert!(
            !warnings("总负荷合计，电机已折算。不能直接比较，须先 360.65÷0.75≈480.9kVA").is_empty()
        );
        assert!(!warnings("200 kW < 300 kVA").is_empty());
        assert!(warnings("200 kW < 300 kW").is_empty());
        assert!(!warnings("电机已折算，合计 100 ÷ 0.75 ≈ 133.3 kVA").is_empty());
        assert!(warnings("电机已折算，合计不能再算 100 ÷ 0.75 ≈ 133.3 kVA").is_empty());
    }
}
