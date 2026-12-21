//! Zed / VSCode-style code editor & multi-level lazy workspace explorer state and messages.

use crate::kernel::{WorkspaceDirEntry, WorkspaceSearchGroup};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EditorSidebarTab {
    #[default]
    Explorer,
    Search,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EditorBottomTab {
    #[default]
    Problems,
    References,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineFsOp {
    NewFile { parent_dir: String, draft: String },
    NewFolder { parent_dir: String, draft: String },
    Rename { old_path: String, draft: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeContextMenuTarget {
    pub path: String,
    pub is_dir: bool,
}

#[derive(Debug, Clone)]
pub struct EditorUiState {
    // True multi-level lazy directory tree
    pub tree_root: Option<String>,
    pub dir_children: BTreeMap<String, Vec<WorkspaceDirEntry>>,
    pub expanded_dirs: HashSet<String>,
    pub loading_dirs: HashSet<String>,
    pub git_status: HashMap<String, char>,
    pub selected_tree_path: Option<String>,
    pub selected_tree_is_dir: bool,
    pub tree_filter: String,
    pub tree_filter_hits: Vec<String>,
    pub inline_fs_op: Option<InlineFsOp>,
    pub sidebar_tab: EditorSidebarTab,

    /// In normal chat mode (right inspector), lets the user toggle back to the
    /// multi-level workspace explorer without closing open tabs.
    pub right_show_explorer: bool,

    // Global workspace text search (Ctrl+Shift+F)
    pub global_query: String,
    pub global_case_sensitive: bool,
    pub global_searching: bool,
    pub global_results: Vec<WorkspaceSearchGroup>,

    // Quick Open file finder modal (Ctrl+P)
    pub quick_open_visible: bool,
    pub quick_open_query: String,
    pub quick_open_results: Vec<String>,
    pub quick_open_selected: usize,

    // In-file Find & Replace (Ctrl+F / Ctrl+H)
    pub find_open: bool,
    pub replace_open: bool,
    pub find_query: String,
    pub replace_query: String,
    pub find_case_sensitive: bool,
    /// `(line_1based, col_char_0based, len_chars)`
    pub find_matches: Vec<(usize, usize, usize)>,
    pub find_current: usize,

    // Go to line bar (Ctrl+G)
    pub goto_line_open: bool,
    pub goto_line_draft: String,

    // Editor display ergonomics
    pub font_size: f32,
    pub word_wrap: bool,

    // Classic Cursor Editor: Split pane + LSP (Diagnostics / Hover / Completion / References)
    pub split_open: bool,
    pub split_tab_idx: Option<usize>,
    pub bottom_panel_open: bool,
    pub bottom_tab: EditorBottomTab,
    pub lsp_status: HashMap<qa_lsp::LspServerKind, qa_lsp::LspServerStatus>,
    pub diagnostics: HashMap<String, Vec<qa_lsp::LspDiagnostic>>,
    pub hover_card: Option<qa_lsp::LspHover>,
    pub hover_loading: bool,
    pub completions: Vec<qa_lsp::LspCompletionItem>,
    pub completion_open: bool,
    pub completion_selected: usize,
    pub references: Vec<qa_lsp::LspLocation>,
    pub references_symbol: String,
    /// When the user clicks `×` on the composer's active-file card, remember that file path
    /// so we don't re-attach it until they switch files or click to re-enable.
    pub dismissed_context_file: Option<String>,
    /// Active floating right-click context menu for an Explorer tree entry.
    pub tree_context_menu: Option<TreeContextMenuTarget>,
}

impl Default for EditorUiState {
    fn default() -> Self {
        let mut expanded_dirs = HashSet::new();
        expanded_dirs.insert(String::new()); // Workspace root always expanded
        Self {
            tree_root: None,
            dir_children: BTreeMap::new(),
            expanded_dirs,
            loading_dirs: HashSet::new(),
            git_status: HashMap::new(),
            selected_tree_path: None,
            selected_tree_is_dir: false,
            tree_filter: String::new(),
            tree_filter_hits: Vec::new(),
            inline_fs_op: None,
            sidebar_tab: EditorSidebarTab::Explorer,
            right_show_explorer: false,
            global_query: String::new(),
            global_case_sensitive: false,
            global_searching: false,
            global_results: Vec::new(),
            quick_open_visible: false,
            quick_open_query: String::new(),
            quick_open_results: Vec::new(),
            quick_open_selected: 0,
            find_open: false,
            replace_open: false,
            find_query: String::new(),
            replace_query: String::new(),
            find_case_sensitive: false,
            find_matches: Vec::new(),
            find_current: 0,
            goto_line_open: false,
            goto_line_draft: String::new(),
            font_size: 12.5,
            word_wrap: false,
            split_open: false,
            split_tab_idx: None,
            bottom_panel_open: false,
            bottom_tab: EditorBottomTab::Problems,
            lsp_status: HashMap::new(),
            diagnostics: HashMap::new(),
            hover_card: None,
            hover_loading: false,
            completions: Vec::new(),
            completion_open: false,
            completion_selected: 0,
            references: Vec::new(),
            references_symbol: String::new(),
            dismissed_context_file: None,
            tree_context_menu: None,
        }
    }
}

impl EditorUiState {
    pub fn reset_for_workspace(&mut self, workspace: String) {
        self.tree_root = Some(workspace);
        self.dir_children.clear();
        self.expanded_dirs.clear();
        self.expanded_dirs.insert(String::new());
        self.loading_dirs.clear();
        self.git_status.clear();
        self.selected_tree_path = None;
        self.selected_tree_is_dir = false;
        self.tree_filter.clear();
        self.tree_filter_hits.clear();
        self.inline_fs_op = None;
        self.global_results.clear();
        self.quick_open_results.clear();
        self.lsp_status.clear();
        self.diagnostics.clear();
        self.hover_card = None;
        self.hover_loading = false;
        self.completions.clear();
        self.completion_open = false;
        self.completion_selected = 0;
        self.references.clear();
        self.references_symbol.clear();
        self.dismissed_context_file = None;
        self.tree_context_menu = None;
    }

    pub fn diagnostic_counts(&self) -> (usize, usize) {
        let mut errors = 0usize;
        let mut warnings = 0usize;
        for items in self.diagnostics.values() {
            for d in items {
                match d.severity {
                    qa_lsp::LspSeverity::Error => errors += 1,
                    qa_lsp::LspSeverity::Warning => warnings += 1,
                    _ => {}
                }
            }
        }
        (errors, warnings)
    }

    pub fn diagnostics_for_file(&self, path: &str) -> &[qa_lsp::LspDiagnostic] {
        self.diagnostics
            .get(path)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    /// Best parent folder target for "New File" / "New Folder" based on current selection.
    pub fn target_parent_dir(&self) -> String {
        let Some(sel) = self.selected_tree_path.as_deref() else {
            return String::new();
        };
        if self.selected_tree_is_dir {
            sel.to_owned()
        } else {
            sel.rsplit_once('/').map_or(String::new(), |(p, _)| p.to_owned())
        }
    }

    pub fn recompute_find_matches(&mut self, text: &str) {
        self.find_matches.clear();
        if self.find_query.is_empty() {
            self.find_current = 0;
            return;
        }
        let needle = if self.find_case_sensitive {
            self.find_query.clone()
        } else {
            self.find_query.to_ascii_lowercase()
        };
        let needle_chars = self.find_query.chars().count().max(1);
        for (idx, line) in text.lines().enumerate() {
            let hay = if self.find_case_sensitive {
                line.to_owned()
            } else {
                line.to_ascii_lowercase()
            };
            let mut offset = 0usize;
            while offset <= hay.len() {
                let Some(pos) = hay[offset..].find(&needle) else {
                    break;
                };
                let abs_byte = offset + pos;
                let col_chars = hay[..abs_byte].chars().count();
                self.find_matches.push((idx + 1, col_chars, needle_chars));
                offset = abs_byte + needle.len().max(1);
                if self.find_matches.len() >= 2000 {
                    break;
                }
            }
            if self.find_matches.len() >= 2000 {
                break;
            }
        }
        if self.find_matches.is_empty() {
            self.find_current = 0;
        } else if self.find_current >= self.find_matches.len() {
            self.find_current = 0;
        }
    }
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub enum EditorMessage {
    // Explorer tree
    RefreshTree,
    ToggleDir(String),
    DirLoaded {
        workspace: String,
        rel_dir: String,
        entries: Vec<WorkspaceDirEntry>,
    },
    GitStatusLoaded {
        workspace: String,
        status: HashMap<String, char>,
    },
    CollapseAllDirs,
    SelectTreeEntry {
        path: String,
        is_dir: bool,
    },
    RevealPathInTree(String),
    ToggleRightExplorer,
    SetSidebarTab(EditorSidebarTab),
    TreeFilterChanged(String),
    TreeFilterLoaded {
        workspace: String,
        query: String,
        hits: Vec<String>,
    },

    // File / folder CRUD
    StartNewFile(String),
    StartNewFolder(String),
    StartRename(String),
    InlineFsDraftChanged(String),
    CancelInlineFs,
    CommitInlineFs,
    RequestDeleteEntry(String, bool),
    RevealInSystemExplorer(String),

    // Global Search (Ctrl+Shift+F)
    GlobalQueryChanged(String),
    ToggleGlobalCase,
    RunGlobalSearch,
    GlobalSearchLoaded {
        workspace: String,
        query: String,
        groups: Vec<WorkspaceSearchGroup>,
    },

    // Quick Open (Ctrl+P)
    OpenQuickOpen,
    CloseQuickOpen,
    QuickOpenQueryChanged(String),
    QuickOpenLoaded {
        workspace: String,
        query: String,
        results: Vec<String>,
    },
    QuickOpenStep(i32),
    QuickOpenConfirm(Option<String>),

    // In-file Find & Replace (Ctrl+F / Ctrl+H)
    OpenFind { with_replace: bool },
    CloseFind,
    FindQueryChanged(String),
    ReplaceQueryChanged(String),
    ToggleFindCase,
    FindStep(i32),
    ReplaceCurrent,
    ReplaceAll,

    // Go to Line (Ctrl+G)
    OpenGotoLine,
    CloseGotoLine,
    GotoLineDraftChanged(String),
    GotoLineConfirm,

    // Editor ergonomics & AI bridge
    Undo,
    Redo,
    InsertTabIndent,
    InsertNewlineIndent,
    StepFontSize(i32),
    ToggleWordWrap,
    CloseOtherTabs(usize),
    CloseAllTabs,
    AskAiAboutActiveFile,
    AskAiAboutSelection,
    ToggleActiveFileContext,
    OpenTreeContextMenu { path: String, is_dir: bool },
    CloseTreeContextMenu,
    OpenFileToSide(String),
    AddFileToAiChat(String),
    CopyTreePath { path: String, relative: bool },

    // Cursor Editor mode, Split view & Advanced line editing
    EnterEditorMode,
    ToggleSplitView,
    SelectSplitTab(usize),
    ToggleBottomPanel(Option<EditorBottomTab>),
    JumpToLocation { path: String, line: usize },
    ToggleLineComment,
    MoveLine(i32),
    DuplicateLine,
    DeleteLine,

    // LSP semantic engine
    LspPollEvents,
    LspSyncActive,
    LspRestart,
    LspHoverAtCursor,
    LspHoverLoaded(Result<Option<qa_lsp::LspHover>, String>),
    DismissHover,
    LspGotoDefinition,
    LspDefinitionLoaded(Result<Vec<qa_lsp::LspLocation>, String>),
    LspFindReferences,
    LspReferencesLoaded {
        symbol: String,
        result: Result<Vec<qa_lsp::LspLocation>, String>,
    },
    LspTriggerCompletion,
    LspCompletionLoaded(Result<Vec<qa_lsp::LspCompletionItem>, String>),
    LspCompletionStep(i32),
    LspApplyCompletion(Option<usize>),
    DismissCompletion,
    LspFormatDocument,
    LspFormatLoaded {
        tab_id: iced::widget::Id,
        result: Result<Vec<qa_lsp::LspTextEdit>, String>,
    },
    AskAiFixDiagnostic(qa_lsp::LspDiagnostic),
}
