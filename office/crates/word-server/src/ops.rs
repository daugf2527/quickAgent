use crate::ast::{Block, Document, Run};
use anyhow::{Context, Result, ensure};
use regex::{Match, RegexBuilder};
use serde::Serialize;

#[derive(Serialize)]
pub struct Heading<'a> {
    pub id: &'a str,
    pub level: u8,
    pub text: String,
}
pub fn heading(b: &Block) -> Option<Heading<'_>> {
    if let Block::Heading {
        id, level, runs, ..
    } = b
    {
        Some(Heading {
            id,
            level: *level,
            text: text(runs),
        })
    } else {
        None
    }
}
pub fn text(runs: &[Run]) -> String {
    runs.iter().map(|r| r.text.as_str()).collect()
}
fn visit(b: &Block, mut f: impl FnMut(&[Run])) {
    if let Some(r) = b.runs() {
        f(r);
    }
    if let Block::Table { rows, .. } = b {
        for p in rows.iter().flat_map(|r| &r.cells).flat_map(|c| &c.blocks) {
            if let Some(r) = p.runs() {
                f(r);
            }
        }
    }
}
pub fn word_count(d: &Document) -> usize {
    let mut count = 0;
    for b in &d.blocks {
        visit(b, |runs| {
            let mut in_word = false;
            for c in runs.iter().flat_map(|r| r.text.chars()) {
                if matches!(c,'\u{3400}'..='\u{9fff}'|'\u{20000}'..='\u{323af}') {
                    count += 1;
                    in_word = false;
                } else if c.is_alphanumeric() {
                    if !in_word {
                        count += 1;
                    }
                    in_word = true;
                } else {
                    in_word = false;
                }
            }
        });
    }
    count
}
pub fn table_cell<'a>(
    d: &'a mut Document,
    id: &str,
    row: usize,
    col: usize,
) -> Result<&'a mut Vec<Block>> {
    let t = d
        .blocks
        .iter_mut()
        .find(|x| x.id() == id)
        .context("table not found")?;
    let Block::Table { rows, .. } = t else {
        anyhow::bail!("block is not a table");
    };
    Ok(&mut rows
        .get_mut(row)
        .and_then(|r| r.cells.get_mut(col))
        .context("cell index out of range")?
        .blocks)
}
pub fn replace(
    d: &mut Document,
    query: &str,
    value: &str,
    case_sensitive: bool,
    dry: bool,
) -> Result<usize> {
    ensure!(
        !query.is_empty() && query.len() <= 8192,
        "query must be 1 to 8192 bytes"
    );
    let re = RegexBuilder::new(&regex::escape(query))
        .case_insensitive(!case_sensitive)
        .build()?;
    let mut count = 0;
    let mut update = |r: &mut Vec<Run>| {
        let s = text(r);
        let matches: Vec<_> = re.find_iter(&s).collect();
        count += matches.len();
        if !dry && !matches.is_empty() {
            *r = replace_runs(r, matches, value);
        }
    };
    for b in &mut d.blocks {
        if let Some(r) = b.runs_mut() {
            update(r);
        }
        if let Block::Table { rows, .. } = b {
            for p in rows
                .iter_mut()
                .flat_map(|r| &mut r.cells)
                .flat_map(|c| &mut c.blocks)
            {
                if let Some(r) = p.runs_mut() {
                    update(r);
                }
            }
        }
    }
    Ok(count)
}
fn replace_runs(runs: &[Run], matches: Vec<Match<'_>>, value: &str) -> Vec<Run> {
    let mut after = Vec::with_capacity(runs.len());
    let mut start = 0;
    let mut matches = matches.into_iter().peekable();
    let mut skip_to = 0;
    for run in runs {
        let end = start + run.text.len();
        let mut changed = run.clone();
        changed.text.clear();
        let mut cursor = start.max(skip_to).min(end);
        while let Some(m) = matches.peek().filter(|m| m.start() < end) {
            changed
                .text
                .push_str(&run.text[cursor - start..m.start() - start]);
            changed.text.push_str(value);
            skip_to = m.end();
            cursor = skip_to.min(end);
            matches.next();
        }
        changed.text.push_str(&run.text[cursor - start..]);
        after.push(changed);
        start = end;
    }
    after
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresetStyle {
    OfficialDoc,
    AcademicPaper,
    ModernTech,
}

impl PresetStyle {
    pub fn from_str_loose(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "official" | "official_doc" | "gongwen" => Some(Self::OfficialDoc),
            "academic" | "academic_paper" | "paper" => Some(Self::AcademicPaper),
            "modern" | "modern_tech" | "tech" => Some(Self::ModernTech),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::OfficialDoc => "国标公文体",
            Self::AcademicPaper => "学术论文体",
            Self::ModernTech => "现代技术文档",
        }
    }
}

/// One-click whole-document typography preset (GB/T Official / Academic / Modern Tech).
pub fn apply_preset_style(doc: &mut Document, preset: PresetStyle) -> usize {
    use crate::ast::{Align, BlockStyle, Margins};
    match preset {
        PresetStyle::OfficialDoc => {
            doc.page.width_mm = 210.0;
            doc.page.height_mm = 297.0;
            doc.page.margins_mm = Margins {
                top: 37.0,
                bottom: 35.0,
                left: 28.0,
                right: 26.0,
            };
            doc.page.show_page_numbers = true;
            doc.page.background_color = None;
        }
        PresetStyle::AcademicPaper => {
            doc.page.width_mm = 210.0;
            doc.page.height_mm = 297.0;
            doc.page.margins_mm = Margins {
                top: 25.4,
                bottom: 25.4,
                left: 31.7,
                right: 31.7,
            };
            doc.page.show_page_numbers = true;
            doc.page.background_color = None;
        }
        PresetStyle::ModernTech => {
            doc.page.width_mm = 210.0;
            doc.page.height_mm = 297.0;
            doc.page.margins_mm = Margins {
                top: 22.0,
                bottom: 22.0,
                left: 19.0,
                right: 19.0,
            };
            doc.page.show_page_numbers = true;
        }
    }

    let mut styled = 0usize;
    for block in &mut doc.blocks {
        let bid = block.id().to_owned();
        let entry = doc
            .block_styles
            .entry(bid.clone())
            .or_insert_with(BlockStyle::default);
        match (preset, block) {
            (PresetStyle::OfficialDoc, Block::Heading { level, align, runs, .. }) => {
                if *level == 1 {
                    *align = Align::Center;
                    entry.line_spacing = Some(1.5);
                    entry.space_before_pt = Some(12.0);
                    entry.space_after_pt = Some(12.0);
                    entry.first_line_indent_chars = None;
                    for r in runs.iter_mut() {
                        r.font_family = Some("SimSun".into());
                        r.font_size_pt = Some(22.0); // 二号
                        r.bold = Some(true);
                        r.color = Some("#111827".into());
                    }
                } else {
                    *align = Align::Left;
                    entry.line_spacing = Some(1.5);
                    entry.space_before_pt = Some(6.0);
                    entry.space_after_pt = Some(4.0);
                    entry.first_line_indent_chars = Some(2.0);
                    for r in runs.iter_mut() {
                        r.font_family = Some(if *level == 2 { "SimHei".into() } else { "KaiTi".into() });
                        r.font_size_pt = Some(16.0); // 三号
                        r.bold = Some(*level == 2);
                        r.color = Some("#111827".into());
                    }
                }
                styled += 1;
            }
            (PresetStyle::OfficialDoc, Block::Paragraph { align, runs, .. }) => {
                *align = Align::Justify;
                entry.line_spacing = Some(1.5);
                entry.first_line_indent_chars = Some(2.0);
                entry.space_before_pt = Some(0.0);
                entry.space_after_pt = Some(0.0);
                for r in runs.iter_mut() {
                    r.font_family = Some("FangSong".into());
                    r.font_size_pt = Some(16.0); // 三号仿宋
                    r.color = Some("#111827".into());
                }
                styled += 1;
            }
            (PresetStyle::AcademicPaper, Block::Heading { level, align, runs, .. }) => {
                *align = if *level == 1 { Align::Center } else { Align::Left };
                entry.line_spacing = Some(1.25);
                entry.first_line_indent_chars = None;
                entry.space_before_pt = Some(if *level == 1 { 12.0 } else { 8.0 });
                entry.space_after_pt = Some(6.0);
                let pt = match *level {
                    1 => 18.0, // 小二
                    2 => 15.0, // 小三
                    3 => 14.0, // 四号
                    _ => 12.0, // 小四
                };
                for r in runs.iter_mut() {
                    r.font_family = Some("SimHei".into());
                    r.font_size_pt = Some(pt);
                    r.bold = Some(true);
                    r.color = Some("#111827".into());
                }
                styled += 1;
            }
            (PresetStyle::AcademicPaper, Block::Paragraph { align, runs, .. }) => {
                *align = Align::Justify;
                entry.line_spacing = Some(1.25);
                entry.first_line_indent_chars = Some(2.0);
                entry.space_after_pt = Some(3.0);
                for r in runs.iter_mut() {
                    r.font_family = Some("SimSun".into());
                    r.font_size_pt = Some(12.0); // 小四宋体
                    r.color = Some("#111827".into());
                }
                styled += 1;
            }
            (PresetStyle::ModernTech, Block::Heading { level, align, runs, .. }) => {
                *align = Align::Left;
                entry.line_spacing = Some(1.3);
                entry.first_line_indent_chars = None;
                entry.space_before_pt = Some(if *level == 1 { 14.0 } else { 10.0 });
                entry.space_after_pt = Some(6.0);
                let pt = match *level {
                    1 => 22.0,
                    2 => 16.0,
                    3 => 14.0,
                    _ => 12.0,
                };
                for r in runs.iter_mut() {
                    r.font_family = Some("Microsoft YaHei".into());
                    r.font_size_pt = Some(pt);
                    r.bold = Some(true);
                    r.color = Some(if *level <= 2 { "#0F766E".into() } else { "#1E293B".into() });
                }
                styled += 1;
            }
            (PresetStyle::ModernTech, Block::Paragraph { align, runs, .. }) => {
                *align = Align::Left;
                entry.line_spacing = Some(1.5);
                entry.first_line_indent_chars = None;
                entry.space_after_pt = Some(6.0);
                for r in runs.iter_mut() {
                    r.font_family = Some("Microsoft YaHei".into());
                    r.font_size_pt = Some(11.0);
                    r.color = Some("#1E293B".into());
                }
                styled += 1;
            }
            _ => {}
        }
    }
    doc.block_styles.retain(|_, v| !v.is_empty());
    styled
}

/// Generate Table-of-Contents blocks from document headings and insert (or refresh) at the top.
pub fn insert_or_update_toc(doc: &mut Document) -> usize {
    use crate::ast::{Align, BlockStyle};
    // Remove previous auto-generated TOC blocks
    doc.blocks.retain(|b| !b.id().starts_with("toc_"));
    doc.block_styles.retain(|k, _| !k.starts_with("toc_"));

    let headings: Vec<(u8, String)> = doc
        .blocks
        .iter()
        .filter_map(|b| {
            let h = heading(b)?;
            let t = h.text.trim().to_owned();
            (!t.is_empty()).then_some((h.level, t))
        })
        .collect();
    if headings.is_empty() {
        return 0;
    }

    let mut toc_blocks = Vec::with_capacity(headings.len() + 2);
    toc_blocks.push(Block::Paragraph {
        id: "toc_title".into(),
        align: Align::Left,
        runs: vec![Run {
            text: "目录".into(),
            bold: Some(true),
            font_size_pt: Some(12.5),
            color: Some("#0F766E".into()),
            ..Run::default()
        }],
    });
    doc.block_styles.insert(
        "toc_title".into(),
        BlockStyle {
            space_after_pt: Some(4.0),
            shading: Some("#F8FAFC".into()),
            ..BlockStyle::default()
        },
    );

    for (idx, (lvl, title)) in headings.iter().enumerate() {
        let id = format!("toc_item_{}", idx + 1);
        let prefix = "    ".repeat(lvl.saturating_sub(1) as usize);
        let bullet = match lvl {
            1 => "▪ ",
            2 => "▸ ",
            _ => "· ",
        };
        toc_blocks.push(Block::Paragraph {
            id: id.clone(),
            align: Align::Left,
            runs: vec![Run {
                text: format!("{prefix}{bullet}{title}"),
                bold: Some(*lvl == 1),
                font_size_pt: Some(if *lvl == 1 { 10.5 } else { 10.0 }),
                color: Some(if *lvl == 1 { "#1E293B".into() } else { "#475569".into() }),
                ..Run::default()
            }],
        });
        doc.block_styles.insert(
            id,
            BlockStyle {
                line_spacing: Some(1.25),
                shading: Some("#F8FAFC".into()),
                ..BlockStyle::default()
            },
        );
    }

    toc_blocks.push(Block::Paragraph {
        id: "toc_divider".into(),
        align: Align::Left,
        runs: vec![Run::default()],
    });
    doc.block_styles.insert(
        "toc_divider".into(),
        BlockStyle {
            divider: true,
            space_after_pt: Some(8.0),
            ..BlockStyle::default()
        },
    );

    let count = headings.len();
    for (i, b) in toc_blocks.into_iter().enumerate() {
        doc.blocks.insert(i, b);
    }
    count
}
