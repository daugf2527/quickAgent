//! Single-file post-write syntax checks. These checks never modify files or indexes.
use std::{collections::HashMap, fs, io::Read, path::Path, sync::LazyLock};

use serde::Deserialize;
use serde_json::{Value, json};

use super::{parse_diagnostic as diag, python_index, rust_index, ts_index};

pub(crate) const MAX_BYTES: usize = 2 * 1024 * 1024;

const CPP_HINT: &str = r#"\b(?:(?:namespace|class)\s+[A-Za-z_][A-Za-z_0-9]*|template\s*<|std\s*::|(?:public|private|protected)\s*:|constexpr\b|extern\s+"C")"#;
static CPP_HEADER_TOKEN: LazyLock<regex::Regex> = LazyLock::new(|| {
    // Match comments and quoted literals first so a keyword in them is not treated as code.
    regex::Regex::new(&format!(
        r#"(?s://[^\r\n]*|/\*.*?\*/)|(?:{CPP_HINT})|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'"#
    ))
    .unwrap()
});

fn has_cpp_hint(source: &str) -> bool {
    CPP_HEADER_TOKEN
        .find_iter(source)
        .any(|token| !token.as_str().starts_with(['/', '"', '\'']))
}

fn logical_path(path: &Path) -> String {
    crate::tools::file_edit::strip_verbatim_prefix(path)
        .to_string_lossy()
        .replace('\\', "/")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Language {
    Rust,
    Ts,
    Python,
    Go,
    Java,
    C,
    Cpp,
    Header,
    CSharp,
    Html,
    Css,
    Bash,
    Json,
    Jsonc,
    Yaml,
    Toml,
}

impl Language {
    fn for_path(path: &Path) -> Option<Self> {
        let logical = logical_path(path).to_ascii_lowercase();
        let (dir, name) = logical.rsplit_once('/').unwrap_or(("", logical.as_str()));
        let extension = name.rsplit_once('.')?.1;
        Some(match extension {
            "rs" => Self::Rust,
            "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" => Self::Ts,
            "py" => Self::Python,
            "go" => Self::Go,
            "java" => Self::Java,
            "c" => Self::C,
            "cc" | "cpp" | "cxx" | "hh" | "hpp" | "hxx" => Self::Cpp,
            "h" => Self::Header,
            "cs" => Self::CSharp,
            "html" | "htm" => Self::Html,
            "css" => Self::Css,
            "sh" | "bash" => Self::Bash,
            "jsonc" => Self::Jsonc,
            "json"
                if matches!(name, "tsconfig.json" | "jsconfig.json")
                    || (name.starts_with("tsconfig.") && name.ends_with(".json"))
                    || dir.rsplit('/').next() == Some(".vscode")
                    || (dir.rsplit('/').next() == Some(".devcontainer")
                        && name == "devcontainer.json") =>
            {
                Self::Jsonc
            }
            "json" => Self::Json,
            "yaml" | "yml" => Self::Yaml,
            "toml" => Self::Toml,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::Ts => "ts",
            Self::Python => "python",
            Self::Go => "go",
            Self::Java => "java",
            Self::C => "c",
            Self::Cpp => "cpp",
            Self::Header => "c_or_cpp",
            Self::CSharp => "c_sharp",
            Self::Html => "html",
            Self::Css => "css",
            Self::Bash => "bash",
            Self::Json => "json",
            Self::Jsonc => "jsonc",
            Self::Yaml => "yaml",
            Self::Toml => "toml",
        }
    }

    fn grammar(self) -> tree_sitter::Language {
        match self {
            Self::Go => tree_sitter_go::LANGUAGE,
            Self::Java => tree_sitter_java::LANGUAGE,
            Self::C => tree_sitter_c::LANGUAGE,
            Self::Cpp => tree_sitter_cpp::LANGUAGE,
            Self::CSharp => tree_sitter_c_sharp::LANGUAGE,
            Self::Html => tree_sitter_html::LANGUAGE,
            Self::Css => tree_sitter_css::LANGUAGE,
            Self::Bash => tree_sitter_bash::LANGUAGE,
            _ => unreachable!("not a Tree-sitter language"),
        }
        .into()
    }
}

fn header_language(path: &Path, before: Option<&str>, after: &str) -> Language {
    let cpp_sibling = || {
        path.parent()
            .and_then(|parent| fs::read_dir(parent).ok())
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .any(|entry| {
                matches!(
                    entry
                        .path()
                        .extension()
                        .and_then(|ext| ext.to_str())
                        .map(str::to_ascii_lowercase)
                        .as_deref(),
                    Some("cpp" | "cc" | "cxx")
                ) && entry.file_type().is_ok_and(|ty| ty.is_file())
            })
    };
    if has_cpp_hint(after) || before.is_some_and(has_cpp_hint) || cpp_sibling() {
        Language::Cpp
    } else {
        Language::C
    }
}

fn apply_baseline<'a>(
    before: &[diag::SyntaxDiagnostic<'a>],
    after: &mut Vec<diag::SyntaxDiagnostic<'a>>,
) {
    let mut counts = HashMap::<_, HashMap<&str, usize>>::new();
    for d in before {
        let messages = counts.entry((d.kind, d.source_line.trim())).or_default();
        *messages.entry(&d.message).or_default() += 1;
    }
    after.retain(|d| {
        if let Some(remaining) = counts
            .get_mut(&(d.kind, d.source_line.trim()))
            .and_then(|messages| messages.get_mut(d.message.as_str()))
            && *remaining > 0
        {
            *remaining -= 1;
            return false;
        }
        true
    });
}
fn tree_errors(
    lang: Language,
    before: Option<&str>,
    after: &str,
) -> anyhow::Result<(Option<String>, bool)> {
    let mut parser = tree_sitter::Parser::new();
    parser.set_language(&lang.grammar())?;
    let tree = parser
        .parse(after, None)
        .ok_or_else(|| anyhow::anyhow!("no syntax tree produced"))?;
    let mut errors = diag::tree_sitter_diagnostics(tree.root_node(), after);
    let mut compared = false;
    if !errors.is_empty()
        && matches!(lang, Language::C | Language::Cpp)
        && let Some(before) = before
        && let Some(baseline) = parser.parse(before, None)
    {
        let old_errors = diag::tree_sitter_diagnostics(baseline.root_node(), before);
        apply_baseline(&old_errors, &mut errors);
        compared = true;
    }
    Ok((diag::summarize(&errors), compared))
}

fn json_error(source: &str) -> Option<String> {
    serde_json::from_str::<Value>(source).err().map(|error| {
        let line = error.line().max(1);
        let text = diag::source_line(source, line);
        let col = diag::char_column(text, error.column().saturating_sub(1));
        let message = error.to_string();
        let reason = message
            .split_once(" at line ")
            .map_or(message.as_str(), |(head, _)| head);
        diag::format(line, col, reason, text)
    })
}

fn yaml_error(source: &str) -> Option<String> {
    serde_yaml::Deserializer::from_str(source).find_map(|doc| {
        serde::de::IgnoredAny::deserialize(doc).err().map(|error| {
            let (line, col) = error
                .location()
                .map_or((1, 1), |loc| (loc.line(), loc.column()));
            diag::format(
                line.max(1),
                col.max(1),
                error,
                diag::source_line(source, line.max(1)),
            )
        })
    })
}

fn check_text(
    lang: Language,
    path: &Path,
    before: Option<&str>,
    after: &str,
) -> anyhow::Result<(Option<String>, bool)> {
    let error = match lang {
        Language::Rust => rust_index::parser::parse_rust_source(after).err(),
        Language::Ts => ts_index::parser::ts_syntax_error(Path::new(&logical_path(path)), after),
        Language::Python => python_index::parser::parse_python_source(after).err(),
        Language::Json => json_error(after),
        Language::Yaml => yaml_error(after),
        Language::Toml => toml::from_str::<toml::Table>(after).err().map(|error| {
            diag::at_byte(
                after,
                error.span().map_or(0, |span| span.start),
                error.message(),
            )
        }),
        _ => return tree_errors(lang, before, after),
    };
    Ok((error, false))
}

/// Use the exact committed text when possible; otherwise read at most one byte over the cap.
pub(crate) fn post_write_feedback(
    path: &Path,
    before: Option<&[u8]>,
    after: Option<&str>,
    unindexed: bool,
) -> Value {
    let Some(mut lang) = Language::for_path(path) else {
        return json!({"status":"not_applicable"});
    };
    let mut result = (|| {
        let skipped =
            |reason| json!({"status":"syntax_skipped","language":lang.name(),"reason":reason});
        if lang == Language::Jsonc {
            return skipped("jsonc");
        }
        let owned;
        let source = match after {
            Some(text) if text.len() <= MAX_BYTES => text,
            Some(_) => return skipped("size_limit"),
            None => {
                let mut bytes = Vec::new();
                if let Err(error) = fs::File::open(path)
                    .and_then(|file| file.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes))
                {
                    return json!({"status":"failed","language":lang.name(),"error":error.to_string(),"file_saved":true});
                }
                if bytes.len() > MAX_BYTES {
                    return skipped("size_limit");
                }
                let Ok(text) = String::from_utf8(bytes) else {
                    return skipped("non_utf8");
                };
                owned = text;
                &owned
            }
        };
        let before = before
            .filter(|bytes| bytes.len() <= MAX_BYTES)
            .and_then(|bytes| std::str::from_utf8(bytes).ok());
        if lang == Language::Header {
            lang = header_language(path, before, source);
        }
        let name = lang.name();
        match check_text(lang, path, before, source) {
            Ok((None, _)) => json!({"status":"syntax_ok","language":name}),
            Ok((Some(error), compared)) => {
                let mut value = json!({"status":"syntax_error","language":name,"file_status":"parse_error_or_partial","error":error});
                if compared {
                    value["new_errors_only"] = json!(true);
                }
                value
            }
            Err(error) => {
                json!({"status":"failed","language":name,"error":error.to_string(),"file_saved":true})
            }
        }
    })();
    if unindexed {
        result["index_initialized"] = json!(false);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feedback(path: &str, source: &str) -> Value {
        post_write_feedback(Path::new(path), None, Some(source), false)
    }

    #[test]
    fn first_wave_grammars_report_errors_and_accept_valid_source() {
        for (path, language, good, bad, excerpt) in [
            (
                "Main.JAVA",
                "java",
                "class Main { int x = 1; }\r\n",
                "class Main { int x = 1 }",
                "int x = 1",
            ),
            (
                "main.c",
                "c",
                "int f(void) { return 1; }",
                "int f(void) { return 1 }",
                "return 1",
            ),
            (
                "main.cpp",
                "cpp",
                "namespace n { int x = 1; }",
                "namespace n { int x = 1 }",
                "int x = 1",
            ),
            (
                "Main.cs",
                "c_sharp",
                "class Main { int x = 1; }",
                "class Main { int x = 1 }",
                "int x = 1",
            ),
            (
                "index.htm",
                "html",
                "<p>text</p>",
                "<div class=\"unclosed><span></span>",
                "unclosed",
            ),
            (
                "site.css",
                "css",
                "p { color: red; }",
                "p { color: red;",
                "color: red",
            ),
            (
                "check.sh",
                "bash",
                "if true; then echo ok; fi\n",
                "if true; then echo ok;\n",
                "if true",
            ),
            (
                "package.json",
                "json",
                "{\"name\":\"中文\"}",
                "{\"name\":\"中文\",}",
                "中文",
            ),
            (
                "main.yaml",
                "yaml",
                "job:\r\n  steps: [one]\r\n---\nnext: yes\n",
                "job:\n  steps: [one, }\n",
                "steps:",
            ),
            (
                "Cargo.toml",
                "toml",
                "[package]\nname = \"app\"",
                "[package\nname = \"app\"",
                "package",
            ),
        ] {
            assert_eq!(
                feedback(path, good),
                json!({"status":"syntax_ok","language":language}),
                "{path}"
            );
            let failure = feedback(path, bad);
            assert_eq!(failure["status"], "syntax_error", "{path}: {failure}");
            let error = failure["error"].as_str().unwrap();
            assert!(
                error.starts_with('L') && error.contains(" | ") && error.contains(excerpt),
                "{path}: {error}"
            );
        }
    }

    #[test]
    fn cpp_baseline_is_a_multiset_and_only_applies_to_cpp_or_c() {
        let before = "int x = 1\nvoid f() {}\n";
        let clean = post_write_feedback(
            Path::new("a.cpp"),
            Some(before.as_bytes()),
            Some("\nint x = 1\nvoid f() {}\n"),
            false,
        );
        assert_eq!(clean["status"], "syntax_ok", "{clean}");
        let after = "int x = 1\nvoid f() {}\nint x = 1\n";
        let result = post_write_feedback(
            Path::new("a.cpp"),
            Some(before.as_bytes()),
            Some(after),
            false,
        );
        assert_eq!(result["new_errors_only"], true, "{result}");
        assert!(
            result["error"].as_str().unwrap().starts_with("L3:"),
            "{result}"
        );
        assert_eq!(feedback("a.cpp", before)["status"], "syntax_error");

        let after = "int x = 1\nvoid f() {\n";
        let result = post_write_feedback(
            Path::new("a.cpp"),
            Some(before.as_bytes()),
            Some(after),
            false,
        );
        assert_eq!(result["new_errors_only"], true, "{result}");
        let error = result["error"].as_str().unwrap();
        assert!(
            error.starts_with("L2:") && error.contains("MISSING }"),
            "{result}"
        );
    }

    #[test]
    fn header_dialect_and_explicit_skips_are_cross_platform() {
        let root = std::env::temp_dir().join(crate::server::agent_service::uuid_like());
        fs::create_dir_all(&root).unwrap();
        let header = root.join("sample.H");
        let feedback_for = |text| post_write_feedback(&header, None, Some(text), false);
        assert_eq!(
            feedback_for("/* class Example */ int class = 1;"),
            json!({"status":"syntax_ok","language":"c"})
        );
        assert_eq!(
            feedback_for("namespace n { class Example {}; }"),
            json!({"status":"syntax_ok","language":"cpp"})
        );
        fs::write(root.join("sample.CXX"), "").unwrap();
        assert_eq!(feedback_for("int x = 1;")["language"], "cpp");
        fs::remove_dir_all(root).unwrap();
        for path in [
            r"\\?\C:\proj\tsconfig.APP.JSON",
            "tsconfig.json",
            "x.jsonc",
            r".VSCode\settings.json",
            ".devcontainer/devcontainer.json",
        ] {
            assert_eq!(
                feedback(path, "{ // comment\n\"compilerOptions\": {}, }"),
                json!({"status":"syntax_skipped","language":"jsonc","reason":"jsonc"}),
                "{path}"
            );
        }
        assert_eq!(
            feedback("large.java", &" ".repeat(MAX_BYTES + 1))["reason"],
            "size_limit"
        );
        assert_eq!(feedback("README.md", "{")["status"], "not_applicable");
    }

    #[test]
    fn diagnostics_use_character_columns_and_report_omitted_errors() {
        let go = feedback("demo.go", "package p\r\nfunc f() { println(\"中文\" }\r\n");
        assert!(
            go["error"]
                .as_str()
                .unwrap()
                .starts_with("L2:24: MISSING )"),
            "{go}"
        );
        let java = feedback(
            "Demo.java",
            "class Demo { int a = 1\nint b = 2\nint c = 3\nint d = 4\n}\n",
        );
        let error = java["error"].as_str().unwrap();
        assert_eq!(
            error.lines().filter(|line| line.starts_with('L')).count(),
            3,
            "{error}"
        );
        assert!(error.ends_with("(+1 more syntax errors)"), "{error}");
    }
}
