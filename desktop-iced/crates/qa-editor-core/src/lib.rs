//! Pure-Rust VS Code-grade code editor core (`qa-editor-core`).
//! Provides line-indexed buffer, multi-cursor, code folding, incremental undo/redo,
//! regex/whole-word search, bracket matching, indentation guides, outline, and word completions.

pub mod action;
pub mod buffer;
pub mod document;
pub mod fold;
pub mod history;
pub mod search;
pub mod selection;
pub mod syntax_helpers;

pub use action::CodeEditorAction;

pub use buffer::{
    LineEnding, TextBuffer, byte_to_char, char_col_to_visual_col, char_to_byte, display_columns,
    visual_col_to_char_col,
};
pub use document::CodeDocument;
pub use fold::{FoldMap, FoldRange};
pub use history::{EditHistory, EditKind};
pub use search::{SearchMatch, SearchQuery, find_matches, matches_on_line};
pub use selection::{MultiSelection, Pos, Selection, word_bounds_at};
pub use syntax_helpers::{
    IndentSpec, OutlineSymbol, collect_word_completions, detect_indentation, extract_outline,
    find_matching_bracket, indent_guide_level, line_comment_prefix,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_cursor_ctrl_d_edits_all_occurrences_and_undoes_with_cursors() {
        let mut doc = CodeDocument::new("demo.rs", "let foo = 1;\nlet bar = foo + foo;\n");
        doc.set_cursor(Pos::new(0, 5)); // inside `foo`
        assert!(doc.select_next_occurrence()); // selects first `foo`
        assert_eq!(doc.primary_selection_text().as_deref(), Some("foo"));
        assert!(doc.select_next_occurrence()); // adds second `foo`
        assert!(doc.select_next_occurrence()); // adds third `foo`
        assert_eq!(doc.selections().len(), 3);

        doc.insert_text("baz");
        assert_eq!(doc.text(), "let baz = 1;\nlet bar = baz + baz;\n");
        assert_eq!(doc.selections().len(), 3);

        assert!(doc.undo());
        assert_eq!(doc.text(), "let foo = 1;\nlet bar = foo + foo;\n");
        assert_eq!(doc.selections().len(), 3);
        assert_eq!(doc.primary_selection_text().as_deref(), Some("foo"));

        assert!(doc.redo());
        assert_eq!(doc.text(), "let baz = 1;\nlet bar = baz + baz;\n");
    }

    #[test]
    fn code_folding_projects_visual_lines_and_auto_reveals_on_jump() {
        let src = "fn alpha() {\n    let a = 1;\n    let b = 2;\n}\nfn beta() {\n    let c = 3;\n}\n";
        let mut doc = CodeDocument::new("lib.rs", src);
        assert!(doc.folds().is_foldable(0));
        assert!(doc.toggle_fold(0));
        assert!(doc.folds().is_folded(0));
        // Lines 1 and 2 are hidden; closing `}` on line 3 stays visible (like VS Code).
        assert_eq!(doc.folds().visual_to_doc(0, doc.line_count()), 0);
        assert_eq!(doc.folds().visual_to_doc(1, doc.line_count()), 3);
        assert_eq!(doc.visual_line_count(), doc.line_count() - 2);

        // Navigating to hidden line 2 automatically unfolds line 0.
        doc.set_cursor(Pos::new(2, 4));
        assert!(!doc.folds().is_folded(0));
        assert_eq!(doc.visual_line_count(), doc.line_count());
    }

    #[test]
    fn multiline_indent_outdent_and_comment_preserve_selections() {
        let mut doc = CodeDocument::new("app.rs", "let a = 1;\nlet b = 2;\nlet c = 3;\n");
        doc.set_selection(Pos::new(0, 0), Pos::new(1, 5));
        doc.indent_or_outdent(false);
        assert_eq!(doc.text(), "    let a = 1;\n    let b = 2;\nlet c = 3;\n");

        doc.toggle_line_comment();
        assert_eq!(
            doc.text(),
            "    // let a = 1;\n    // let b = 2;\nlet c = 3;\n"
        );

        doc.toggle_line_comment();
        assert_eq!(doc.text(), "    let a = 1;\n    let b = 2;\nlet c = 3;\n");

        doc.indent_or_outdent(true);
        assert_eq!(doc.text(), "let a = 1;\nlet b = 2;\nlet c = 3;\n");
    }

    #[test]
    fn auto_pair_surround_overtype_smart_enter_and_empty_pair_backspace() {
        let mut doc = CodeDocument::new("main.rs", "fn main() ");
        doc.set_cursor(Pos::new(0, 10));
        doc.insert_text("{");
        assert_eq!(doc.text(), "fn main() {}");
        assert_eq!(doc.cursor_pos(), Pos::new(0, 11));

        // Smart Enter inside `{|}` expands into 3 lines with indent.
        doc.insert_newline();
        assert_eq!(doc.text(), "fn main() {\n    \n}");
        assert_eq!(doc.cursor_pos(), Pos::new(1, 4));

        // Surround selection with `(`
        let mut doc2 = CodeDocument::new("main.rs", "hello");
        doc2.set_selection(Pos::new(0, 0), Pos::new(0, 5));
        doc2.insert_text("(");
        assert_eq!(doc2.text(), "(hello)");
        assert_eq!(doc2.primary_selection_text().as_deref(), Some("hello"));

        // Empty pair backspace
        let mut doc3 = CodeDocument::new("main.rs", "");
        doc3.insert_text("[");
        assert_eq!(doc3.text(), "[]");
        doc3.backspace(false);
        assert_eq!(doc3.text(), "");
    }

    #[test]
    fn regex_whole_word_search_and_bracket_matching_work_with_unicode() {
        let mut doc = CodeDocument::new("test.rs", "fn 测试(foo: i32) { let foobar = foo + 1; }");
        let q = SearchQuery {
            needle: "foo".into(),
            case_sensitive: true,
            whole_word: true,
            use_regex: false,
        };
        let hits = doc.find_all(&q).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].start_col, 6);
        assert_eq!(hits[1].start_col, 31);

        doc.set_cursor(Pos::new(0, 16)); // right at `{`
        let pair = doc.matching_brackets().expect("matching braces");
        assert_eq!(pair.0, Pos::new(0, 16));
        assert_eq!(pair.1, Pos::new(0, 40));
    }

    #[test]
    fn crlf_is_detected_and_preserved_on_serialization() {
        let mut doc = CodeDocument::new("win.rs", "line1\r\nline2\r\n");
        assert_eq!(doc.line_ending(), LineEnding::CrLf);
        doc.set_cursor(Pos::new(0, 5));
        doc.insert_text("!");
        assert_eq!(doc.text(), "line1!\nline2\n");
        assert_eq!(doc.text_with_eol(), "line1!\r\nline2\r\n");
    }

    #[test]
    fn outline_and_word_completions_work_without_lsp() {
        let src = "pub struct EditorCore {\n    pub cursor_count: usize,\n}\nimpl EditorCore {\n    pub fn update_cursor_count(&mut self) {}\n}\n";
        let mut doc = CodeDocument::new("core.rs", src);
        let syms = doc.outline();
        assert!(syms.iter().any(|s| s.name == "EditorCore" && s.kind == "typ"));
        assert!(syms.iter().any(|s| s.name == "update_cursor_count" && s.kind == "fn"));

        doc.set_cursor(Pos::new(5, 0));
        doc.insert_text("curs");
        let comps = doc.word_completions(10);
        assert!(comps.iter().any(|c| c == "cursor_count"));
    }
}
