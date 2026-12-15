//! Pure-Rust math formatting utilities for `desktop-iced`:
//! 1. `sanitize_pasted_katex_text`: detects and repairs vertical token-per-line
//!    KaTeX/MathJax copy-paste dumps (MathML + duplicate HTML visual echoes) into
//!    clean inline equations without altering normal prose, lists, or code blocks.
//! 2. `prettify_latex_math`: formats LaTeX math expressions (`$...$`, `$$...$$`,
//!    `\(...\)`, `\[...\]`) into crisp, readable Unicode typography with zero
//!    external JS/WebView dependencies.

/// Normalize Unicode Mathematical Alphanumeric Symbols (U+1D400..=U+1D7FF)
/// and common operator variants (`⋅` vs `·`, `∗` vs `*`, `−` vs `-`) into a
/// canonical comparison key so MathML + HTML duplicate copies match reliably.
fn canonical_math_char(ch: char) -> char {
    match ch {
        // Mathematical Bold / Italic / Bold Italic / Script / Sans / Mono Latin A-Z
        '\u{1D400}'..='\u{1D419}' => ((ch as u32 - 0x1D400) as u8 + b'A') as char,
        '\u{1D434}'..='\u{1D44D}' => ((ch as u32 - 0x1D434) as u8 + b'A') as char,
        '\u{1D468}'..='\u{1D481}' => ((ch as u32 - 0x1D468) as u8 + b'A') as char,
        '\u{1D49C}'..='\u{1D4B5}' => ((ch as u32 - 0x1D49C) as u8 + b'A') as char,
        '\u{1D5A0}'..='\u{1D5B9}' => ((ch as u32 - 0x1D5A0) as u8 + b'A') as char,
        '\u{1D5D4}'..='\u{1D5ED}' => ((ch as u32 - 0x1D5D4) as u8 + b'A') as char,
        '\u{1D608}'..='\u{1D621}' => ((ch as u32 - 0x1D608) as u8 + b'A') as char,
        '\u{1D670}'..='\u{1D689}' => ((ch as u32 - 0x1D670) as u8 + b'A') as char,
        // Mathematical lowercase a-z
        '\u{1D41A}'..='\u{1D433}' => ((ch as u32 - 0x1D41A) as u8 + b'a') as char,
        '\u{1D44E}'..='\u{1D467}' => ((ch as u32 - 0x1D44E) as u8 + b'a') as char,
        '\u{1D482}'..='\u{1D49B}' => ((ch as u32 - 0x1D482) as u8 + b'a') as char,
        '\u{1D4B6}'..='\u{1D4CF}' => ((ch as u32 - 0x1D4B6) as u8 + b'a') as char,
        '\u{1D5BA}'..='\u{1D5D3}' => ((ch as u32 - 0x1D5BA) as u8 + b'a') as char,
        '\u{1D5EE}'..='\u{1D607}' => ((ch as u32 - 0x1D5EE) as u8 + b'a') as char,
        '\u{1D622}'..='\u{1D63B}' => ((ch as u32 - 0x1D622) as u8 + b'a') as char,
        '\u{1D68A}'..='\u{1D6A3}' => ((ch as u32 - 0x1D68A) as u8 + b'a') as char,
        '\u{210E}' => 'h', // Planck constant italic h
        // Mathematical bold/sans/mono digits 0-9
        '\u{1D7CE}'..='\u{1D7D7}' => ((ch as u32 - 0x1D7CE) as u8 + b'0') as char,
        '\u{1D7E2}'..='\u{1D7EB}' => ((ch as u32 - 0x1D7E2) as u8 + b'0') as char,
        '\u{1D7EC}'..='\u{1D7F5}' => ((ch as u32 - 0x1D7EC) as u8 + b'0') as char,
        '\u{1D7F6}'..='\u{1D7FF}' => ((ch as u32 - 0x1D7F6) as u8 + b'0') as char,
        '⋅' | '∙' => '·',
        '∗' => '*',
        '−' => '-',
        _ => ch,
    }
}

fn canonical_math_key(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .map(canonical_math_char)
        .collect()
}

fn normalize_display_token(s: &str) -> String {
    s.chars()
        .map(|ch| match ch {
            '\u{1D400}'..='\u{1D7FF}' | '\u{210E}' => canonical_math_char(ch),
            '⋅' | '∙' => '·',
            _ => ch,
        })
        .collect()
}

fn is_math_operator_char(ch: char) -> bool {
    matches!(
        ch,
        '+' | '-' | '−' | '=' | '×' | '·' | '⋅' | '∙' | '*' | '∗' | '/' | '÷'
            | '<' | '>' | '≤' | '≥' | '≠' | '≈' | '≡' | '∼' | '≃' | '∝' | '±' | '∓'
            | '→' | '←' | '↔' | '⇒' | '⇐' | '⇔' | '↦'
            | '∈' | '∉' | '⊂' | '⊆' | '⊃' | '⊇' | '∪' | '∩' | '∀' | '∃' | '¬' | '∧' | '∨'
            | '∑' | '∏' | '∫' | '∂' | '∇' | '√' | '∞' | '⊕' | '⊗' | '⊥' | '∥' | '^' | '_' | '|'
    )
}

fn is_math_punct_char(ch: char) -> bool {
    matches!(ch, '(' | ')' | '[' | ']' | '{' | '}' | ',' | '.' | ':' | ';')
}

fn is_greek_char(ch: char) -> bool {
    ('\u{0370}'..='\u{03FF}').contains(&ch)
}

fn is_math_alnum_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric()
        || is_greek_char(ch)
        || ('\u{1D400}'..='\u{1D7FF}').contains(&ch)
        || ch == '\u{210E}'
        || matches!(ch, 'ℝ' | 'ℕ' | 'ℤ' | 'ℚ' | 'ℂ' | '𝔼' | 'ℙ')
}

/// True if a trimmed line looks like a single isolated KaTeX MathML token
/// (e.g. `s`, `(`, `A`, `,`, `=`, `×`, `·`, `e`, `∗`, `T`, `10`, `sin`, `trans`).
fn is_vertical_math_token_line(trimmed: &str) -> bool {
    if trimmed.is_empty() {
        return false;
    }
    let char_count = trimmed.chars().count();
    if char_count > 10 {
        return false;
    }
    if trimmed.chars().any(char::is_whitespace) {
        return false;
    }
    // Reject Markdown headings / fences / rules / bullet prefixes
    if trimmed.starts_with('#')
        || trimmed.starts_with("```")
        || trimmed == "---"
        || trimmed == "***"
        || trimmed == "___"
        || (trimmed.ends_with('.') && trimmed[..trimmed.len() - 1].chars().all(|c| c.is_ascii_digit()))
    {
        return false;
    }
    // Single operator or punctuation token
    if char_count == 1 {
        let ch = trimmed.chars().next().unwrap();
        return is_math_alnum_char(ch) || is_math_operator_char(ch) || is_math_punct_char(ch);
    }
    // Multi-char token (e.g. `12`, `0.5`, `trans`, `max`, `log`, `SO`, `x_i`, `T*`)
    trimmed.chars().all(|ch| {
        is_math_alnum_char(ch)
            || is_math_operator_char(ch)
            || matches!(ch, '.' | '\'' | '′')
    })
}

fn run_has_math_signal(tokens: &[&str]) -> bool {
    tokens.iter().any(|t| {
        t.chars()
            .any(|c| is_math_operator_char(c) || is_greek_char(c) || ('\u{1D400}'..='\u{1D7FF}').contains(&c))
    })
}

/// Join vertical KaTeX MathML tokens into a single clean, readable equation string.
fn join_math_tokens(tokens: &[&str]) -> String {
    let norm: Vec<String> = tokens.iter().map(|t| normalize_display_token(t)).collect();
    let mut out = String::new();

    for (idx, tok) in norm.iter().enumerate() {
        let prev = idx.checked_sub(1).and_then(|p| norm.get(p)).map(String::as_str);
        let next = norm.get(idx + 1).map(String::as_str);

        let is_spaced_binary = |s: &str| {
            matches!(
                s,
                "=" | "+" | "-" | "−" | "×" | "·" | "÷" | "≤" | "≥" | "≠" | "≈" | "≡"
                    | "→" | "←" | "↔" | "⇒" | "⇐" | "⇔" | "↦" | "∈" | "∉" | "⊂" | "⊆"
                    | "∪" | "∩" | "±" | "∓" | "<" | ">"
            )
        };

        // Detect likely subscript pattern in vertical MathML: e.g. `e` followed by `A` or `B` or `i`
        // when preceded by delimiter/operator or start of expression, and NOT a function call like `s(`.
        let attach_as_subscript = if let Some(p) = prev {
            let prev_is_single_base = p.chars().count() == 1
                && p.chars().all(|c| c.is_ascii_alphabetic() || is_greek_char(c));
            let cur_is_index = !tok.is_empty()
                && tok.chars().all(|c| c.is_ascii_alphanumeric() || is_greek_char(c))
                && (tok.chars().count() <= 5);
            let next_is_open_paren = next == Some("(");
            // If `prev` is lowercase/Greek single letter (e.g. `e`, `w`, `x`, `W`) and `tok` is
            // uppercase/index/digits (e.g. `A`, `B`, `1`, `trans`) without an operator between them:
            let prev_ch = p.chars().next().unwrap_or(' ');
            let cur_ch = tok.chars().next().unwrap_or(' ');
            prev_is_single_base
                && cur_is_index
                && !next_is_open_paren
                && ((prev_ch.is_ascii_lowercase() && (cur_ch.is_ascii_uppercase() || cur_ch.is_ascii_digit()))
                    || (prev_ch.is_ascii_uppercase() && tok.chars().count() >= 2 && tok.chars().all(|c| c.is_ascii_lowercase()))
                    || (prev_ch.is_ascii_uppercase() && cur_ch.is_ascii_digit()))
        } else {
            false
        };

        if attach_as_subscript {
            out.push('_');
            out.push_str(tok);
            continue;
        }

        if idx > 0 {
            let p = prev.unwrap_or("");
            if tok == "," || tok == ";" || tok == ")" || tok == "]" || tok == "}" {
                // no space before closing delimiters or commas
            } else if p == "," || p == ";" {
                out.push(' ');
            } else if p == "(" || p == "[" || p == "{" || p == "^" || p == "_" {
                // no space right after opening delimiters
            } else if tok == "(" && p.chars().all(|c| c.is_ascii_alphabetic() || is_greek_char(c)) {
                // function call `s(A, V, B)` — tight
            } else if is_spaced_binary(tok) {
                // Keep unary minus tight after `(` or `=`
                if (tok == "-" || tok == "−") && (p == "(" || p == "[" || is_spaced_binary(p)) {
                    out.push(' ');
                } else {
                    out.push(' ');
                }
            } else if is_spaced_binary(p) {
                out.push(' ');
            } else if tok == "*" || tok == "∗" || tok == "^" || tok == "_" || tok == "'" || tok == "′" {
                // tight superscript/star like `T*`
            } else {
                // adjacent tokens without operator (e.g. `2 x` or `sin x`)
                if p.chars().count() > 1 && tok.chars().all(is_math_alnum_char) {
                    out.push(' ');
                }
            }
        }
        out.push_str(tok);
    }
    out
}

/// Detect whether the lines starting at `start` form a KaTeX HTML visual echo
/// duplicating the canonical key of the immediately preceding MathML vertical run.
/// Returns `Some((end_exclusive, trailing_suffix))` where `trailing_suffix` is any
/// non-formula text (like `）` or `)，继续...`) attached to the last echo line.
fn match_katex_html_echo<'a>(
    lines: &[&'a str],
    start: usize,
    mathml_key: &str,
) -> Option<(usize, &'a str)> {
    if mathml_key.len() < 2 || start >= lines.len() {
        return None;
    }
    let mut scan = start;
    // Allow at most 1 blank line between MathML dump and HTML echo.
    if scan < lines.len() && lines[scan].trim().is_empty() {
        scan += 1;
    }
    if scan >= lines.len() {
        return None;
    }
    let first_trim = lines[scan].trim();
    if first_trim.is_empty() {
        return None;
    }
    // The HTML echo must start with the same first canonical char as the MathML run.
    let mathml_chars: Vec<char> = mathml_key.chars().collect();
    let first_key = canonical_math_key(first_trim);
    if first_key.is_empty() || first_key.chars().next() != mathml_chars.first().copied() {
        return None;
    }

    let mut matched_pos = 0usize;
    let mut last_matched_line = scan;
    let mut trailing_after_last: &'a str = "";
    let mut blank_streak = 0usize;
    let max_scan = (scan + mathml_chars.len().max(4) * 2 + 4).min(lines.len());

    let mut idx = scan;
    while idx < max_scan && matched_pos < mathml_chars.len() {
        let line = lines[idx];
        let trimmed = line.trim();
        if trimmed.is_empty() {
            blank_streak += 1;
            if blank_streak > 2 {
                break;
            }
            idx += 1;
            continue;
        }
        blank_streak = 0;

        // Walk characters of this line matching greedily against `mathml_chars[matched_pos..]`.
        let mut line_matched = 0usize;
        let mut last_byte_end = 0usize;
        let mut stopped_early = false;
        let mut cursor = matched_pos;

        for (byte_idx, ch) in line.char_indices() {
            if ch.is_whitespace() {
                continue;
            }
            let norm = canonical_math_char(ch);
            if cursor < mathml_chars.len() && mathml_chars[cursor] == norm {
                cursor += 1;
                line_matched += 1;
                last_byte_end = byte_idx + ch.len_utf8();
            } else if cursor + 1 < mathml_chars.len() && mathml_chars[cursor + 1] == norm {
                // Tolerate 1 skipped symbol (e.g. invisible times / minor visual omission)
                cursor += 2;
                line_matched += 1;
                last_byte_end = byte_idx + ch.len_utf8();
            } else {
                // Non-matching char: could be trailing prose like `），继续...` right after the formula
                stopped_early = true;
                break;
            }
        }

        if line_matched == 0 {
            break;
        }
        matched_pos = cursor;
        last_matched_line = idx;
        if stopped_early {
            trailing_after_last = &line[last_byte_end..];
            break;
        }
        idx += 1;
    }

    // Require strong coverage of the MathML key (at least 60% matched, and >= 2 chars)
    let required = ((mathml_chars.len() * 3) + 4) / 5; // ceil(0.6 * len)
    if matched_pos >= required.max(2) {
        Some((last_matched_line + 1, trailing_after_last))
    } else {
        None
    }
}

/// Detect and collapse KaTeX / MathJax browser copy-paste vertical formula dumps
/// into clean inline equations while leaving normal prose, lists, and fenced code
/// completely untouched.
pub fn sanitize_pasted_katex_text(input: &str) -> String {
    if !input.contains('\n') {
        return input.to_string();
    }
    let normalized = input.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized.split('\n').collect();
    let mut out_lines: Vec<String> = Vec::with_capacity(lines.len());
    let mut in_fence = false;
    let mut i = 0usize;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            out_lines.push(line.to_string());
            i += 1;
            continue;
        }
        if in_fence {
            out_lines.push(line.to_string());
            i += 1;
            continue;
        }

        // Check for a contiguous vertical run of single-token math lines
        if is_vertical_math_token_line(trimmed) {
            let run_start = i;
            let mut run_end = i;
            while run_end < lines.len() && is_vertical_math_token_line(lines[run_end].trim()) {
                run_end += 1;
            }
            let tokens: Vec<&str> = lines[run_start..run_end].iter().map(|l| l.trim()).collect();
            let mathml_key = canonical_math_key(&tokens.join(""));

            // Case 0: Both halves of a KaTeX duplicate (MathML + HTML) were single-token lines
            // and got absorbed into one contiguous run (e.g. `𝑇\n∗\nT\n∗` -> `T*`).
            let self_duplicated_half = if tokens.len() >= 4 && tokens.len() % 2 == 0 {
                let half = tokens.len() / 2;
                let left_key = canonical_math_key(&tokens[..half].join(""));
                let right_key = canonical_math_key(&tokens[half..].join(""));
                (!left_key.is_empty() && left_key == right_key && run_has_math_signal(&tokens[..half]))
                    .then_some(half)
            } else {
                None
            };

            if let Some(half) = self_duplicated_half {
                let formula = join_math_tokens(&tokens[..half]);
                i = run_end;
                let mut tail = String::new();
                if i < lines.len()
                    && lines[i]
                        .trim_start()
                        .starts_with(['）', ')', '，', '。', '；', '：', ','])
                {
                    tail.push_str(lines[i].trim_start());
                    i += 1;
                }
                stitch_formula_line(&mut out_lines, &formula, &tail);
                continue;
            }

            // Case 1: Vertical run followed by a KaTeX HTML duplicate echo (works even for short 2-token `𝑇\n∗\nT\n∗`!)
            let echo_match = if tokens.len() >= 2 && run_has_math_signal(&tokens) {
                match_katex_html_echo(&lines, run_end, &mathml_key)
            } else {
                None
            };

            // Case 2: Standalone MathML vertical dump (>= 5 tokens with explicit math operator/delimiter)
            let is_standalone_mathml = tokens.len() >= 5
                && run_has_math_signal(&tokens)
                && tokens.iter().any(|t| {
                    matches!(
                        *t,
                        "=" | "(" | ")" | "×" | "·" | "⋅" | "+" | "-" | "−" | "→" | "⇒"
                            | "≤" | "≥" | "≠" | "≈" | "∑" | "∫"
                    )
                });

            if let Some((after_echo, trailing)) = echo_match {
                let formula = join_math_tokens(&tokens);
                i = after_echo;
                let mut tail = trailing.to_string();
                if tail.is_empty()
                    && i < lines.len()
                    && lines[i]
                        .trim_start()
                        .starts_with(['）', ')', '，', '。', '；', '：', ','])
                {
                    tail.push_str(lines[i].trim_start());
                    i += 1;
                }
                stitch_formula_line(&mut out_lines, &formula, &tail);
                continue;
            } else if is_standalone_mathml {
                let formula = join_math_tokens(&tokens);
                i = run_end;
                let mut tail = String::new();
                if i < lines.len()
                    && lines[i]
                        .trim_start()
                        .starts_with(['）', ')', '，', '。', '；', '：', ','])
                {
                    tail.push_str(lines[i].trim_start());
                    i += 1;
                }
                stitch_formula_line(&mut out_lines, &formula, &tail);
                continue;
            }
        }

        out_lines.push(line.to_string());
        i += 1;
    }

    out_lines.join("\n")
}

/// Stitch a collapsed inline formula back onto the previous line if the previous
/// line ended with an open delimiter or trailing space (e.g. `CausalActionRoom（`
/// or `双极闭包 `), and attach any trailing closing delimiter (`）`, `)`) cleanly.
fn stitch_formula_line(out_lines: &mut Vec<String>, formula: &str, trailing: &str) {
    let should_attach_prev = out_lines.last().is_some_and(|prev| {
        let t = prev.trim_end();
        if t.is_empty() {
            return false;
        }
        prev.ends_with(' ')
            || t.ends_with('（')
            || t.ends_with('(')
            || t.ends_with('：')
            || t.ends_with(':')
            || t.ends_with('，')
            || t.ends_with(',')
            || t.ends_with("为")
            || t.ends_with("即")
    });

    if should_attach_prev && let Some(prev) = out_lines.last_mut() {
        prev.push_str(formula);
        if !trailing.is_empty() {
            prev.push_str(trailing);
        }
    } else if !trailing.is_empty() {
        out_lines.push(format!("{formula}{trailing}"));
    } else {
        out_lines.push(formula.to_string());
    }
}

// =========================================================================
// 2. PURE-RUST LATEX MATH PRETTIFIER (`$...$`, `$$...$$`, `\(...\)`, `\[...\]`)
// =========================================================================

fn to_superscript_char(ch: char) -> Option<char> {
    Some(match ch {
        '0' => '⁰',
        '1' => '¹',
        '2' => '²',
        '3' => '³',
        '4' => '⁴',
        '5' => '⁵',
        '6' => '⁶',
        '7' => '⁷',
        '8' => '⁸',
        '9' => '⁹',
        '+' => '⁺',
        '-' | '−' => '⁻',
        '=' => '⁼',
        '(' => '⁽',
        ')' => '⁾',
        'a' => 'ᵃ',
        'b' => 'ᵇ',
        'c' => 'ᶜ',
        'd' => 'ᵈ',
        'e' => 'ᵉ',
        'f' => 'ᶠ',
        'g' => 'ᵍ',
        'h' => 'ʰ',
        'i' => 'ⁱ',
        'j' => 'ʲ',
        'k' => 'ᵏ',
        'l' => 'ˡ',
        'm' => 'ᵐ',
        'n' => 'ⁿ',
        'o' => 'ᵒ',
        'p' => 'ᵖ',
        'r' => 'ʳ',
        's' => 'ˢ',
        't' => 'ᵗ',
        'u' => 'ᵘ',
        'v' => 'ᵛ',
        'w' => 'ʷ',
        'x' => 'ˣ',
        'y' => 'ʸ',
        'z' => 'ᶻ',
        'T' => 'ᵀ',
        '*' | '∗' => '*',
        _ => return None,
    })
}

fn to_subscript_char(ch: char) -> Option<char> {
    Some(match ch {
        '0' => '₀',
        '1' => '₁',
        '2' => '₂',
        '3' => '₃',
        '4' => '₄',
        '5' => '₅',
        '6' => '₆',
        '7' => '₇',
        '8' => '₈',
        '9' => '₉',
        '+' => '₊',
        '-' | '−' => '₋',
        '=' => '₌',
        '(' => '₍',
        ')' => '₎',
        'a' => 'ₐ',
        'e' => 'ₑ',
        'h' => 'ₕ',
        'i' => 'ᵢ',
        'j' => 'ⱼ',
        'k' => 'ₖ',
        'l' => 'ₗ',
        'm' => 'ₘ',
        'n' => 'ₙ',
        'o' => 'ₒ',
        'p' => 'ₚ',
        'r' => 'ᵣ',
        's' => 'ₛ',
        't' => 'ₜ',
        'u' => 'ᵤ',
        'v' => 'ᵥ',
        'x' => 'ₓ',
        _ => return None,
    })
}

fn try_unicode_script(s: &str, super_script: bool) -> Option<String> {
    if s.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(s.len() * 2);
    for ch in s.chars() {
        if ch.is_whitespace() {
            continue;
        }
        let mapped = if super_script {
            to_superscript_char(ch)?
        } else {
            to_subscript_char(ch)?
        };
        out.push(mapped);
    }
    (!out.is_empty()).then_some(out)
}

fn read_braced_group(chars: &[char], pos: usize) -> Option<(String, usize)> {
    let mut i = pos;
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    if i >= chars.len() {
        return None;
    }
    if chars[i] != '{' {
        // Single command or single character argument
        if chars[i] == '\\' {
            let start = i;
            i += 1;
            while i < chars.len() && chars[i].is_ascii_alphabetic() {
                i += 1;
            }
            if i == start + 1 && i < chars.len() {
                i += 1;
            }
            return Some((chars[start..i].iter().collect(), i));
        }
        return Some((chars[i].to_string(), i + 1));
    }
    let mut depth = 0usize;
    let start = i + 1;
    while i < chars.len() {
        match chars[i] {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((chars[start..i].iter().collect(), i + 1));
                }
            }
            _ => {}
        }
        i += 1;
    }
    Some((chars[start..].iter().collect(), chars.len()))
}

fn map_latex_symbol(cmd: &str) -> Option<&'static str> {
    Some(match cmd {
        // Greek lowercase
        "alpha" => "α",
        "beta" => "β",
        "gamma" => "γ",
        "delta" => "δ",
        "epsilon" | "varepsilon" => "ε",
        "zeta" => "ζ",
        "eta" => "η",
        "theta" | "vartheta" => "θ",
        "iota" => "ι",
        "kappa" => "κ",
        "lambda" => "λ",
        "mu" => "μ",
        "nu" => "ν",
        "xi" => "ξ",
        "pi" | "varpi" => "π",
        "rho" | "varrho" => "ρ",
        "sigma" | "varsigma" => "σ",
        "tau" => "τ",
        "upsilon" => "υ",
        "phi" | "varphi" => "φ",
        "chi" => "χ",
        "psi" => "ψ",
        "omega" => "ω",
        // Greek uppercase
        "Gamma" => "Γ",
        "Delta" => "Δ",
        "Theta" => "Θ",
        "Lambda" => "Λ",
        "Xi" => "Ξ",
        "Pi" => "Π",
        "Sigma" => "Σ",
        "Upsilon" => "Υ",
        "Phi" => "Φ",
        "Psi" => "Ψ",
        "Omega" => "Ω",
        // Operators & relations
        "times" => "×",
        "cdot" | "centerdot" => "·",
        "div" => "÷",
        "pm" => "±",
        "mp" => "∓",
        "le" | "leq" | "leqslant" => "≤",
        "ge" | "geq" | "geqslant" => "≥",
        "ne" | "neq" => "≠",
        "approx" => "≈",
        "equiv" => "≡",
        "sim" => "∼",
        "simeq" => "≃",
        "cong" => "≅",
        "propto" => "∝",
        "ll" => "≪",
        "gg" => "≫",
        "star" | "ast" => "∗",
        "circ" => "∘",
        "bullet" => "•",
        "oplus" => "⊕",
        "otimes" => "⊗",
        "odot" => "⊙",
        // Arrows
        "to" | "rightarrow" => "→",
        "leftarrow" | "gets" => "←",
        "leftrightarrow" => "↔",
        "Rightarrow" | "implies" => "⇒",
        "Leftarrow" => "⇐",
        "Leftrightarrow" | "iff" => "⇔",
        "mapsto" => "↦",
        "uparrow" => "↑",
        "downarrow" => "↓",
        // Calculus, logic & sets
        "sum" => "∑",
        "prod" => "∏",
        "int" => "∫",
        "iint" => "∬",
        "iiint" => "∭",
        "oint" => "∮",
        "partial" => "∂",
        "nabla" => "∇",
        "infty" => "∞",
        "in" => "∈",
        "notin" => "∉",
        "ni" => "∋",
        "subset" => "⊂",
        "subseteq" => "⊆",
        "supset" => "⊃",
        "supseteq" => "⊇",
        "cup" => "∪",
        "cap" => "∩",
        "setminus" => "∖",
        "emptyset" | "varnothing" => "∅",
        "forall" => "∀",
        "exists" => "∃",
        "neg" | "lnot" => "¬",
        "land" | "wedge" => "∧",
        "lor" | "vee" => "∨",
        "top" => "⊤",
        "bot" | "perp" => "⊥",
        "parallel" => "∥",
        "angle" => "∠",
        "triangle" => "△",
        "dots" | "ldots" => "…",
        "cdots" => "⋯",
        "vdots" => "⋮",
        "ddots" => "⋱",
        "ell" => "ℓ",
        "hbar" => "ℏ",
        "Re" => "ℜ",
        "Im" => "ℑ",
        "aleph" => "ℵ",
        "degree" => "°",
        "langle" => "⟨",
        "rangle" => "⟩",
        "lfloor" => "⌊",
        "rfloor" => "⌋",
        "lceil" => "⌈",
        "rceil" => "⌉",
        "Vert" | "lVert" | "rVert" => "‖",
        "mid" => " | ",
        "quad" => "  ",
        "qquad" => "    ",
        // Standard functions kept as readable names
        "sin" => "sin",
        "cos" => "cos",
        "tan" => "tan",
        "cot" => "cot",
        "sec" => "sec",
        "csc" => "csc",
        "arcsin" => "arcsin",
        "arccos" => "arccos",
        "arctan" => "arctan",
        "sinh" => "sinh",
        "cosh" => "cosh",
        "tanh" => "tanh",
        "log" => "log",
        "ln" => "ln",
        "exp" => "exp",
        "lim" => "lim",
        "sup" => "sup",
        "inf" => "inf",
        "max" => "max",
        "min" => "min",
        "arg" => "arg",
        "argmax" => "argmax",
        "argmin" => "argmin",
        "det" => "det",
        "dim" => "dim",
        "ker" => "ker",
        "rank" => "rank",
        "tr" => "tr",
        "Pr" => "Pr",
        "mod" | "bmod" => " mod ",
        _ => return None,
    })
}

fn map_blackboard(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            'R' => 'ℝ',
            'N' => 'ℕ',
            'Z' => 'ℤ',
            'Q' => 'ℚ',
            'C' => 'ℂ',
            'E' => '𝔼',
            'P' => 'ℙ',
            'H' => 'ℍ',
            _ => c,
        })
        .collect()
}

fn is_simple_atom(s: &str) -> bool {
    let t = s.trim();
    !t.is_empty()
        && !t.contains(' ')
        && !t.contains('+')
        && !t.contains('-')
        && !t.contains('=')
        && !t.contains('/')
}

/// Keep grids and non-Unicode scripts as separate native widgets in display math.
/// Inline runs and text-only previews still use the same parser's Unicode output.
#[derive(Debug, Default)]
pub(crate) struct MathLayout {
    pub boxed: bool,
    pub parts: Vec<MathPart>,
}

#[derive(Debug)]
pub(crate) enum MathPart {
    Text(String),
    Script { value: String, raised: bool },
    Grid { env: String, rows: Vec<Vec<String>> },
    Break,
}

impl MathLayout {
    fn flush(&mut self, out: &mut String) {
        let text = tidy_math(out);
        if !text.is_empty() {
            self.parts.push(MathPart::Text(text));
        }
        out.clear();
    }
}

pub(crate) fn layout_latex_math(latex: &str) -> MathLayout {
    let mut layout = MathLayout::default();
    format_math(latex, Some(&mut layout));
    layout
}

/// Split only top-level TeX alignment tabs and row commands, not source lines,
/// escaped punctuation or arguments such as `\text{R\&D}`. Incomplete/nested
/// environments fall back to the streaming text formatter without losing input.
fn read_grid(chars: &[char], start: usize, env: &str) -> Option<(Vec<Vec<String>>, usize)> {
    if !matches!(env, "matrix" | "bmatrix" | "pmatrix" | "vmatrix" | "Vmatrix"
        | "Bmatrix" | "cases" | "aligned" | "align" | "align*" | "gathered") {
        return None;
    }
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut depth = 0usize;
    let mut i = start;
    let mut cell = start;
    while i < chars.len() {
        let rest = &chars[i..];
        let end = rest.starts_with(&['\\', 'e', 'n', 'd', '{']);
        let newline = rest.starts_with(&['\\', '\\']);
        if depth == 0 && (end || newline || chars[i] == '&') {
            let raw: String = chars[cell..i].iter().collect();
            if !end || !raw.trim().is_empty() || !row.is_empty() {
                row.push(prettify_latex_math(&raw));
            }
            if (end || newline) && !row.is_empty() {
                rows.push(std::mem::take(&mut row));
            }
            if end {
                let (name, after) = read_braced_group(chars, i + 4)?;
                // Bound the number of native cells, including ragged-row padding.
                let width = rows.iter().map(Vec::len).max()?;
                return (name == env && width.saturating_mul(rows.len()) <= 1024)
                    .then_some((rows, after));
            }
            i += if newline { 2 } else { 1 };
            cell = i;
            continue;
        }
        match chars[i] {
            '\\' if rest.starts_with(&['\\', 'b', 'e', 'g', 'i', 'n', '{']) => return None,
            '\\' => i += 1,
            '{' => depth += 1,
            '}' => depth = depth.checked_sub(1)?,
            _ => {}
        }
        i += 1;
    }
    None
}

/// Format a LaTeX math expression into clean, readable Unicode typography.
pub fn prettify_latex_math(latex: &str) -> String {
    format_math(latex, None)
}

fn format_math(latex: &str, mut layout: Option<&mut MathLayout>) -> String {
    // Source wrapping is whitespace in TeX. Normalize before reading groups so
    // literal text arguments cannot leak source line breaks into the result.
    let chars: Vec<char> = latex.trim().chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .collect();
    let n = chars.len();
    let mut i = 0usize;
    let mut out = String::with_capacity(latex.len());

    while i < n {
        let ch = chars[i];
        match ch {
            '\\' => {
                if i + 1 >= n {
                    break;
                }
                let next = chars[i + 1];
                // LaTeX line break `\\` (e.g. inside aligned / matrix / cases)
                if next == '\\' {
                    if let Some(display) = layout.as_deref_mut() {
                        display.flush(&mut out);
                        display.parts.push(MathPart::Break);
                    } else {
                        out.push('\n');
                    }
                    i += 2;
                    continue;
                }
                // Escaped punctuation / spacing commands
                if !next.is_ascii_alphabetic() {
                    match next {
                        ',' | ':' | ';' | ' ' => out.push(' '),
                        '!' => {}
                        '{' | '}' | '%' | '$' | '&' | '#' | '_' => out.push(next),
                        '|' => out.push('‖'),
                        _ => out.push(next),
                    }
                    i += 2;
                    continue;
                }

                // Read `\command`
                let cmd_start = i + 1;
                let mut cmd_end = cmd_start;
                while cmd_end < n && chars[cmd_end].is_ascii_alphabetic() {
                    cmd_end += 1;
                }
                let cmd: String = chars[cmd_start..cmd_end].iter().collect();
                i = cmd_end;

                match cmd.as_str() {
                    // Sizing / display directives (strip cleanly)
                    "left" | "right" | "big" | "Big" | "bigg" | "Bigg" | "bigl" | "bigr"
                    | "Bigl" | "Bigr" | "displaystyle" | "textstyle" | "scriptstyle"
                    | "limits" | "nolimits" | "notag" | "nonumber" => {}

                    // A whole-expression box belongs to the card, not its text.
                    // Process its contents in the normal loop (including grids).
                    "boxed" => {
                        if let Some(display) = layout.as_deref_mut()
                            && cmd_start == 1
                            && let Some((_, after)) = read_braced_group(&chars, i)
                            && after == n && chars.last() == Some(&'}')
                        {
                            display.boxed = true;
                        }
                    }

                    // Environments (`\begin{bmatrix}` / `\end{bmatrix}` etc.)
                    "begin" => {
                        if let Some((env, next_i)) = read_braced_group(&chars, i) {
                            i = next_i;
                            if let Some(display) = layout.as_deref_mut()
                                && let Some((rows, after)) = read_grid(&chars, i, &env)
                            {
                                display.flush(&mut out);
                                display.parts.push(MathPart::Grid { env, rows });
                                i = after;
                                continue;
                            }
                            match env.trim() {
                                "bmatrix" => out.push('['),
                                "pmatrix" => out.push('('),
                                "vmatrix" => out.push('|'),
                                "Vmatrix" => out.push('‖'),
                                "Bmatrix" | "cases" => out.push('{'),
                                _ => {}
                            }
                        }
                    }
                    "end" => {
                        if let Some((env, next_i)) = read_braced_group(&chars, i) {
                            i = next_i;
                            match env.trim() {
                                "bmatrix" => out.push(']'),
                                "pmatrix" => out.push(')'),
                                "vmatrix" => out.push('|'),
                                "Vmatrix" => out.push('‖'),
                                "Bmatrix" => out.push('}'),
                                _ => {}
                            }
                        }
                    }

                    // Fractions `\frac{num}{den}`
                    "frac" | "dfrac" | "tfrac" => {
                        if let Some((num_raw, after_num)) = read_braced_group(&chars, i)
                            && let Some((den_raw, after_den)) = read_braced_group(&chars, after_num)
                        {
                            let num = prettify_latex_math(&num_raw);
                            let den = prettify_latex_math(&den_raw);
                            let fmt_part = |s: &str| {
                                if is_simple_atom(s) {
                                    s.to_string()
                                } else {
                                    format!("({s})")
                                }
                            };
                            out.push_str(&format!("{} / {}", fmt_part(&num), fmt_part(&den)));
                            i = after_den;
                        }
                    }

                    // Square / nth root `\sqrt[n]{x}` or `\sqrt{x}`
                    "sqrt" => {
                        let mut root_deg = None;
                        while i < n && chars[i].is_whitespace() {
                            i += 1;
                        }
                        if i < n && chars[i] == '[' {
                            if let Some(close) = chars[i + 1..].iter().position(|&c| c == ']') {
                                let deg_raw: String = chars[i + 1..i + 1 + close].iter().collect();
                                root_deg = Some(prettify_latex_math(&deg_raw));
                                i += close + 2;
                            }
                        }
                        if let Some((rad_raw, after_rad)) = read_braced_group(&chars, i) {
                            let rad = prettify_latex_math(&rad_raw);
                            if let Some(deg) = root_deg {
                                if let Some(sup) = try_unicode_script(&deg, true) {
                                    out.push_str(&sup);
                                } else {
                                    out.push_str(&format!("^{deg}"));
                                }
                            }
                            if is_simple_atom(&rad) {
                                out.push('√');
                                out.push_str(&rad);
                            } else {
                                out.push_str(&format!("√({rad})"));
                            }
                            i = after_rad;
                        } else {
                            out.push('√');
                        }
                    }

                    // Accents (`\hat{x}`, `\bar{x}`, `\vec{v}`, `\tilde{x}`, `\dot{x}`)
                    "hat" | "widehat" | "bar" | "overline" | "vec" | "tilde" | "widetilde"
                    | "dot" => {
                        let comb = match cmd.as_str() {
                            "hat" | "widehat" => '\u{0302}',
                            "bar" | "overline" => '\u{0304}',
                            "vec" => '\u{20D7}',
                            "tilde" | "widetilde" => '\u{0303}',
                            "dot" => '\u{0307}',
                            _ => '\u{0302}',
                        };
                        if let Some((arg_raw, next_i)) = read_braced_group(&chars, i) {
                            let inner = prettify_latex_math(&arg_raw);
                            if inner.chars().count() == 1 {
                                out.push_str(&inner);
                                out.push(comb);
                            } else {
                                out.push_str(&inner);
                            }
                            i = next_i;
                        }
                    }

                    // Text & font wrappers
                    "text" | "textrm" | "textit" | "textbf" | "mathrm" | "mathit" | "mathbf"
                    | "boldsymbol" | "bm" | "mathcal" | "mathfrak" | "mathsf" | "mathtt"
                    | "operatorname" | "mbox" => {
                        if let Some((arg_raw, next_i)) = read_braced_group(&chars, i) {
                            if matches!(cmd.as_str(), "text" | "textrm" | "textit" | "textbf" | "mbox") {
                                out.push_str(&arg_raw);
                            } else {
                                out.push_str(&prettify_latex_math(&arg_raw));
                            }
                            i = next_i;
                        }
                    }
                    "mathbb" => {
                        if let Some((arg_raw, next_i)) = read_braced_group(&chars, i) {
                            out.push_str(&map_blackboard(&arg_raw));
                            i = next_i;
                        }
                    }

                    // Known math symbols & functions
                    _ => {
                        if let Some(sym) = map_latex_symbol(&cmd) {
                            out.push_str(sym);
                        } else {
                            out.push_str(&cmd);
                        }
                    }
                }
            }

            '^' => {
                if let Some((arg_raw, next_i)) = read_braced_group(&chars, i + 1) {
                    let inner = prettify_latex_math(&arg_raw);
                    if let Some(sup) = try_unicode_script(&inner, true) {
                        out.push_str(&sup);
                    } else if let Some(display) = layout.as_deref_mut() {
                        display.flush(&mut out);
                        display.parts.push(MathPart::Script { value: inner, raised: true });
                    } else if inner.chars().count() == 1 {
                        out.push('^');
                        out.push_str(&inner);
                    } else {
                        out.push_str(&format!("^({inner})"));
                    }
                    i = next_i;
                } else {
                    out.push('^');
                    i += 1;
                }
            }

            '_' => {
                if let Some((arg_raw, next_i)) = read_braced_group(&chars, i + 1) {
                    let inner = prettify_latex_math(&arg_raw);
                    if let Some(sub) = try_unicode_script(&inner, false) {
                        out.push_str(&sub);
                    } else if let Some(display) = layout.as_deref_mut() {
                        display.flush(&mut out);
                        display.parts.push(MathPart::Script { value: inner, raised: false });
                    } else {
                        out.push('_');
                        out.push_str(&inner);
                    }
                    i = next_i;
                } else {
                    out.push('_');
                    i += 1;
                }
            }

            // Alignment tab inside aligned/matrix/cases
            '&' => {
                out.push_str("  ");
                i += 1;
            }

            // Grouping braces (render contents cleanly)
            '{' | '}' => {
                i += 1;
            }

            _ => {
                out.push(ch);
                i += 1;
            }
        }
    }

    if let Some(display) = layout {
        display.flush(&mut out);
        return String::new();
    }
    tidy_math(&out)
}

fn tidy_math(out: &str) -> String {
    // Only explicit TeX row breaks remain at this point.
    out.split('\n')
        .map(|line| {
            let mut clean = String::with_capacity(line.len());
            let mut prev_space = false;
            for ch in line.trim().chars() {
                if ch == ' ' {
                    if !prev_space {
                        clean.push(' ');
                    }
                    prev_space = true;
                } else {
                    clean.push(ch);
                    prev_space = false;
                }
            }
            clean
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn katex_sanitizer_repairs_vertical_mathml_and_deduplicates_html_echo() {
        let pasted = "\
与基础自然例一起在线训练 CausalActionRoom（
s
(
A
,
V
,
B
)
=
(
e
A
×
e
B
)
·
v
s(A,V,B)=(e
A

×e
B
)⋅v）";
        let cleaned = sanitize_pasted_katex_text(pasted);
        assert!(
            !cleaned.contains("\n(\n"),
            "vertical MathML tokens should be collapsed: {cleaned}"
        );
        assert_eq!(
            cleaned.matches("s(").count(),
            1,
            "duplicate HTML visual echo must be removed: {cleaned}"
        );
        assert!(
            cleaned.contains("CausalActionRoom（s(A, V, B) = (e_A × e_B) · v）"),
            "expected clean inline equation, got: {cleaned}"
        );
    }

    #[test]
    fn katex_sanitizer_repairs_short_unicode_math_italic_duplicate() {
        let pasted = "必须把主语-谓词-极性绑定 (DirectedLogicCone 双极闭包 \n𝑇\n∗\nT\n∗\n) 与常识桥结合";
        let cleaned = sanitize_pasted_katex_text(pasted);
        assert!(
            cleaned.contains("双极闭包 T∗) 与常识桥结合"),
            "expected collapsed T∗ inline, got: {cleaned}"
        );
        assert!(
            !cleaned.contains('\n') || cleaned.lines().count() <= 2,
            "vertical T* tokens should collapse: {cleaned}"
        );
    }

    #[test]
    fn katex_sanitizer_preserves_normal_markdown_lists_and_code_blocks() {
        let normal = "请检查：\n1. 第一项\n2. 第二项\n- a\n- b\n```rust\nlet x =\n(\na\n+\nb\n);\n```";
        assert_eq!(sanitize_pasted_katex_text(normal), normal);
    }

    #[test]
    fn latex_prettifier_formats_common_math_constructs() {
        assert_eq!(
            prettify_latex_math(r"s(A, V, B) = (e_A \times e_B) \cdot v"),
            "s(A, V, B) = (e_A × e_B) · v"
        );
        assert_eq!(
            prettify_latex_math(r"\frac{a + b}{2} \le \sqrt{x^2 + y_1^2}"),
            "(a + b) / 2 ≤ √(x² + y₁²)"
        );
        assert_eq!(
            prettify_latex_math(r"\sum_{i=1}^{n} \alpha_i x_i \in \mathbb{R}"),
            "∑ᵢ₌₁ⁿ αᵢ xᵢ ∈ ℝ"
        );
        assert_eq!(prettify_latex_math(r"T^*"), "T*");
    }

    #[test]
    fn source_wraps_are_not_tex_row_breaks() {
        assert_eq!(prettify_latex_math("X_i=\r\n  H_{ii}^{-1}(b_i-H_{ie}X_e)"),
                   "Xᵢ= Hᵢᵢ⁻¹(bᵢ-HᵢₑXₑ)");
        assert_eq!(prettify_latex_math("a\\\\\n  b"), "a\nb");
        assert_eq!(prettify_latex_math("\\boxed{\n\\frac{a\n + b}{2}\n}"), "(a + b) / 2");
        let layout = layout_latex_math("\\boxed{\nH_K=\nH_{ee}-H_{ei}H_{ii}^{-1}H_{ie}\n}");
        assert!(layout.boxed);
        assert!(matches!(layout.parts.as_slice(), [
            MathPart::Text(h), MathPart::Script { value, raised: false }, MathPart::Text(rhs)
        ] if h == "H" && value == "K" && rhs == "= Hₑₑ-HₑᵢHᵢᵢ⁻¹Hᵢₑ"));
    }

    #[test]
    fn explicit_rows_and_escaped_tabs_stay_inside_their_environment() {
        let layout = layout_latex_math(r"\boxed{\begin{aligned}
            A &= \text{R\&D}\\
            B &= 2
        \end{aligned}}");
        assert!(layout.boxed);
        let [MathPart::Grid { env, rows }] = layout.parts.as_slice() else { panic!("{layout:?}") };
        assert_eq!(env, "aligned");
        assert_eq!(rows, &[["A", r"= R\&D"], ["B", "= 2"]]);
        let partial = layout_latex_math(r"\begin{bmatrix}a&b\\c");
        assert!(matches!(partial.parts.last(), Some(MathPart::Text(s)) if s == "c"));
    }
}
