//! Lightweight LSP 3.17 types, JSON-RPC `Content-Length` framing, and text edit applier.

use crate::uri::position_to_byte_offset;
use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LspServerKind {
    RustAnalyzer,
    TypeScript,
    Python,
    Gopls,
    Clangd,
}

impl LspServerKind {
    pub fn from_path(path: &str) -> Option<Self> {
        let ext = path
            .rsplit('.')
            .next()
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            "rs" => Some(Self::RustAnalyzer),
            "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" => Some(Self::TypeScript),
            "py" | "pyi" => Some(Self::Python),
            "go" => Some(Self::Gopls),
            "c" | "h" | "cc" | "cpp" | "cxx" | "hpp" => Some(Self::Clangd),
            _ => None,
        }
    }

    pub fn language_id(path: &str) -> &'static str {
        let ext = path
            .rsplit('.')
            .next()
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            "rs" => "rust",
            "ts" => "typescript",
            "tsx" => "typescriptreact",
            "js" | "mjs" | "cjs" => "javascript",
            "jsx" => "javascriptreact",
            "py" | "pyi" => "python",
            "go" => "go",
            "c" | "h" => "c",
            "cc" | "cpp" | "cxx" | "hpp" => "cpp",
            _ => "plaintext",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::RustAnalyzer => "rust-analyzer",
            Self::TypeScript => "ts-language-server",
            Self::Python => "pyright",
            Self::Gopls => "gopls",
            Self::Clangd => "clangd",
        }
    }

    /// Candidate `(binary_name, args)` in preference order.
    pub fn candidates(self) -> &'static [(&'static str, &'static [&'static str])] {
        match self {
            Self::RustAnalyzer => &[("rust-analyzer", &[])],
            Self::TypeScript => &[
                ("typescript-language-server", &["--stdio"]),
                ("vtsls", &["--stdio"]),
            ],
            Self::Python => &[
                ("basedpyright-langserver", &["--stdio"]),
                ("pyright-langserver", &["--stdio"]),
                ("pylsp", &[]),
            ],
            Self::Gopls => &[("gopls", &["serve"])],
            Self::Clangd => &[("clangd", &[])],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum LspSeverity {
    Error = 1,
    Warning = 2,
    Information = 3,
    Hint = 4,
}

impl LspSeverity {
    pub fn from_lsp(code: Option<u64>) -> Self {
        match code {
            Some(1) => Self::Error,
            Some(2) => Self::Warning,
            Some(3) => Self::Information,
            _ => Self::Hint,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Error => "错误",
            Self::Warning => "警告",
            Self::Information => "提示",
            Self::Hint => "建议",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspDiagnostic {
    pub path: String,
    pub line: usize,
    pub col: usize,
    pub end_line: usize,
    pub end_col: usize,
    pub severity: LspSeverity,
    pub code: Option<String>,
    pub source: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspLocation {
    pub path: String,
    pub abs_path: String,
    pub line: usize,
    pub col: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspHover {
    pub contents: String,
    pub line: usize,
    pub col: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspCompletionItem {
    pub label: String,
    pub detail: Option<String>,
    pub insert_text: String,
    pub kind: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LspTextEdit {
    pub start_line: u32,
    pub start_utf16_col: u32,
    pub end_line: u32,
    pub end_utf16_col: u32,
    pub new_text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LspServerStatus {
    Idle,
    Starting(String),
    Ready(String),
    Unavailable(String),
    Error(String),
}

#[derive(Debug, Clone)]
pub enum LspEvent {
    Status {
        workspace: String,
        kind: LspServerKind,
        status: LspServerStatus,
    },
    Diagnostics {
        workspace: String,
        path: String,
        items: Vec<LspDiagnostic>,
    },
}

/// Write a single LSP JSON-RPC frame (`Content-Length: N\r\n\r\n<json>`).
pub async fn write_lsp_message<W: AsyncWrite + Unpin>(writer: &mut W, payload: &Value) -> Result<()> {
    let body = serde_json::to_vec(payload).context("serialize LSP JSON-RPC message")?;
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    writer.write_all(header.as_bytes()).await?;
    writer.write_all(&body).await?;
    writer.flush().await?;
    Ok(())
}

/// Read a single LSP JSON-RPC frame. Returns `Ok(None)` on clean EOF.
pub async fn read_lsp_message<R: AsyncBufRead + Unpin>(reader: &mut R) -> Result<Option<Value>> {
    let mut content_length: Option<usize> = None;
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).await?;
        if n == 0 {
            return Ok(None);
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':')
            && k.trim().eq_ignore_ascii_case("content-length")
        {
            content_length = v.trim().parse::<usize>().ok();
        }
    }
    let len = content_length.ok_or_else(|| anyhow!("LSP frame missing Content-Length header"))?;
    if len > 32 * 1024 * 1024 {
        return Err(anyhow!("LSP frame exceeds 32 MiB safety limit ({len} bytes)"));
    }
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf).await?;
    let value: Value = serde_json::from_slice(&buf).context("parse LSP JSON payload")?;
    Ok(Some(value))
}

/// Apply a set of LSP `TextEdit`s cleanly by sorting in reverse document order.
pub fn apply_text_edits(original: &str, edits: &[LspTextEdit]) -> String {
    if edits.is_empty() {
        return original.to_owned();
    }
    let mut resolved: Vec<(usize, usize, &str)> = edits
        .iter()
        .map(|e| {
            let s = position_to_byte_offset(original, e.start_line, e.start_utf16_col);
            let t = position_to_byte_offset(original, e.end_line, e.end_utf16_col);
            (s.min(t), s.max(t), e.new_text.as_str())
        })
        .collect();
    resolved.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));

    let mut out = original.to_owned();
    let mut prev_start = usize::MAX;
    for (s, e, replacement) in resolved {
        if e > prev_start || !out.is_char_boundary(s) || !out.is_char_boundary(e) {
            continue;
        }
        out.replace_range(s..e, replacement);
        prev_start = s;
    }
    out
}

/// Extract clean readable text from an LSP `Hover.contents` value (MarkupContent / MarkedString / Array).
pub fn parse_hover_contents(value: &Value) -> Option<String> {
    let contents = value.get("contents")?;
    if let Some(s) = contents.as_str() {
        let t = s.trim();
        return (!t.is_empty()).then(|| t.to_owned());
    }
    if let Some(obj) = contents.as_object()
        && let Some(val) = obj.get("value").and_then(|v| v.as_str())
    {
        let t = val.trim();
        return (!t.is_empty()).then(|| t.to_owned());
    }
    if let Some(arr) = contents.as_array() {
        let parts: Vec<String> = arr
            .iter()
            .filter_map(|item| {
                if let Some(s) = item.as_str() {
                    Some(s.trim().to_owned())
                } else {
                    item.get("value")
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim().to_owned())
                }
            })
            .filter(|s| !s.is_empty())
            .collect();
        if !parts.is_empty() {
            return Some(parts.join("\n\n"));
        }
    }
    None
}

/// Parse LSP `Location | Location[] | LocationLink[]` into normalized locations.
pub fn parse_locations(value: &Value, workspace: &std::path::Path) -> Vec<LspLocation> {
    let mut raw_items = Vec::new();
    if let Some(arr) = value.as_array() {
        raw_items.extend(arr.iter());
    } else if value.is_object() {
        raw_items.push(value);
    }
    let mut out = Vec::new();
    for item in raw_items {
        let uri = item
            .get("uri")
            .or_else(|| item.get("targetUri"))
            .and_then(|v| v.as_str());
        let range = item
            .get("range")
            .or_else(|| item.get("targetSelectionRange"))
            .or_else(|| item.get("targetRange"));
        let (Some(uri), Some(range)) = (uri, range) else {
            continue;
        };
        let Some(abs) = crate::uri::file_uri_to_path(uri) else {
            continue;
        };
        let abs_str = crate::uri::normalize_slashes(&abs.to_string_lossy());
        let rel_str =
            crate::uri::uri_to_relative_posix(uri, workspace).unwrap_or_else(|| abs_str.clone());
        let start = range.get("start");
        let line = start
            .and_then(|s| s.get("line"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize
            + 1;
        let col = start
            .and_then(|s| s.get("character"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as usize;
        out.push(LspLocation {
            path: rel_str,
            abs_path: abs_str,
            line,
            col,
        });
    }
    out
}

/// Parse LSP `CompletionList | CompletionItem[]` into a concise ranked list.
pub fn parse_completions(value: &Value, max_items: usize) -> Vec<LspCompletionItem> {
    let items = value
        .get("items")
        .and_then(|v| v.as_array())
        .or_else(|| value.as_array());
    let Some(items) = items else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(items.len().min(max_items));
    for item in items.iter().take(max_items) {
        let Some(label) = item.get("label").and_then(|v| v.as_str()) else {
            continue;
        };
        let detail = item
            .get("detail")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        let raw_insert = item
            .get("insertText")
            .and_then(|v| v.as_str())
            .unwrap_or(label);
        let insert_text = strip_snippet_placeholders(raw_insert);
        let kind = item.get("kind").and_then(|v| v.as_u64()).map(|k| k as u32);
        out.push(LspCompletionItem {
            label: label.to_owned(),
            detail,
            insert_text,
            kind,
        });
    }
    out
}

/// Convert simple LSP snippet syntax (`foo(${1:bar}, $0)`) into clean plain text (`foo(bar, )`).
fn strip_snippet_placeholders(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'$' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'{' {
                // ${1:default} -> default
                if let Some(close) = input[i + 2..].find('}') {
                    let inner = &input[i + 2..i + 2 + close];
                    if let Some((_, def)) = inner.split_once(':') {
                        out.push_str(def);
                    }
                    i += close + 3;
                    continue;
                }
            } else if i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() {
                i += 2;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                continue;
            }
        }
        if let Some(ch) = input[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

/// Parse LSP `TextEdit[]` response from `textDocument/formatting`.
pub fn parse_text_edits(value: &Value) -> Vec<LspTextEdit> {
    let Some(arr) = value.as_array() else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|e| {
            let range = e.get("range")?;
            let s = range.get("start")?;
            let t = range.get("end")?;
            Some(LspTextEdit {
                start_line: s.get("line")?.as_u64()? as u32,
                start_utf16_col: s.get("character")?.as_u64()? as u32,
                end_line: t.get("line")?.as_u64()? as u32,
                end_utf16_col: t.get("character")?.as_u64()? as u32,
                new_text: e.get("newText")?.as_str()?.to_owned(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn lsp_framing_roundtrip_handles_multibyte_utf8() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let msg = json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "textDocument/hover",
                "params": { "note": "中文与🦀" }
            });
            let mut buf = Vec::new();
            write_lsp_message(&mut buf, &msg).await.unwrap();
            let mut reader = tokio::io::BufReader::new(buf.as_slice());
            let decoded = read_lsp_message(&mut reader).await.unwrap().unwrap();
            assert_eq!(decoded, msg);
        });
    }

    #[test]
    fn apply_text_edits_handles_multiple_non_overlapping_edits() {
        let src = "fn main() {\n    let x=1;\n    let y=2;\n}\n";
        let edits = vec![
            LspTextEdit {
                start_line: 1,
                start_utf16_col: 9,
                end_line: 1,
                end_utf16_col: 11,
                new_text: " = 1".into(),
            },
            LspTextEdit {
                start_line: 2,
                start_utf16_col: 9,
                end_line: 2,
                end_utf16_col: 11,
                new_text: " = 2".into(),
            },
        ];
        let out = apply_text_edits(src, &edits);
        assert_eq!(out, "fn main() {\n    let x = 1;\n    let y = 2;\n}\n");
    }

    #[test]
    fn snippet_placeholder_stripping_produces_clean_insert_text() {
        assert_eq!(
            strip_snippet_placeholders("println!(\"${1:msg}\", $2)$0"),
            "println!(\"msg\", )"
        );
    }
}
