#[allow(unused_imports)]
pub use qa_code_index::index::index_refresh::*;

#[cfg(test)]
mod tests {
    use std::fs;

    #[test]
    fn refresh_returns_source_diagnostics_for_all_supported_parsers() {
        crate::index::ensure_host_hooks();
        let root = std::env::temp_dir().join(format!(
            "codex_index_refresh_diagnostics_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let cases = [
            (
                "main.rs",
                "\nfn main() {",
                "rust",
                "L2:11: unclosed delimiter `{` (expected `}`) | fn main() {",
            ),
            (
                "app.ts",
                "\nconst x = ;",
                "ts",
                "L2:11: Expression expected | const x = ;",
            ),
            (
                "main.go",
                "package main\nfunc f() { println(1 }\n",
                "go",
                "L2:21: MISSING ) | func f() { println(1 }",
            ),
            (
                "app.py",
                "\né = 1 + * 2\n",
                "python",
                "L2:9: invalid syntax. Got unexpected token '*' | é = 1 + * 2",
            ),
        ];
        for (name, source) in [
            ("main.rs", "fn main() {}\n"),
            ("app.ts", "const x = 1;\n"),
            ("main.go", "package main\nfunc f() {}\n"),
            ("app.py", "x = 1\n"),
        ] {
            fs::write(root.join(name), source).unwrap();
        }
        crate::index::rust_index::index_workspace(&root).unwrap();
        crate::index::ts_index::index_workspace(&root).unwrap();
        crate::index::go_index::index_workspace(&root).unwrap();
        crate::index::python_index::index_workspace(&root).unwrap();

        for (name, source, language, diagnostic) in cases {
            let path = root.join(name);
            fs::write(&path, source).unwrap();
            let refresh = crate::tools::refresh_written_index(&root, &path, true);
            assert_eq!(refresh["status"], "incomplete", "{name}: {refresh}");
            assert_eq!(refresh["language"], language);
            assert_eq!(refresh["error"], diagnostic);
        }
        let _ = fs::remove_dir_all(root);
    }

    #[test]
    fn syntax_guard_reports_unindexed_languages_without_building_symbols() {
        crate::index::ensure_host_hooks();
        let root = std::env::temp_dir().join(crate::server::agent_service::uuid_like());
        fs::create_dir_all(&root).unwrap();
        for (file, good, bad, line) in [
            ("main.rs", "fn main() {}", "\nfn main() {", "L2:11:"),
            ("app.ts", "const x = 1;", "\nconst x = ;", "L2:11:"),
            ("app.py", "é = 1\n", "\né = 1 + * 2\n", "L2:9:"),
            (
                "main.go",
                "package main\n",
                "package main\nfunc f() { println(1 }\n",
                "L2:21:",
            ),
        ] {
            let path = root.join(file);
            fs::write(&path, good).unwrap();
            let receipt = crate::tools::refresh_written_index(&root, &path, true);
            assert_eq!(receipt["status"], "syntax_ok", "{file}: {receipt}");
            assert_eq!(receipt["index_initialized"], false);
            fs::write(&path, bad).unwrap();
            let receipt = crate::tools::refresh_written_index(&root, &path, true);
            assert_eq!(receipt["status"], "syntax_error", "{file}: {receipt}");
            assert_eq!(receipt["index_initialized"], false);
            assert!(
                receipt["error"].as_str().unwrap().starts_with(line),
                "{file}: {receipt}"
            );
        }
        let _ = fs::remove_dir_all(root);
    }
}
