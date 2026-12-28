//! Deterministic dimensional and arithmetic checks on explicit electrical power calculations.

const NEGATED_CUES: &[&str] = &[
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
];
const NON_COMPARABLE_CUES: &[&str] = &[
    "不能直接",
    "不可直接",
    "不能只",
    "不能据",
    "不得直接",
    "无法直接",
    "不应直接",
    "单位不同",
    "量纲不同",
];
const MIXED_BASIS_EXACT: &[&str] = &["口径不一", "混合口径", "口径已混"];
const PARTIAL_ROW_CUES: &[&str] = &["其余", "余行", "其他行", "其它行", "有的行", "部分行"];
const UNCONVERTED_CUES: &[&str] = &["未除", "没除", "未折算", "未转换"];
const PRIOR_DONE_CUES: &[&str] = &["已除", "已折", "已经折"];
const SUBITEM_CUES: &[&str] = &["电机", "分项", "动力", "单项"];
const CONVERSION_CUES: &[&str] = &["÷", "/", "除以", "折算", "功率因数", "cos"];
const AGGREGATE_CUES: &[&str] = &["合计", "汇总", "总负荷", "总计"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PowerDimension {
    /// Active power P (W, kW, MW) per IEEE 1459 / IEC 60050-161.
    Active,
    /// Apparent power S (VA, kVA, MVA).
    Apparent,
    /// Reactive power Q (var, kvar, Mvar).
    Reactive,
}

#[derive(Clone, Copy, Debug)]
struct PowerUnit {
    dimension: PowerDimension,
    scale: f64,
}

#[derive(Clone, Copy, Debug)]
struct NumberToken {
    value: f64,
    decimals: usize,
}

#[derive(Clone, Copy, Debug)]
struct Quantity {
    num: NumberToken,
    unit: PowerUnit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Token {
    Number(usize),
    Quantity(usize),
    Unit(usize),
    MulOp,
    DivOp,
    AddOp,
    SubOp,
    LParen,
    RParen,
    EqOp,
    ApproxWord,
    CompareOp,
    PfCue,
    Copula,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EquationKind {
    Explicit,
    Estimate,
}

#[derive(Clone, Copy, Debug)]
enum EquationCheck {
    SingleStep { p_base: f64, pf: f64 },
    Compound { expected: f64, invalid_divisor: bool },
}

#[derive(Clone, Copy, Debug)]
struct PowerEquation {
    check: EquationCheck,
    s_base: f64,
    s_scale: f64,
    s_decimals: usize,
    kind: EquationKind,
}

impl PowerEquation {
    fn violates_invariant(self) -> bool {
        if !self.s_base.is_finite() {
            return true;
        }
        let expected = match self.check {
            EquationCheck::SingleStep { p_base, pf } => {
                if !p_base.is_finite() || !pf.is_finite() || pf <= 0.0 || pf > 1.0 {
                    return true;
                }
                p_base / pf
            }
            EquationCheck::Compound {
                expected,
                invalid_divisor,
            } => {
                if invalid_divisor || !expected.is_finite() {
                    return true;
                }
                expected
            }
        };
        let half_ulp_decimal = 0.5 * self.s_scale * 10f64.powi(-(self.s_decimals.min(18) as i32));
        let float_slack = 4.0 * f64::EPSILON * expected.abs().max(self.s_base.abs());
        (expected - self.s_base).abs() > half_ulp_decimal + float_slack
    }
}

struct LexedClause {
    tokens: Vec<Token>,
    numbers: Vec<NumberToken>,
    quantities: Vec<Quantity>,
}

fn parse_unit_prefix(s: &str) -> Option<(PowerUnit, usize)> {
    const TABLE: &[(&str, PowerDimension, f64)] = &[
        ("mvar", PowerDimension::Reactive, 1e6),
        ("kvar", PowerDimension::Reactive, 1e3),
        ("var", PowerDimension::Reactive, 1.0),
        ("mva", PowerDimension::Apparent, 1e6),
        ("kva", PowerDimension::Apparent, 1e3),
        ("va", PowerDimension::Apparent, 1.0),
        ("mw", PowerDimension::Active, 1e6),
        ("kw", PowerDimension::Active, 1e3),
        ("w", PowerDimension::Active, 1.0),
    ];
    let bytes = s.as_bytes();
    for &(name, dimension, scale) in TABLE {
        let len = name.len();
        if bytes.len() >= len
            && bytes[..len].eq_ignore_ascii_case(name.as_bytes())
            && bytes.get(len).is_none_or(|b| !b.is_ascii_alphanumeric())
        {
            return Some((PowerUnit { dimension, scale }, len));
        }
    }
    None
}

fn parse_pf_cue_prefix(s: &str) -> Option<usize> {
    if let Some(rest) = s.strip_prefix("功率因数").or_else(|| s.strip_prefix("折算")) {
        return Some(s.len() - rest.len());
    }
    let bytes = s.as_bytes();
    if bytes.len() >= 3 && bytes[..3].eq_ignore_ascii_case(b"cos") {
        let after_cos = s[3..].trim_start_matches([' ', '\t']);
        let consumed_ws = s.len() - after_cos.len();
        for suffix in ["φ", "ϕ", "phi", "PHI", "Phi"] {
            if let Some(rest) = after_cos.strip_prefix(suffix) {
                let len = consumed_ws + (after_cos.len() - rest.len());
                if s.as_bytes()
                    .get(len)
                    .is_none_or(|b| !b.is_ascii_alphanumeric())
                {
                    return Some(len);
                }
            }
        }
    }
    None
}

fn parse_number_prefix(s: &str, allow_sign: bool) -> Option<(NumberToken, usize)> {
    let bytes = s.as_bytes();
    let mut i = 0;
    if allow_sign && bytes.get(i) == Some(&b'-') {
        i += 1;
    }
    let int_start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == int_start {
        return None;
    }
    let mut has_comma = false;
    // Accept strict ASCII thousands groupings (\d{1,3}(?:,\d{3})+).
    if i - int_start <= 3 && bytes.get(i) == Some(&b',') {
        let mut j = i;
        while bytes.get(j) == Some(&b',')
            && j + 3 < bytes.len()
            && bytes[j + 1].is_ascii_digit()
            && bytes[j + 2].is_ascii_digit()
            && bytes[j + 3].is_ascii_digit()
            && bytes.get(j + 4).is_none_or(|b| !b.is_ascii_digit())
        {
            j += 4;
            has_comma = true;
        }
        if has_comma {
            i = j;
        }
    }
    let mut decimals = 0usize;
    if bytes.get(i) == Some(&b'.') && bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
        i += 1;
        let frac_start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        decimals = i - frac_start;
        // Reject multi-dot clause/version identifiers such as "4.1.13".
        if bytes.get(i) == Some(&b'.') && bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
            while i < bytes.len()
                && (bytes[i].is_ascii_digit()
                    || (bytes[i] == b'.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit)))
            {
                i += 1;
            }
            return None;
        }
    }
    let mut exp_val = 0i32;
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        let mut j = i + 1;
        let neg_exp = match bytes.get(j) {
            Some(b'+') => {
                j += 1;
                false
            }
            Some(b'-') => {
                j += 1;
                true
            }
            _ => false,
        };
        let exp_start = j;
        while j < bytes.len() && bytes[j].is_ascii_digit() {
            j += 1;
        }
        if j > exp_start {
            let parsed_exp = s[exp_start..j].parse::<i32>().ok()?;
            exp_val = if neg_exp { -parsed_exp } else { parsed_exp };
            i = j;
        }
    }
    let num_slice = &s[..i];
    let value = if has_comma {
        num_slice.replace(',', "").parse::<f64>().ok()?
    } else {
        num_slice.parse::<f64>().ok()?
    };
    let decimals = (decimals as i32 - exp_val).clamp(0, 18) as usize;
    Some((NumberToken { value, decimals }, i))
}

fn lex_clause(raw: &str) -> LexedClause {
    let mut tokens = Vec::new();
    let mut numbers = Vec::new();
    let mut quantities = Vec::new();
    let mut units = Vec::new();
    let mut rest = raw;

    while !rest.is_empty() {
        let ch = rest.chars().next().unwrap();
        if ch.is_whitespace() {
            rest = &rest[ch.len_utf8()..];
            continue;
        }
        let allow_sign = matches!(
            tokens.last(),
            Some(Token::DivOp | Token::MulOp | Token::EqOp | Token::ApproxWord)
        );
        if ch.is_ascii_digit() || (allow_sign && ch == '-') {
            if let Some((num, nlen)) = parse_number_prefix(rest, allow_sign) {
                rest = &rest[nlen..];
                let idx = numbers.len();
                numbers.push(num);
                tokens.push(Token::Number(idx));
                continue;
            }
            if ch.is_ascii_digit() {
                // Skip multi-dot identifiers so trailing segments are not misread as numbers.
                let mut skip = 0;
                for (off, c) in rest.char_indices() {
                    if c.is_ascii_digit() || c == '.' {
                        skip = off + c.len_utf8();
                    } else {
                        break;
                    }
                }
                rest = &rest[skip.max(ch.len_utf8())..];
                tokens.push(Token::Other);
                continue;
            }
        }
        if let Some((unit, ulen)) = parse_unit_prefix(rest) {
            rest = &rest[ulen..];
            let uidx = units.len();
            units.push(unit);
            tokens.push(Token::Unit(uidx));
            continue;
        }
        if let Some(plen) = parse_pf_cue_prefix(rest) {
            rest = &rest[plen..];
            tokens.push(Token::PfCue);
            continue;
        }
        if let Some(after) = rest
            .strip_prefix("×")
            .or_else(|| rest.strip_prefix('*'))
            .or_else(|| rest.strip_prefix("乘以"))
        {
            rest = after;
            tokens.push(Token::MulOp);
            continue;
        }
        if let Some(after) = rest
            .strip_prefix("÷")
            .or_else(|| rest.strip_prefix('/'))
            .or_else(|| rest.strip_prefix("除以"))
        {
            rest = after;
            tokens.push(Token::DivOp);
            continue;
        }
        if let Some(after) = rest.strip_prefix('+') {
            rest = after;
            tokens.push(Token::AddOp);
            continue;
        }
        if let Some(after) = rest.strip_prefix('-') {
            rest = after;
            tokens.push(Token::SubOp);
            continue;
        }
        if let Some(after) = rest.strip_prefix('(') {
            rest = after;
            tokens.push(Token::LParen);
            continue;
        }
        if let Some(after) = rest.strip_prefix(')') {
            rest = after;
            tokens.push(Token::RParen);
            continue;
        }
        if let Some(after) = rest
            .strip_prefix("<=")
            .or_else(|| rest.strip_prefix(">="))
            .or_else(|| rest.strip_prefix('<'))
            .or_else(|| rest.strip_prefix('>'))
            .or_else(|| rest.strip_prefix('≤'))
            .or_else(|| rest.strip_prefix('≥'))
            .or_else(|| rest.strip_prefix('＜'))
            .or_else(|| rest.strip_prefix('＞'))
            .or_else(|| rest.strip_prefix("小于"))
            .or_else(|| rest.strip_prefix("大于"))
        {
            rest = after;
            tokens.push(Token::CompareOp);
            continue;
        }
        if let Some(after) = rest
            .strip_prefix('=')
            .or_else(|| rest.strip_prefix('＝'))
            .or_else(|| rest.strip_prefix('≈'))
        {
            rest = after;
            tokens.push(Token::EqOp);
            continue;
        }
        if let Some(after) = rest.strip_prefix('约') {
            rest = after;
            tokens.push(Token::ApproxWord);
            continue;
        }
        if let Some(after) = rest.strip_prefix('为').or_else(|| rest.strip_prefix('是')) {
            rest = after;
            tokens.push(Token::Copula);
            continue;
        }
        rest = &rest[ch.len_utf8()..];
        if !matches!(tokens.last(), Some(Token::Other)) {
            tokens.push(Token::Other);
        }
    }

    // Fold `Number Unit`, `Number (Unit)`, and `Number (为|是) Unit` into typed `Quantity` tokens.
    let mut folded = Vec::with_capacity(tokens.len());
    let mut i = 0;
    while i < tokens.len() {
        match (
            tokens.get(i),
            tokens.get(i + 1),
            tokens.get(i + 2),
            tokens.get(i + 3),
        ) {
            (Some(&Token::Number(ni)), Some(&Token::Unit(ui)), _, _) => {
                let qi = quantities.len();
                quantities.push(Quantity {
                    num: numbers[ni],
                    unit: units[ui],
                });
                folded.push(Token::Quantity(qi));
                i += 2;
            }
            (Some(&Token::Number(ni)), Some(&Token::Copula), Some(&Token::Unit(ui)), _) => {
                let qi = quantities.len();
                quantities.push(Quantity {
                    num: numbers[ni],
                    unit: units[ui],
                });
                folded.push(Token::Quantity(qi));
                i += 3;
            }
            (
                Some(&Token::Number(ni)),
                Some(&Token::LParen),
                Some(&Token::Unit(ui)),
                Some(&Token::RParen),
            ) => {
                let qi = quantities.len();
                quantities.push(Quantity {
                    num: numbers[ni],
                    unit: units[ui],
                });
                folded.push(Token::Quantity(qi));
                i += 4;
            }
            _ => {
                folded.push(tokens[i]);
                i += 1;
            }
        }
    }

    LexedClause {
        tokens: folded,
        numbers,
        quantities,
    }
}

fn has_dimension_mismatch(clause: &LexedClause) -> bool {
    clause.tokens.windows(3).any(|w| {
        if let [Token::Quantity(li), op, Token::Quantity(ri)] = *w {
            matches!(op, Token::CompareOp | Token::EqOp)
                && clause.quantities[li].unit.dimension != clause.quantities[ri].unit.dimension
        } else {
            false
        }
    })
}

#[derive(Clone, Copy)]
struct EvalVal {
    value: f64,
    dim: Option<PowerDimension>,
}

struct ExprParser<'a> {
    toks: &'a [Token],
    clause: &'a LexedClause,
    pos: usize,
    has_div: bool,
    invalid_divisor: bool,
}

impl<'a> ExprParser<'a> {
    fn parse_expr(&mut self) -> Option<EvalVal> {
        let mut lhs = self.parse_term()?;
        while let Some(&tok) = self.toks.get(self.pos) {
            let is_add = match tok {
                Token::AddOp => true,
                Token::SubOp => false,
                _ => break,
            };
            self.pos += 1;
            let rhs = self.parse_term()?;
            if lhs.dim != rhs.dim {
                return None;
            }
            lhs.value = if is_add {
                lhs.value + rhs.value
            } else {
                lhs.value - rhs.value
            };
        }
        Some(lhs)
    }

    fn parse_term(&mut self) -> Option<EvalVal> {
        let mut lhs = self.parse_factor()?;
        while let Some(&tok) = self.toks.get(self.pos) {
            let is_mul = match tok {
                Token::MulOp => true,
                Token::DivOp => false,
                _ => break,
            };
            self.pos += 1;
            let rhs = self.parse_factor()?;
            if is_mul {
                let dim = match (lhs.dim, rhs.dim) {
                    (None, d) | (d, None) => d,
                    _ => return None,
                };
                lhs = EvalVal {
                    value: lhs.value * rhs.value,
                    dim,
                };
            } else {
                self.has_div = true;
                if rhs.dim.is_some() {
                    return None;
                }
                if !rhs.value.is_finite() || rhs.value <= 0.0 {
                    self.invalid_divisor = true;
                    return Some(EvalVal {
                        value: f64::NAN,
                        dim: lhs.dim,
                    });
                }
                lhs = EvalVal {
                    value: lhs.value / rhs.value,
                    dim: lhs.dim,
                };
            }
        }
        Some(lhs)
    }

    fn parse_factor(&mut self) -> Option<EvalVal> {
        match *self.toks.get(self.pos)? {
            Token::AddOp => {
                self.pos += 1;
                self.parse_factor()
            }
            Token::SubOp => {
                self.pos += 1;
                let mut v = self.parse_factor()?;
                v.value = -v.value;
                Some(v)
            }
            Token::LParen => {
                self.pos += 1;
                let v = self.parse_expr()?;
                if self.toks.get(self.pos) != Some(&Token::RParen) {
                    return None;
                }
                self.pos += 1;
                Some(v)
            }
            Token::Number(ni) => {
                self.pos += 1;
                Some(EvalVal {
                    value: self.clause.numbers[ni].value,
                    dim: None,
                })
            }
            Token::Quantity(qi) => {
                self.pos += 1;
                let q = self.clause.quantities[qi];
                Some(EvalVal {
                    value: q.num.value * q.unit.scale,
                    dim: Some(q.unit.dimension),
                })
            }
            _ => None,
        }
    }
}

fn is_expr_token(tok: Token) -> bool {
    matches!(
        tok,
        Token::Number(_)
            | Token::Quantity(_)
            | Token::MulOp
            | Token::DivOp
            | Token::AddOp
            | Token::SubOp
            | Token::LParen
            | Token::RParen
    )
}

fn extract_equations(clause: &LexedClause) -> Vec<PowerEquation> {
    let mut eqs = Vec::new();
    let toks = &clause.tokens;
    let mut pending_active: Option<Quantity> = None;
    let mut seen_pf_cue = false;
    let mut pending_pf: Option<NumberToken> = None;
    let mut i = 0;

    while i < toks.len() {
        // Explicit algebraic equation: <arithmetic expr containing ÷> (=|≈|约) ApparentQuantity
        if i + 1 < toks.len() && matches!(toks[i], Token::EqOp | Token::ApproxWord) {
            if let Token::Quantity(si) = toks[i + 1] {
                let s = clause.quantities[si];
                if s.unit.dimension == PowerDimension::Apparent {
                    let mut start = i;
                    while start > 0 && is_expr_token(toks[start - 1]) {
                        start -= 1;
                    }
                    let expr = &toks[start..i];
                    if expr.len() == 3 && expr[1] == Token::DivOp {
                        if let Token::Number(fi) = expr[2] {
                            let lhs = match expr[0] {
                                Token::Quantity(pi) => {
                                    let p = clause.quantities[pi];
                                    (p.unit.dimension == PowerDimension::Active)
                                        .then_some(p.num.value * p.unit.scale)
                                }
                                Token::Number(pi) => Some(clause.numbers[pi].value * s.unit.scale),
                                _ => None,
                            };
                            if let Some(p_base) = lhs {
                                eqs.push(PowerEquation {
                                    check: EquationCheck::SingleStep {
                                        p_base,
                                        pf: clause.numbers[fi].value,
                                    },
                                    s_base: s.num.value * s.unit.scale,
                                    s_scale: s.unit.scale,
                                    s_decimals: s.num.decimals,
                                    kind: EquationKind::Explicit,
                                });
                                pending_active = None;
                                seen_pf_cue = false;
                                pending_pf = None;
                                i += 2;
                                continue;
                            }
                        }
                    } else if expr.len() > 3 && expr.contains(&Token::DivOp) {
                        let mut parser = ExprParser {
                            toks: expr,
                            clause,
                            pos: 0,
                            has_div: false,
                            invalid_divisor: false,
                        };
                        if let Some(val) = parser.parse_expr()
                            && parser.pos == expr.len()
                            && parser.has_div
                        {
                            let expected = match val.dim {
                                Some(PowerDimension::Active) => Some(val.value),
                                None => Some(val.value * s.unit.scale),
                                _ => None,
                            };
                            if let Some(expected) = expected {
                                eqs.push(PowerEquation {
                                    check: EquationCheck::Compound {
                                        expected,
                                        invalid_divisor: parser.invalid_divisor,
                                    },
                                    s_base: s.num.value * s.unit.scale,
                                    s_scale: s.unit.scale,
                                    s_decimals: s.num.decimals,
                                    kind: EquationKind::Explicit,
                                });
                                pending_active = None;
                                seen_pf_cue = false;
                                pending_pf = None;
                                i += 2;
                                continue;
                            }
                        }
                    }
                }
            }
        }

        // Prose estimate state machine (order-only, no character-gap magic numbers):
        // ActiveQuantity ... PfCue ... BareNumber ... (=|≈|约) ApparentQuantity
        match toks[i] {
            Token::Quantity(qi) => {
                let q = clause.quantities[qi];
                if q.unit.dimension == PowerDimension::Active {
                    pending_active = Some(q);
                    seen_pf_cue = false;
                    pending_pf = None;
                } else if q.unit.dimension == PowerDimension::Apparent
                    && i > 0
                    && matches!(toks[i - 1], Token::EqOp | Token::ApproxWord)
                {
                    if let (Some(p), true, Some(pf)) = (pending_active, seen_pf_cue, pending_pf) {
                        eqs.push(PowerEquation {
                            check: EquationCheck::SingleStep {
                                p_base: p.num.value * p.unit.scale,
                                pf: pf.value,
                            },
                            s_base: q.num.value * q.unit.scale,
                            s_scale: q.unit.scale,
                            s_decimals: q.num.decimals,
                            kind: EquationKind::Estimate,
                        });
                        pending_active = None;
                        seen_pf_cue = false;
                        pending_pf = None;
                    }
                }
            }
            Token::PfCue if pending_active.is_some() => {
                seen_pf_cue = true;
            }
            Token::Number(ni) if pending_active.is_some() && seen_pf_cue => {
                pending_pf = Some(clause.numbers[ni]);
            }
            _ => {}
        }
        i += 1;
    }

    eqs
}

fn sub_has_power_conversion(sub: &str) -> bool {
    if CONVERSION_CUES
        .iter()
        .any(|c| *c != "/" && sub.contains(c))
    {
        return true;
    }
    if !sub.contains('/') {
        return false;
    }
    // Only treat ASCII `/` as power conversion when it divides an active quantity
    // or a plausible power-factor scalar in (0, 1], never strings like "380V/50Hz".
    let lexed = lex_clause(sub);
    lexed.tokens.windows(3).any(|w| match *w {
        [Token::Quantity(qi), Token::DivOp, Token::Number(_)] => {
            lexed.quantities[qi].unit.dimension == PowerDimension::Active
        }
        [Token::Number(_), Token::DivOp, Token::Number(di)] => {
            let d = lexed.numbers[di].value;
            d > 0.0 && d <= 1.0
        }
        _ => false,
    })
}

fn has_mixed_basis(text: &str) -> bool {
    if MIXED_BASIS_EXACT.iter().any(|w| text.contains(w)) {
        return true;
    }
    text.split(['\n', '。', '；', ';', '，', ',', '、'])
        .any(|sub| {
            PARTIAL_ROW_CUES.iter().any(|p| sub.contains(p))
                && UNCONVERTED_CUES.iter().any(|u| sub.contains(u))
        })
}

fn has_prior_conversion(text: &str) -> bool {
    if PRIOR_DONE_CUES.iter().any(|w| text.contains(w)) {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    lower
        .split(['\n', '。', '；', ';', '，', ',', '、'])
        .any(|sub| SUBITEM_CUES.iter().any(|s| sub.contains(s)) && sub_has_power_conversion(sub))
}

fn has_aggregate(text: &str) -> bool {
    AGGREGATE_CUES.iter().any(|w| text.contains(w))
}

fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.replace("**", "").chars() {
        let mapped = match ch {
            '０'..='９' => char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch),
            'Ａ'..='Ｚ' => char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch),
            'ａ'..='ｚ' => char::from_u32(ch as u32 - 0xFEE0).unwrap_or(ch),
            '．' => '.',
            '／' => '/',
            '＝' => '=',
            '＋' => '+',
            '－' => '-',
            '＊' => '*',
            '（' => '(',
            '）' => ')',
            '＜' => '<',
            '＞' => '>',
            _ => ch,
        };
        out.push(mapped);
    }
    out
}

pub(super) fn has_equation(text: &str) -> bool {
    text.split(['\n', '。', '；', ';']).any(|line| {
        let clean = normalize(line);
        let clause = lex_clause(&clean);
        !extract_equations(&clause).is_empty()
    })
}

pub(super) fn warnings(text: &str) -> Vec<&'static str> {
    let mut out = Vec::new();
    let mut bad = false;
    let mut twice = false;
    let mut mixed = false;

    for para in text.split('\n') {
        let para_clean = normalize(para);
        let para_prior_done_agg =
            PRIOR_DONE_CUES.iter().any(|w| para_clean.contains(w)) && has_aggregate(&para_clean);
        for line in para_clean.split(['。', '；', ';']) {
            let negated = NEGATED_CUES.iter().any(|w| line.contains(w));
            let non_comparable = NON_COMPARABLE_CUES.iter().any(|w| line.contains(w));
            let clause = lex_clause(line);

            if !negated && !non_comparable && has_dimension_mismatch(&clause) {
                mixed = true;
            }
            if negated {
                continue;
            }
            let line_mixed_basis = has_mixed_basis(line);
            let line_prior_aggregate =
                (has_prior_conversion(line) && has_aggregate(line)) || para_prior_done_agg;
            for eq in extract_equations(&clause) {
                bad |= eq.violates_invariant();
                twice |= eq.kind == EquationKind::Estimate
                    || line_mixed_basis
                    || line_prior_aggregate;
            }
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
            assert!(
                warnings(reply).iter().any(|r| r.contains("重复折算")),
                "expected double-conversion warning for: {reply}"
            );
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

    #[test]
    fn normalizes_si_scales_and_rejects_invalid_units_and_pf() {
        assert!(warnings("100000 W / 0.8 = 125 kVA").is_empty());
        assert!(warnings("2 MW / 0.8 = 2.5 MVA").is_empty());
        assert!(!warnings("100000 W / 0.8 = 150 kVA").is_empty());
        assert!(!warnings("200 W < 300 VA").is_empty());
        assert!(!warnings("200 kW < 300 kvar").is_empty());
        assert!(warnings("2000 W < 3 kW").is_empty());
        assert!(!warnings("100 kW / -0.8 = -125 kVA").is_empty());
        assert!(!warnings("100 kW / 0 = 0 kVA").is_empty());
        assert!(warnings("360.65 kWh < 480.9 kVAh").is_empty());
        assert!(has_equation("100 kW ÷ 0.75 ≈ 133.3 kVA"));
        assert!(has_equation("360.65为kW，须按cosφ折算（如0.75则约480.9 kVA）"));
        assert!(!has_equation("4.1.13 地下洞室 360.65 kW"));
        let est_bad_pf = warnings("360.65为kW，按cosφ=1.25则约288.5 kVA");
        assert!(est_bad_pf.iter().any(|r| r.contains("超出范围")));
    }

    #[test]
    fn handles_compound_formulas_thousands_scientific_fullwidth_and_clause_scoping() {
        // 1. Demand factor multiplication
        assert!(has_equation("0.7 × 100 kW ÷ 0.8 = 87.5 kVA"));
        assert!(warnings("0.7 × 100 kW ÷ 0.8 = 87.5 kVA").is_empty());
        assert!(!warnings("0.7 × 100 kW ÷ 0.8 = 125 kVA").is_empty());

        // 2. Efficiency chain division
        assert!(has_equation("100 kW ÷ 0.9 ÷ 0.8 ≈ 138.9 kVA"));
        assert!(warnings("100 kW ÷ 0.9 ÷ 0.8 ≈ 138.9 kVA").is_empty());
        assert!(!warnings("100 kW ÷ 0.9 ÷ 0.8 = 200 kVA").is_empty());

        // 3. Thousands separator
        assert!(has_equation("1,200 kW / 0.8 = 1500 kVA"));
        assert!(warnings("1,200 kW / 0.8 = 1500 kVA").is_empty());
        assert!(!warnings("1,200 kW / 0.8 = 1,800 kVA").is_empty());

        // 4. Scientific notation
        assert!(has_equation("1e2 kW / 0.8 = 125 kVA"));
        assert!(warnings("1e2 kW / 0.8 = 125 kVA").is_empty());
        assert!(!warnings("1e2 kW / 0.8 = 200 kVA").is_empty());

        // 5. Fullwidth digits and parenthesized units
        assert!(has_equation("１００ kW / 0.8 = 999 kVA"));
        assert!(
            warnings("１００ kW / 0.8 = 999 kVA")
                .iter()
                .any(|w| w.contains("算式与结果不符"))
        );
        assert!(warnings("１００（kW） ÷ ０．８ ＝ １２５（kVA）").is_empty());

        // 6. No cross-chapter / cross-sentence heuristic contamination from "电机 380V/50Hz" + "总计"
        let doc = "第一章 设备参数：电机铭牌 380V/50Hz。\n第二章 土建工程量总计。\n第三章 配电验算：100 kW / 0.8 = 125 kVA。";
        assert!(warnings(doc).is_empty(), "unexpected contamination: {:?}", warnings(doc));
        let same_line = "电机铭牌 380V/50Hz。土建总计。100 kW / 0.8 = 125 kVA。";
        assert!(warnings(same_line).is_empty(), "unexpected same-line contamination: {:?}", warnings(same_line));
        let cross_para_done = "电机已折算，总计如下。\n\n独立设备验算：100 kW / 0.8 = 125 kVA。";
        assert!(warnings(cross_para_done).is_empty(), "unexpected cross-para contamination: {:?}", warnings(cross_para_done));
    }
}
