//! Pure in-memory multi-language AST symbol span extraction for compiler-grade Agent editing.
//! Reuses existing `syn`, `swc_ecma_parser`, `rustpython_parser`, and `tree-sitter` grammars
//! with zero SQLite index warm-up required.

use std::path::Path;

use super::{go_index, python_index, rust_index, ts_index};

/// A parsed top-level or member AST declaration span inside a source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AstSymbolSpan {
    pub name: String,
    pub qualified_name: String,
    pub kind: &'static str,
    /// 1-based inclusive start line.
    pub start_line: usize,
    /// 1-based inclusive end line.
    pub end_line: usize,
}

/// Extract AST symbol spans purely in memory from `(path, source)`.
/// Supports Rust, TypeScript/JavaScript/TSX/JSX, Python, Go, Java, C, C++, C#, and Bash.
pub fn extract_file_symbol_spans(path: &Path, source: &str) -> Vec<AstSymbolSpan> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let root = path.parent().unwrap_or_else(|| Path::new("."));
    match ext.as_str() {
        "rs" => extract_rust_spans(root, path, source),
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" => extract_ts_spans(root, path, source),
        "py" => extract_python_spans(root, path, source),
        "go" => extract_go_spans(root, path, source),
        "java" => extract_tree_sitter_spans(tree_sitter_java::LANGUAGE.into(), source, TsLang::Java),
        "c" => extract_tree_sitter_spans(tree_sitter_c::LANGUAGE.into(), source, TsLang::C),
        "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" | "h" => {
            extract_tree_sitter_spans(tree_sitter_cpp::LANGUAGE.into(), source, TsLang::Cpp)
        }
        "cs" => extract_tree_sitter_spans(tree_sitter_c_sharp::LANGUAGE.into(), source, TsLang::CSharp),
        "sh" | "bash" => {
            extract_tree_sitter_spans(tree_sitter_bash::LANGUAGE.into(), source, TsLang::Bash)
        }
        _ => Vec::new(),
    }
}

/// Resolve a requested symbol query (`MyStruct::method`, `MyClass.method`, or bare `fn_name`)
/// to a unique AST symbol span, optionally disambiguated by a 1-based `line_hint`.
pub fn resolve_symbol_span<'a>(
    spans: &'a [AstSymbolSpan],
    query: &str,
    line_hint: Option<usize>,
) -> std::result::Result<&'a AstSymbolSpan, String> {
    let q = query.trim();
    if q.is_empty() {
        return Err("symbol name must not be empty".into());
    }
    if spans.is_empty() {
        return Err(format!(
            "no AST symbols could be extracted from this file while searching for `{q}`"
        ));
    }

    let q_norm = q.replace('.', "::");
    let mut matches: Vec<&AstSymbolSpan> = spans
        .iter()
        .filter(|s| s.qualified_name == q || s.qualified_name.replace('.', "::") == q_norm)
        .collect();

    if matches.is_empty() {
        let suffix = format!("::{q_norm}");
        matches = spans
            .iter()
            .filter(|s| s.qualified_name.replace('.', "::").ends_with(&suffix))
            .collect();
    }

    if matches.is_empty() {
        matches = spans.iter().filter(|s| s.name == q).collect();
    }

    if matches.is_empty() {
        let q_lower = q.to_ascii_lowercase();
        let mut nearby: Vec<String> = spans
            .iter()
            .filter(|s| {
                s.name.to_ascii_lowercase().contains(&q_lower)
                    || s.qualified_name.to_ascii_lowercase().contains(&q_lower)
            })
            .take(8)
            .map(|s| format!("`{}` (L{}-L{})", s.qualified_name, s.start_line, s.end_line))
            .collect();
        if nearby.is_empty() {
            nearby = spans
                .iter()
                .take(8)
                .map(|s| format!("`{}` (L{}-L{})", s.qualified_name, s.start_line, s.end_line))
                .collect();
        }
        return Err(format!(
            "symbol `{q}` not found in file; available symbols include: {}",
            nearby.join(", ")
        ));
    }

    if matches.len() == 1 {
        return Ok(matches[0]);
    }

    if let Some(hint) = line_hint.filter(|&h| h > 0) {
        let mut ranked: Vec<(usize, &AstSymbolSpan)> = matches
            .iter()
            .map(|&s| {
                let dist = if hint >= s.start_line && hint <= s.end_line {
                    0
                } else {
                    hint.abs_diff(s.start_line).min(hint.abs_diff(s.end_line))
                };
                (dist, s)
            })
            .collect();
        ranked.sort_by_key(|&(d, s)| (d, s.start_line));
        if ranked.len() >= 2 && (ranked[0].0 == 0 && ranked[1].0 > 0 || ranked[1].0 >= ranked[0].0 + 10)
        {
            return Ok(ranked[0].1);
        }
    }

    let list: Vec<String> = matches
        .iter()
        .take(10)
        .map(|s| format!("`{}` ({} L{}-L{})", s.qualified_name, s.kind, s.start_line, s.end_line))
        .collect();
    Err(format!(
        "symbol `{q}` is ambiguous ({} matches): {}; specify a qualified name or line_hint",
        matches.len(),
        list.join(", ")
    ))
}

/// Find the innermost AST symbol enclosing `line_1based` (for actionable error hints).
pub fn enclosing_symbol_at_line(
    spans: &[AstSymbolSpan],
    line_1based: usize,
) -> Option<&AstSymbolSpan> {
    spans
        .iter()
        .filter(|s| line_1based >= s.start_line && line_1based <= s.end_line)
        .min_by_key(|s| (s.end_line.saturating_sub(s.start_line), s.start_line))
}

fn extract_rust_spans(root: &Path, path: &Path, source: &str) -> Vec<AstSymbolSpan> {
    let Ok(file) = rust_index::parser::parse_rust_source(source) else {
        return Vec::new();
    };
    let parsed = rust_index::parser::parse_rust_file(root, path, source, &file);
    parsed
        .symbols
        .into_iter()
        .map(|s| {
            let qualified_name = match (&s.impl_type, &s.module_path.is_empty()) {
                (Some(ty), _) if !ty.is_empty() => format!("{ty}::{}", s.name),
                (_, false) => format!("{}::{}", s.module_path, s.name),
                _ => s.name.clone(),
            };
            let kind = match s.kind {
                rust_index::RustSymbolKind::Function => "fn",
                rust_index::RustSymbolKind::Method => "method",
                rust_index::RustSymbolKind::Struct => "struct",
                rust_index::RustSymbolKind::Enum => "enum",
                rust_index::RustSymbolKind::Trait => "trait",
                rust_index::RustSymbolKind::TypeAlias => "type",
                rust_index::RustSymbolKind::Const => "const",
                rust_index::RustSymbolKind::Static => "static",
                rust_index::RustSymbolKind::Module => "mod",
            };
            AstSymbolSpan {
                name: s.name,
                qualified_name,
                kind,
                start_line: s.start_line,
                end_line: s.end_line.max(s.start_line),
            }
        })
        .collect()
}

fn extract_ts_spans(root: &Path, path: &Path, source: &str) -> Vec<AstSymbolSpan> {
    let parsed = ts_index::parser::parse_ts_file(root, path, source);
    parsed
        .symbols
        .into_iter()
        .map(|s| {
            let qualified_name = if !s.scope_path.is_empty() {
                format!("{}.{}", s.scope_path, s.name)
            } else {
                s.name.clone()
            };
            let kind = match s.kind {
                ts_index::TsSymbolKind::Function | ts_index::TsSymbolKind::ArrowFunction => "fn",
                ts_index::TsSymbolKind::Method => "method",
                ts_index::TsSymbolKind::Class => "class",
                ts_index::TsSymbolKind::Interface => "interface",
                ts_index::TsSymbolKind::TypeAlias => "type",
                ts_index::TsSymbolKind::Enum => "enum",
                ts_index::TsSymbolKind::Component => "component",
                ts_index::TsSymbolKind::Const => "const",
            };
            AstSymbolSpan {
                name: s.name,
                qualified_name,
                kind,
                start_line: s.start_line,
                end_line: s.end_line.max(s.start_line),
            }
        })
        .collect()
}

fn extract_python_spans(root: &Path, path: &Path, source: &str) -> Vec<AstSymbolSpan> {
    let Ok(stmts) = python_index::parser::parse_python_source(source) else {
        return Vec::new();
    };
    let parsed = python_index::parser::parse_python_file(root, path, source, &stmts);
    parsed
        .symbols
        .into_iter()
        .map(|s| {
            let qualified_name = match &s.class_name {
                Some(cls) if !cls.is_empty() => format!("{cls}.{}", s.name),
                _ => s.name.clone(),
            };
            let kind = match s.kind {
                python_index::PythonSymbolKind::Function => "fn",
                python_index::PythonSymbolKind::Method => "method",
                python_index::PythonSymbolKind::Class => "class",
            };
            AstSymbolSpan {
                name: s.name,
                qualified_name,
                kind,
                start_line: s.start_line,
                end_line: s.end_line.max(s.start_line),
            }
        })
        .collect()
}

fn extract_go_spans(root: &Path, path: &Path, source: &str) -> Vec<AstSymbolSpan> {
    let parsed = go_index::parser::parse_go_file(root, path, source);
    parsed
        .symbols
        .into_iter()
        .map(|s| {
            let qualified_name = match &s.receiver_type {
                Some(rx) if !rx.is_empty() => format!("{rx}.{}", s.name),
                _ => s.name.clone(),
            };
            let kind = match s.kind {
                go_index::GoSymbolKind::Function => "fn",
                go_index::GoSymbolKind::Method => "method",
                go_index::GoSymbolKind::Struct => "struct",
                go_index::GoSymbolKind::Interface => "interface",
                go_index::GoSymbolKind::Type => "type",
            };
            AstSymbolSpan {
                name: s.name,
                qualified_name,
                kind,
                start_line: s.start_line,
                end_line: s.end_line.max(s.start_line),
            }
        })
        .collect()
}

#[derive(Clone, Copy)]
enum TsLang {
    Java,
    C,
    Cpp,
    CSharp,
    Bash,
}

fn extract_tree_sitter_spans(
    lang: tree_sitter::Language,
    source: &str,
    kind: TsLang,
) -> Vec<AstSymbolSpan> {
    let mut parser = tree_sitter::Parser::new();
    if parser.set_language(&lang).is_err() {
        return Vec::new();
    }
    let Some(tree) = parser.parse(source, None) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut scope = Vec::new();
    walk_ts_node(tree.root_node(), source.as_bytes(), kind, &mut scope, &mut out);
    out
}

fn walk_ts_node(
    node: tree_sitter::Node<'_>,
    src: &[u8],
    lang: TsLang,
    scope: &mut Vec<String>,
    out: &mut Vec<AstSymbolSpan>,
) {
    let k = node.kind();
    let (decl_kind, pushes_scope) = match (lang, k) {
        (TsLang::Java, "class_declaration") => (Some("class"), true),
        (TsLang::Java, "interface_declaration") => (Some("interface"), true),
        (TsLang::Java, "enum_declaration") => (Some("enum"), true),
        (TsLang::Java, "method_declaration" | "constructor_declaration") => (Some("method"), false),
        (TsLang::C | TsLang::Cpp, "function_definition") => (Some("fn"), false),
        (TsLang::C | TsLang::Cpp, "struct_specifier") => (Some("struct"), true),
        (TsLang::Cpp, "class_specifier") => (Some("class"), true),
        (TsLang::Cpp, "namespace_definition") => (Some("namespace"), true),
        (TsLang::CSharp, "class_declaration") => (Some("class"), true),
        (TsLang::CSharp, "interface_declaration") => (Some("interface"), true),
        (TsLang::CSharp, "struct_declaration") => (Some("struct"), true),
        (TsLang::CSharp, "method_declaration" | "constructor_declaration") => (Some("method"), false),
        (TsLang::Bash, "function_definition") => (Some("fn"), false),
        _ => (None, false),
    };

    let mut pushed = false;
    if let Some(dk) = decl_kind {
        if let Some(name) = extract_node_name(node, src) {
            let qualified_name = if scope.is_empty() {
                name.clone()
            } else {
                let sep = match lang {
                    TsLang::Cpp => "::",
                    _ => ".",
                };
                format!("{}{sep}{name}", scope.join(sep))
            };
            let start_line = node.start_position().row + 1;
            let end_line = (node.end_position().row + 1).max(start_line);
            out.push(AstSymbolSpan {
                name: name.clone(),
                qualified_name,
                kind: dk,
                start_line,
                end_line,
            });
            if pushes_scope {
                scope.push(name);
                pushed = true;
            }
        }
    }

    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        walk_ts_node(child, src, lang, scope, out);
    }

    if pushed {
        scope.pop();
    }
}

fn extract_node_name(node: tree_sitter::Node<'_>, src: &[u8]) -> Option<String> {
    if let Some(name_node) = node.child_by_field_name("name") {
        let text = name_node.utf8_text(src).ok()?.trim();
        if !text.is_empty() {
            return Some(text.to_owned());
        }
    }
    if let Some(decl) = node.child_by_field_name("declarator") {
        return extract_declarator_ident(decl, src);
    }
    None
}

fn extract_declarator_ident(node: tree_sitter::Node<'_>, src: &[u8]) -> Option<String> {
    match node.kind() {
        "identifier" | "field_identifier" | "qualified_identifier" | "destructor_name" => {
            node.utf8_text(src).ok().map(|s| s.trim().to_owned())
        }
        _ => {
            if let Some(inner) = node.child_by_field_name("declarator") {
                if let Some(found) = extract_declarator_ident(inner, src) {
                    return Some(found);
                }
            }
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                if let Some(found) = extract_declarator_ident(child, src) {
                    return Some(found);
                }
            }
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_and_resolves_symbols_across_rust_ts_python_go_java_cpp() {
        let rust = "pub struct Engine {\n    x: i32,\n}\n\nimpl Engine {\n    pub fn start(&self) -> i32 {\n        self.x\n    }\n}\n";
        let spans = extract_file_symbol_spans(Path::new("src/engine.rs"), rust);
        let m = resolve_symbol_span(&spans, "Engine::start", None).unwrap();
        assert_eq!((m.start_line, m.end_line), (6, 8));
        assert_eq!(enclosing_symbol_at_line(&spans, 7).unwrap().qualified_name, "Engine::start");

        let ts = "export class Auth {\n  verify(tok: string): boolean {\n    return tok.length > 0;\n  }\n}\n";
        let ts_spans = extract_file_symbol_spans(Path::new("src/auth.ts"), ts);
        let tm = resolve_symbol_span(&ts_spans, "Auth.verify", None).unwrap();
        assert_eq!((tm.start_line, tm.end_line), (2, 4));

        let py = "class Worker:\n    def run(self):\n        return 42\n";
        let py_spans = extract_file_symbol_spans(Path::new("worker.py"), py);
        let pm = resolve_symbol_span(&py_spans, "Worker.run", None).unwrap();
        assert_eq!((pm.start_line, pm.end_line), (2, 3));

        let go = "package p\ntype Srv struct{}\nfunc (s *Srv) Serve() {\n\tprintln(1)\n}\n";
        let go_spans = extract_file_symbol_spans(Path::new("srv.go"), go);
        let gm = resolve_symbol_span(&go_spans, "Srv.Serve", None).unwrap();
        assert_eq!((gm.start_line, gm.end_line), (3, 5));

        let java = "class App {\n    void boot() {\n        int x = 1;\n    }\n}\n";
        let java_spans = extract_file_symbol_spans(Path::new("App.java"), java);
        let jm = resolve_symbol_span(&java_spans, "App.boot", None).unwrap();
        assert_eq!((jm.start_line, jm.end_line), (2, 4));

        let cpp = "namespace core {\nclass Math {\npublic:\n    int add(int a, int b) {\n        return a + b;\n    }\n};\n}\n";
        let cpp_spans = extract_file_symbol_spans(Path::new("math.cpp"), cpp);
        let cm = resolve_symbol_span(&cpp_spans, "core::Math::add", None).unwrap();
        assert_eq!((cm.start_line, cm.end_line), (4, 6));
    }
}
