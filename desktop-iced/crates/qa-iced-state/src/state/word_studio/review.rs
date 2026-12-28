//! Multi-document tabs, Ribbon tabs, and AI block-diff revision tracking for Word Studio.

use super::WordSelection;
use rust_docx::ast::{Block, Document};
use rust_docx::ops;
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WordViewMode {
    #[default]
    Page,
    Continuous,
    Reading,
}

impl WordViewMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Page => "页面",
            Self::Continuous => "连页",
            Self::Reading => "阅读",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WordTableBorderStyle {
    #[default]
    FullGrid,
    ThreeLine,
    Borderless,
}

impl WordTableBorderStyle {
    pub fn as_tag(self) -> Option<&'static str> {
        match self {
            Self::FullGrid => None,
            Self::ThreeLine => Some("three_line"),
            Self::Borderless => Some("none"),
        }
    }

    pub fn from_tag(tag: Option<&str>) -> Self {
        match tag {
            Some("three_line") => Self::ThreeLine,
            Some("none") => Self::Borderless,
            _ => Self::FullGrid,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WordContextTarget {
    #[default]
    Text,
    Table(usize),
    Image(usize),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WordFloatingKind {
    /// Floating mini formatting bar above a text selection.
    SelectionBar,
    /// WPS-style right-click context menu paired with the mini formatting bar.
    ContextMenu,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WordFloatingMenu {
    pub kind: WordFloatingKind,
    pub target: WordContextTarget,
    pub x: f32,
    pub y: f32,
    pub canvas_w: f32,
    pub canvas_h: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WordRibbonTab {
    #[default]
    Home,
    Insert,
    Page,
    Review,
    Smart,
}

impl WordRibbonTab {
    pub const ALL: [Self; 5] = [
        Self::Home,
        Self::Insert,
        Self::Page,
        Self::Review,
        Self::Smart,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Home => "开始",
            Self::Insert => "插入",
            Self::Page => "页面",
            Self::Review => "审阅",
            Self::Smart => "智能排版",
        }
    }
}

#[derive(Debug, Clone)]
pub struct WordDocTab {
    pub path: Option<String>,
    pub title: String,
    pub document: Document,
    pub dirty: bool,
    pub paper: WordSelection,
}

#[derive(Debug, Clone)]
pub struct WordAiRevision {
    pub id: u64,
    pub block_id: String,
    /// `"modified"` | `"added"` | `"removed"`
    pub kind: &'static str,
    pub before_text: String,
    pub after_text: String,
    pub before_block: Option<Block>,
}

pub fn paths_equal_cross_platform(a: &str, b: &str) -> bool {
    let a = a.replace('\\', "/");
    let b = b.replace('\\', "/");
    if cfg!(windows) {
        a.eq_ignore_ascii_case(&b)
    } else {
        a == b
    }
}

pub fn block_plain_summary(block: &Block) -> String {
    match block {
        Block::Heading { level, runs, .. } => format!("H{level}: {}", ops::text(runs)),
        Block::Paragraph { runs, .. } => ops::text(runs),
        Block::ListItem { ordered, runs, .. } => {
            let prefix = if *ordered { "1. " } else { "• " };
            format!("{prefix}{}", ops::text(runs))
        }
        Block::Table { rows, .. } => {
            let cols = rows.first().map(|r| r.cells.len()).unwrap_or(0);
            format!("[表格 {}×{}]", rows.len(), cols)
        }
        Block::Image { alt, .. } => format!("[图片: {alt}]"),
        Block::PageBreak { .. } => "[分页符]".into(),
        Block::Toc { title, .. } => format!("[目录: {}]", title.as_deref().unwrap_or("目录")),
    }
}

/// Compute block-level revisions between `before` and `after` when AI edits the open document.
pub fn compute_ai_revisions(
    before: &Document,
    after: &Document,
    next_rev_id: &mut u64,
) -> Vec<WordAiRevision> {
    let before_map: BTreeMap<&str, &Block> = before
        .blocks
        .iter()
        .map(|b| (b.id(), b))
        .collect();
    let after_map: BTreeMap<&str, &Block> = after
        .blocks
        .iter()
        .map(|b| (b.id(), b))
        .collect();

    let mut out = Vec::new();
    for b_after in &after.blocks {
        let id = b_after.id();
        let after_txt = block_plain_summary(b_after);
        match before_map.get(id) {
            Some(b_before) => {
                let before_txt = block_plain_summary(b_before);
                if before_txt != after_txt {
                    *next_rev_id += 1;
                    out.push(WordAiRevision {
                        id: *next_rev_id,
                        block_id: id.to_owned(),
                        kind: "modified",
                        before_text: before_txt,
                        after_text: after_txt,
                        before_block: Some((*b_before).clone()),
                    });
                }
            }
            None => {
                *next_rev_id += 1;
                out.push(WordAiRevision {
                    id: *next_rev_id,
                    block_id: id.to_owned(),
                    kind: "added",
                    before_text: String::new(),
                    after_text: after_txt,
                    before_block: None,
                });
            }
        }
    }
    for b_before in &before.blocks {
        let id = b_before.id();
        if !after_map.contains_key(id) {
            *next_rev_id += 1;
            out.push(WordAiRevision {
                id: *next_rev_id,
                block_id: id.to_owned(),
                kind: "removed",
                before_text: block_plain_summary(b_before),
                after_text: String::new(),
                before_block: Some(b_before.clone()),
            });
        }
    }
    out
}

pub fn tab_display_title(path: Option<&str>, doc: &Document) -> String {
    if let Some(p) = path {
        let norm = p.replace('\\', "/");
        if let Some(name) = norm.rsplit('/').next().filter(|s| !s.is_empty()) {
            return name.to_owned();
        }
    }
    let t = doc.title.trim();
    if t.is_empty() {
        "未命名文档.docx".into()
    } else {
        t.to_owned()
    }
}
