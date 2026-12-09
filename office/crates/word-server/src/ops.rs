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
fn visit(b: &Block, f: &mut impl FnMut(&[Run])) {
    if let Some(r) = b.runs() {
        f(r);
    }
    if let Block::Table { rows, .. } = b {
        for p in rows.iter().flat_map(|r| &r.cells).flat_map(|c| &c.blocks) {
            visit(p, f);
        }
    }
}
pub fn word_count(d: &Document) -> usize {
    let mut count = 0;
    for b in &d.blocks {
        visit(b, &mut |runs| {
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
    fn replace_block(b: &mut Block, update: &mut impl FnMut(&mut Vec<Run>)) {
        if let Some(r) = b.runs_mut() {
            update(r);
        }
        if let Block::Table { rows, .. } = b {
            for p in rows
                .iter_mut()
                .flat_map(|r| &mut r.cells)
                .flat_map(|c| &mut c.blocks)
            {
                replace_block(p, update);
            }
        }
    }
    for b in &mut d.blocks {
        replace_block(b, &mut update);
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
