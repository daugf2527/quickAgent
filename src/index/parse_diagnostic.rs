use std::fmt::Display;

pub(super) fn clipped(text: &str, max_chars: usize) -> &str {
    text.char_indices()
        .nth(max_chars)
        .map_or(text, |(end, _)| &text[..end])
}

pub(super) fn source_line(source: &str, line: usize) -> &str {
    // Keep the empty final line for diagnostics positioned at EOF after a newline.
    source
        .split('\n')
        .nth(line - 1)
        .unwrap_or_default()
        .trim_end_matches('\r')
}

pub(super) fn format(line: usize, col: usize, reason: impl Display, source_line: &str) -> String {
    format!("L{line}:{col}: {reason} | {}", clipped(source_line, 160))
}

#[derive(Debug)]
pub(super) struct SyntaxDiagnostic<'a> {
    line: usize,
    col: usize,
    pub kind: &'static str,
    pub message: String,
    pub source_line: &'a str,
}

pub(super) fn char_column(line: &str, column: usize) -> usize {
    let byte = line.floor_char_boundary(column.min(line.len()));
    line[..byte].chars().count() + 1
}

pub(super) fn at_byte(source: &str, offset: usize, reason: impl Display) -> String {
    let prefix = &source[..source.floor_char_boundary(offset.min(source.len()))];
    let line = prefix.bytes().filter(|&byte| byte == b'\n').count() + 1;
    let col = prefix
        .rsplit('\n')
        .next()
        .unwrap_or_default()
        .chars()
        .count()
        + 1;
    format(line, col, reason, source_line(source, line))
}

/// Visit only branches that contain errors; retain equal diagnostics on different lines.
pub(super) fn tree_sitter_diagnostics<'a>(
    root: tree_sitter::Node<'_>,
    source: &'a str,
) -> Vec<SyntaxDiagnostic<'a>> {
    if !root.has_error() {
        return Vec::new();
    }
    let lines = source.split('\n').collect::<Vec<_>>();
    let mut diagnostics = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut cursor = root.walk();
    loop {
        let node = cursor.node();
        if node.is_error() || node.is_missing() {
            let pos = node.start_position();
            let source_line = lines
                .get(pos.row)
                .copied()
                .unwrap_or_default()
                .trim_end_matches('\r');
            let col = char_column(source_line, pos.column);
            let (kind, message) = if node.is_missing() {
                ("missing", format!("MISSING {}", node.kind()))
            } else {
                let snippet = source
                    .get(node.byte_range())
                    .unwrap_or_default()
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .trim();
                (
                    "syntax_error",
                    format!("syntax error near {:?}", clipped(snippet, 48)),
                )
            };
            if seen.insert((pos.row, col, kind, message.clone())) {
                diagnostics.push(SyntaxDiagnostic {
                    line: pos.row + 1,
                    col,
                    kind,
                    message,
                    source_line,
                });
            }
        }
        if node.has_error() && cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return diagnostics;
            }
        }
    }
}

pub(super) fn summarize(diagnostics: &[SyntaxDiagnostic<'_>]) -> Option<String> {
    const MAX_ERRORS: usize = 3;
    if diagnostics.is_empty() {
        return None;
    }
    let mut lines = diagnostics
        .iter()
        .take(MAX_ERRORS)
        .map(|d| format(d.line, d.col, &d.message, d.source_line))
        .collect::<Vec<_>>();
    if diagnostics.len() > MAX_ERRORS {
        lines.push(format!(
            "(+{} more syntax errors)",
            diagnostics.len() - MAX_ERRORS
        ));
    }
    Some(lines.join("\n"))
}
