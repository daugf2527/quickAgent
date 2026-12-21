//! Hashline content anchors (`line#hash`, e.g. `42#a3f1`) for drift-resilient line edits.
//! Verifies line content hashes before editing and auto-relocates unique nearby line shifts (±40 lines).

use super::normalize;

/// Compute a compact 4-hex-char deterministic FNV-1a content hash for one source line
/// (normalized for line endings and trailing spaces/tabs).
pub fn line_hash(line: &str) -> String {
    let trimmed = line.trim_end_matches(['\r', '\n', ' ', '\t']);
    let mut h: u32 = 0x811c_9dc5;
    for b in trimmed.as_bytes() {
        h ^= u32::from(*b);
        h = h.wrapping_mul(0x0100_0193);
    }
    let folded = ((h >> 16) ^ (h & 0xffff)) as u16;
    format!("{folded:04x}")
}

/// Format a line as `L<line>#<hash>|<text>` for compact hash-verified excerpts.
pub fn format_hashed_line(line_1based: usize, text: &str) -> String {
    let clean = text.trim_end_matches(['\r', '\n']);
    format!("L{line_1based}#{}|{clean}", line_hash(clean))
}

fn parse_anchor(raw: &str) -> std::result::Result<(usize, String), String> {
    let s = raw.trim();
    let s = s.strip_prefix('L').or_else(|| s.strip_prefix('l')).unwrap_or(s);
    let Some((line_str, hash_str)) = s.split_once('#') else {
        return Err(format!(
            "invalid hashline anchor `{raw}`: expected `<line>#<hash>` (e.g. `42#a3f1`)"
        ));
    };
    let line = line_str
        .trim()
        .parse::<usize>()
        .ok()
        .filter(|&n| n >= 1)
        .ok_or_else(|| format!("invalid line number in hashline anchor `{raw}`"))?;
    let hash = hash_str.trim().to_ascii_lowercase();
    if !(2..=8).contains(&hash.len()) || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!(
            "invalid hex hash in hashline anchor `{raw}`: expected 2-4 hex digits after `#`"
        ));
    }
    Ok((line, hash))
}

fn hash_matches(actual: &str, expected: &str) -> bool {
    actual.starts_with(expected)
}

/// Resolve a hashline anchor (`42#a3f1` or `L42#a3`) to a verified 1-based line number.
/// If line `42` shifted within ±40 lines due to prior edits, uniquely auto-relocates it.
pub fn resolve_hash_anchor(source: &str, anchor: &str) -> std::result::Result<usize, String> {
    let (hint_line, expected_hash) = parse_anchor(anchor)?;
    let norm = normalize(source);
    let lines: Vec<&str> = norm
        .split_inclusive('\n')
        .map(|l| l.strip_suffix('\n').unwrap_or(l))
        .collect();
    if lines.is_empty() {
        return Err(format!("hashline anchor `{anchor}` failed: file is empty"));
    }

    // Fast path: exact line matches
    if hint_line <= lines.len() {
        let actual = line_hash(lines[hint_line - 1]);
        if hash_matches(&actual, &expected_hash) {
            return Ok(hint_line);
        }
    }

    // Drift recovery: search within ±40 lines for a unique matching line hash
    let lo = hint_line.saturating_sub(40).max(1);
    let hi = (hint_line + 40).min(lines.len());
    let mut hits: Vec<usize> = Vec::new();
    for ln in lo..=hi {
        if hash_matches(&line_hash(lines[ln - 1]), &expected_hash) {
            hits.push(ln);
        }
    }
    if hits.len() == 1 {
        return Ok(hits[0]);
    }

    let preview_lo = hint_line.saturating_sub(3).max(1);
    let preview_hi = (hint_line + 3).min(lines.len());
    let nearby: Vec<String> = (preview_lo..=preview_hi)
        .map(|ln| format_hashed_line(ln, lines[ln - 1]))
        .collect();
    if hits.len() > 1 {
        let hit_str = hits
            .iter()
            .map(|n| n.to_string())
            .collect::<Vec<_>>()
            .join(", ");
        Err(format!(
            "hashline anchor `{anchor}` drifted and matched multiple nearby lines ({hit_str}); nearby lines:\n{}",
            nearby.join("\n")
        ))
    } else {
        Err(format!(
            "hashline anchor `{anchor}` did not match line {hint_line} or any line within ±40 lines; actual nearby lines:\n{}",
            nearby.join("\n")
        ))
    }
}
