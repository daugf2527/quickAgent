use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub version: u8,
    pub title: String,
    pub page: Page,
    pub blocks: Vec<Block>,
    pub media: BTreeMap<String, Media>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub block_styles: BTreeMap<String, BlockStyle>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub comments: Vec<Comment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preserved_package_base64: Option<String>,
}
impl Default for Document {
    fn default() -> Self {
        Self {
            version: 1,
            title: "未命名文档".into(),
            page: Page::default(),
            blocks: vec![],
            media: BTreeMap::new(),
            block_styles: BTreeMap::new(),
            comments: vec![],
            preserved_package_base64: None,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Comment {
    pub id: String,
    pub block_id: String,
    pub author: String,
    pub text: String,
    #[serde(default)]
    pub resolved: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub created_at: String,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockStyle {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_spacing: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_line_indent_chars: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub indent_level: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_before_pt: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_after_pt: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shading: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_left: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub border_box: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub divider: bool,
}
impl BlockStyle {
    pub fn is_empty(&self) -> bool {
        self.line_spacing.is_none()
            && self.first_line_indent_chars.is_none()
            && self.indent_level.is_none()
            && self.space_before_pt.is_none()
            && self.space_after_pt.is_none()
            && self.shading.is_none()
            && self.border_left.is_none()
            && self.border_box.is_none()
            && !self.divider
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub width_mm: f64,
    pub height_mm: f64,
    pub margins_mm: Margins,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub footer_text: Option<String>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub show_page_numbers: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub watermark_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_color: Option<String>,
}
impl Default for Page {
    fn default() -> Self {
        Self {
            width_mm: 210.,
            height_mm: 297.,
            margins_mm: Margins {
                top: 25.4,
                right: 25.4,
                bottom: 25.4,
                left: 25.4,
            },
            header_text: None,
            footer_text: None,
            show_page_numbers: false,
            watermark_text: None,
            background_color: None,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Margins {
    pub top: f64,
    pub right: f64,
    pub bottom: f64,
    pub left: f64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Media {
    pub mime: String,
    pub data_base64: String,
}
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}
impl Align {
    pub fn from(val: &str) -> Self {
        match val {
            "center" => Self::Center,
            "end" | "right" => Self::Right,
            "both" | "justify" => Self::Justify,
            _ => Self::Left,
        }
    }
    pub fn xml(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Center => "center",
            Self::Right => "right",
            Self::Justify => "both",
        }
    }
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bold: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub italic: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub underline: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub strike: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub highlight: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_size_pt: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub font_family: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vert_align: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub id: String,
    pub cells: Vec<Cell>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cell {
    pub id: String,
    pub blocks: Vec<Block>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shading: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub col_span: Option<u8>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "snake_case",
    rename_all_fields = "camelCase"
)]
pub enum Block {
    Heading {
        id: String,
        level: u8,
        #[serde(default)]
        align: Align,
        runs: Vec<Run>,
    },
    Paragraph {
        id: String,
        #[serde(default)]
        align: Align,
        runs: Vec<Run>,
    },
    ListItem {
        id: String,
        ordered: bool,
        level: u8,
        runs: Vec<Run>,
    },
    Table {
        id: String,
        rows: Vec<Row>,
    },
    Image {
        id: String,
        media_id: String,
        width_px: f64,
        height_px: f64,
        alt: String,
    },
    PageBreak {
        id: String,
    },
}
impl Block {
    pub fn id(&self) -> &str {
        match self {
            Self::Heading { id, .. }
            | Self::Paragraph { id, .. }
            | Self::ListItem { id, .. }
            | Self::Table { id, .. }
            | Self::Image { id, .. }
            | Self::PageBreak { id } => id,
        }
    }
    pub fn runs(&self) -> Option<&[Run]> {
        match self {
            Self::Heading { runs, .. }
            | Self::Paragraph { runs, .. }
            | Self::ListItem { runs, .. } => Some(runs),
            _ => None,
        }
    }
    pub fn runs_mut(&mut self) -> Option<&mut Vec<Run>> {
        match self {
            Self::Heading { runs, .. }
            | Self::Paragraph { runs, .. }
            | Self::ListItem { runs, .. } => Some(runs),
            _ => None,
        }
    }
}
impl Document {
    pub fn validate(&self) -> Result<()> {
        ensure!(self.version == 1, "unsupported AST version");
        let p = &self.page;
        ensure!(
            [p.width_mm, p.height_mm]
                .into_iter()
                .all(|n| n > 0. && n <= 2000.),
            "invalid page size"
        );
        ensure!(
            [
                p.margins_mm.top,
                p.margins_mm.right,
                p.margins_mm.bottom,
                p.margins_mm.left
            ]
            .into_iter()
            .all(|n| n.abs() <= 2000.),
            "invalid margins"
        );
        let mut ids = HashSet::new();
        let mut id = |s: &str| {
            ensure!(
                !s.is_empty() && s.len() <= 128 && ids.insert(s.to_owned()),
                "invalid or duplicate ID: {s}"
            );
            Ok(())
        };
        for block in &self.blocks {
            id(block.id())?;
            match block {
                Block::Heading { level, .. } => {
                    ensure!((1..=4).contains(level), "invalid heading level")
                }
                Block::ListItem { level, .. } => ensure!(*level < 9, "invalid list level"),
                Block::Image {
                    media_id,
                    width_px,
                    height_px,
                    ..
                } => ensure!(
                    self.media.contains_key(media_id)
                        && (0.01..=100_000.).contains(width_px)
                        && (0.01..=100_000.).contains(height_px),
                    "invalid image"
                ),
                Block::Table { rows, .. } => {
                    ensure!(!rows.is_empty(), "table is empty");
                    for row in rows {
                        id(&row.id)?;
                        ensure!(!row.cells.is_empty(), "row is empty");
                        for cell in &row.cells {
                            id(&cell.id)?;
                            ensure!(!cell.blocks.is_empty(), "cell is empty");
                            for p in &cell.blocks {
                                id(p.id())?;
                                ensure!(
                                    matches!(p, Block::Paragraph { .. }),
                                    "only paragraphs are supported in table cells"
                                );
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
}
