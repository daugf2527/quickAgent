//! Locate delimiter and literal errors when proc_macro2 reports a generic lex failure.

pub(super) fn first_error(source: &str) -> Option<(usize, String)> {
    let bytes = source.as_bytes();
    let mut cursor = 0;
    if let Some(rest) = source.strip_prefix("#!")
        && !rest.trim_start().starts_with('[')
    {
        cursor = source.find('\n').unwrap_or(bytes.len());
    }
    let mut delimiters = Vec::new();
    while let Some(&byte) = bytes.get(cursor) {
        let start = cursor;
        let tail = &bytes[start..];
        cursor += 1;
        if tail.starts_with(b"//") {
            cursor = start + tail.iter().position(|&b| b == b'\n').unwrap_or(tail.len());
        } else if tail.starts_with(b"/*") {
            let Some(end) = block_comment_end(bytes, start + 2) else {
                return Some((start, "unterminated block comment".into()));
            };
            cursor = end;
        } else if let Some((opening, hashes)) = raw_string_start(tail) {
            let Some(end) = raw_string_end(bytes, start + opening, hashes) else {
                return Some((start, "unterminated raw string literal".into()));
            };
            cursor = end;
        } else if byte == b'"' {
            let Some(end) = quoted_end(bytes, cursor, byte) else {
                return Some((start, "unterminated string literal".into()));
            };
            cursor = end;
        } else if byte == b'\'' {
            if let Some(len) = lifetime_len(&source[cursor..]) {
                cursor += len;
            } else {
                let Some(end) = quoted_end(bytes, cursor, byte) else {
                    return Some((start, "unterminated character literal".into()));
                };
                cursor = end;
            }
        } else if matches!(byte, b'{' | b'(' | b'[') {
            delimiters.push((start, byte));
        } else if let Some(expected_open) = match byte {
            b'}' => Some(b'{'),
            b')' => Some(b'('),
            b']' => Some(b'['),
            _ => None,
        } {
            if let Some((_, open)) = delimiters.pop() {
                if open != expected_open {
                    let expected = matching_close(open);
                    return Some((
                        start,
                        format!(
                            "mismatched closing delimiter `{}` (expected `{expected}`)",
                            char::from(byte)
                        ),
                    ));
                }
            } else {
                return Some((
                    start,
                    format!("unexpected closing delimiter `{}`", char::from(byte)),
                ));
            }
        } else if identifier_byte(byte) {
            // Consume whole tokens so the `r` in, e.g., `identifier#"..."`
            // cannot be mistaken for the start of a raw string.
            while bytes.get(cursor).is_some_and(|&b| identifier_byte(b)) {
                cursor += 1;
            }
        }
    }
    delimiters.pop().map(|(start, open)| {
        let close = matching_close(open);
        (
            start,
            format!(
                "unclosed delimiter `{}` (expected `{close}`)",
                char::from(open)
            ),
        )
    })
}

fn identifier_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || !b.is_ascii()
}

fn matching_close(open: u8) -> char {
    match open {
        b'{' => '}',
        b'(' => ')',
        b'[' => ']',
        _ => unreachable!(),
    }
}

fn block_comment_end(bytes: &[u8], mut cursor: usize) -> Option<usize> {
    let mut depth = 1;
    while cursor < bytes.len() {
        if bytes[cursor..].starts_with(b"/*") {
            depth += 1;
            cursor += 2;
        } else if bytes[cursor..].starts_with(b"*/") {
            depth -= 1;
            cursor += 2;
            if depth == 0 {
                return Some(cursor);
            }
        } else {
            cursor += 1;
        }
    }
    None
}

// Returns the offset of the raw string body and the number of closing hashes.
fn raw_string_start(tail: &[u8]) -> Option<(usize, usize)> {
    let prefix = match tail {
        [b'b' | b'c', b'r', ..] => 2,
        [b'r', ..] => 1,
        _ => return None,
    };
    let hashes = tail[prefix..].iter().take_while(|&&b| b == b'#').count();
    (tail.get(prefix + hashes) == Some(&b'"')).then_some((prefix + hashes + 1, hashes))
}

fn raw_string_end(bytes: &[u8], mut cursor: usize, hashes: usize) -> Option<usize> {
    while let Some(&byte) = bytes.get(cursor) {
        cursor += 1;
        if byte == b'"'
            && bytes
                .get(cursor..cursor + hashes)
                .is_some_and(|s| s.iter().all(|&b| b == b'#'))
        {
            return Some(cursor + hashes);
        }
    }
    None
}

fn quoted_end(bytes: &[u8], mut cursor: usize, quote: u8) -> Option<usize> {
    while let Some(&byte) = bytes.get(cursor) {
        cursor += 1;
        match byte {
            b'\\' => cursor += 1,
            b if b == quote => return Some(cursor),
            b'\n' | b'\r' if quote == b'\'' => return None,
            _ => {}
        }
    }
    None
}

// `'a` / `'_` are lifetimes or labels; `'a'` and `'_'
// are quoted characters. Non-ASCII bytes are accepted in identifier runs.
fn lifetime_len(tail: &str) -> Option<usize> {
    let bytes = tail.as_bytes();
    let first = *bytes.first()?;
    if !(first.is_ascii_alphabetic() || first == b'_' || !first.is_ascii()) {
        return None;
    }
    let len = bytes.iter().take_while(|&&b| identifier_byte(b)).count();
    (bytes.get(len) != Some(&b'\'')).then_some(len)
}
