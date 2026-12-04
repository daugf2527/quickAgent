//! Embedded in-window Markdown Studio state, messages, and outline extraction.

use iced::widget::text_editor;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MarkdownViewMode {
    Edit,
    #[default]
    Split,
    Preview,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MarkdownSidebarTab {
    #[default]
    Files,
    Outline,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkdownHeading {
    pub level: u8,
    pub title: String,
    pub line: usize,
}

#[derive(Debug, Clone)]
pub enum MarkdownMessage {
    Enter(Option<String>),
    RefreshFiles,
    FilesLoaded(Vec<String>),
    OpenFile(String),
    FileLoaded {
        path: String,
        result: Result<String, String>,
    },
    EditorAction(text_editor::Action),
    SetViewMode(MarkdownViewMode),
    ToggleSidebar,
    SetSidebarTab(MarkdownSidebarTab),
    SearchChanged(String),
    InsertSnippet(&'static str),
    ToggleNewDoc(bool),
    NewDocNameChanged(String),
    CreateNewDoc,
    Save,
    Saved(Result<String, String>),
    RevealFile,
    JumpHeading(usize),
}

pub struct MarkdownStudioState {
    pub file_path: Option<String>,
    pub doc_title: String,
    pub editor: text_editor::Content,
    pub raw_text: String,
    pub dirty: bool,
    pub saving: bool,
    pub loading: bool,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub view_mode: MarkdownViewMode,
    pub sidebar_open: bool,
    pub sidebar_tab: MarkdownSidebarTab,
    pub workspace_files: Vec<String>,
    pub file_search: String,
    pub new_doc_open: bool,
    pub new_doc_name: String,
    pub headings: Vec<MarkdownHeading>,
}

const DEFAULT_WELCOME_MD: &str = "# Markdown 工作台\n\n欢迎使用本窗口内置的 **Markdown 编辑器**，无需打开外部浏览器或弹窗。\n\n## 核心能力\n\n- **三模式视图**：顶部一键切换 `编辑` / `分屏` / `预览`\n- **实时大纲**：自动提取 `H1–H4` 标题并跳过代码块\n- **快捷排版**：支持标题、粗体、斜体、代码、表格与任务列表\n- **本地保存**：支持 `Ctrl+S` 保存与工作区文档新建\n\n> 从左侧「文档」列表点击任意 `.md` 文件开始编辑，或点击右上角 `+ 新建` 创建新文档。\n";

impl Default for MarkdownStudioState {
    fn default() -> Self {
        let raw_text = DEFAULT_WELCOME_MD.to_owned();
        let headings = extract_markdown_headings(&raw_text);
        Self {
            file_path: None,
            doc_title: "欢迎文档.md".into(),
            editor: text_editor::Content::with_text(&raw_text),
            raw_text,
            dirty: false,
            saving: false,
            loading: false,
            error: None,
            notice: None,
            view_mode: MarkdownViewMode::Split,
            sidebar_open: true,
            sidebar_tab: MarkdownSidebarTab::Files,
            workspace_files: Vec::new(),
            file_search: String::new(),
            new_doc_open: false,
            new_doc_name: String::new(),
            headings,
        }
    }
}

impl MarkdownStudioState {
    pub fn load_document(&mut self, path: Option<String>, text: String) {
        let normalized = text.replace("\r\n", "\n");
        self.doc_title = path
            .as_deref()
            .map(crate::kernel::workspace_basename)
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "未命名.md".into());
        self.file_path = path;
        self.editor = text_editor::Content::with_text(&normalized);
        self.headings = extract_markdown_headings(&normalized);
        self.raw_text = normalized;
        self.dirty = false;
        self.loading = false;
        self.error = None;
    }

    pub fn sync_from_editor(&mut self) {
        self.raw_text = self.editor.text();
        self.headings = extract_markdown_headings(&self.raw_text);
    }

    pub fn word_stats(&self) -> (usize, usize) {
        let lines = self.raw_text.lines().count().max(1);
        let chars = self
            .raw_text
            .chars()
            .filter(|c| !c.is_whitespace())
            .count();
        (lines, chars)
    }
}

/// Extract ATX headings (`#` .. `####`) while skipping fenced code blocks (` ``` ` / `~~~`).
pub fn extract_markdown_headings(markdown: &str) -> Vec<MarkdownHeading> {
    let mut out = Vec::new();
    let mut fence: Option<(char, usize)> = None;
    for (idx, line) in markdown.lines().enumerate() {
        let trimmed = line.trim_start();
        if let Some((fch, flen)) = fence {
            let count = trimmed.chars().take_while(|&c| c == fch).count();
            if count >= flen && trimmed[count..].trim().is_empty() {
                fence = None;
            }
            continue;
        }
        let first = trimmed.chars().next();
        if matches!(first, Some('`') | Some('~')) {
            let ch = first.unwrap();
            let count = trimmed.chars().take_while(|&c| c == ch).count();
            if count >= 3 {
                fence = Some((ch, count));
                continue;
            }
        }
        let hashes = trimmed.chars().take_while(|&c| c == '#').count();
        if (1..=4).contains(&hashes) {
            let rest = &trimmed[hashes..];
            if rest.starts_with(' ') || rest.starts_with('\t') {
                let title = rest.trim().trim_end_matches('#').trim();
                if !title.is_empty() {
                    out.push(MarkdownHeading {
                        level: hashes as u8,
                        title: title.to_owned(),
                        line: idx + 1,
                    });
                }
            }
        }
    }
    out
}

/// Validate and normalize a new Markdown filename relative to the workspace root.
pub fn normalize_new_markdown_relpath(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim().replace('\\', "/");
    let clean = trimmed.trim_start_matches("./").trim_matches('/');
    if clean.is_empty() {
        return Err("请输入文档名称（例如 notes.md 或 docs/plan.md）".into());
    }
    if clean.starts_with('/')
        || clean.contains(':')
        || clean.split('/').any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return Err("文档路径不能包含绝对路径、盘符或 `..`".into());
    }
    let lower = clean.to_ascii_lowercase();
    if lower.ends_with(".md") || lower.ends_with(".markdown") {
        Ok(clean.to_owned())
    } else {
        Ok(format!("{clean}.md"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heading_extractor_skips_code_fences_and_captures_levels() {
        let md = "# Top\n```md\n# Not a heading\n```\n## Section Two ##\n~~~\n### Ignored\n~~~\n#### Deep\n";
        let hs = extract_markdown_headings(md);
        assert_eq!(hs.len(), 3);
        assert_eq!((hs[0].level, hs[0].title.as_str(), hs[0].line), (1, "Top", 1));
        assert_eq!((hs[1].level, hs[1].title.as_str(), hs[1].line), (2, "Section Two", 5));
        assert_eq!((hs[2].level, hs[2].title.as_str(), hs[2].line), (4, "Deep", 9));
    }

    #[test]
    fn new_markdown_path_normalizes_separators_and_rejects_escape() {
        assert_eq!(normalize_new_markdown_relpath(r"docs\weekly").unwrap(), "docs/weekly.md");
        assert_eq!(normalize_new_markdown_relpath("README.MD").unwrap(), "README.MD");
        assert!(normalize_new_markdown_relpath("../secret.md").is_err());
        assert!(normalize_new_markdown_relpath(r"C:\abs\doc.md").is_err());
    }
}
