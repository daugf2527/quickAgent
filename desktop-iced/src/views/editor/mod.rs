//! Zed / VSCode-style code editor & multi-level workspace explorer views.

mod chrome;
mod explorer;
mod explorer_menu;
mod lsp_panels;

pub use chrome::{
    view_breadcrumbs, view_find_replace_bar, view_goto_line_bar, view_quick_open_overlay,
    view_status_bar,
};
pub use explorer::view_explorer_panel;
pub use explorer_menu::view_tree_context_menu;
pub use lsp_panels::{
    view_editor_bottom_panel, view_editor_mode_header, view_lsp_completion_card,
    view_lsp_hover_card, view_lsp_inline_actions, view_split_secondary_pane,
};

/// Concise language display name for the editor bottom status bar.
pub fn language_label(path: &str) -> &'static str {
    let ext = path
        .rsplit('.')
        .next()
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "rs" => "Rust",
        "ts" => "TypeScript",
        "tsx" => "TSX",
        "js" | "mjs" | "cjs" => "JavaScript",
        "jsx" => "JSX",
        "py" => "Python",
        "go" => "Go",
        "java" => "Java",
        "kt" => "Kotlin",
        "c" | "h" => "C",
        "cpp" | "cc" | "cxx" | "hpp" => "C++",
        "cs" => "C#",
        "json" | "jsonc" => "JSON",
        "toml" => "TOML",
        "yaml" | "yml" => "YAML",
        "md" | "markdown" | "mdx" => "Markdown",
        "html" | "htm" => "HTML",
        "css" | "scss" | "less" => "CSS",
        "sql" => "SQL",
        "sh" | "bash" | "zsh" => "Shell",
        "ps1" => "PowerShell",
        "xml" | "svg" => "XML",
        "dockerfile" => "Dockerfile",
        _ => {
            let base = path.rsplit(['/', '\\']).next().unwrap_or(path);
            if base.eq_ignore_ascii_case("dockerfile") {
                "Dockerfile"
            } else if base.eq_ignore_ascii_case("makefile") {
                "Makefile"
            } else {
                "纯文本"
            }
        }
    }
}
