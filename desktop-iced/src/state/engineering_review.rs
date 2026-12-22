use super::*;
use crate::kernel::compute_doc_version;
use anyhow::{Context, Result, ensure};
use quickagent_bridge::engineering::{self as eng, Location};
use std::{collections::HashMap, path::Path};

#[derive(Default, Debug, Clone)]
pub struct ProjectReview {
    pub ledger: eng::Ledger,
    pub locations: HashMap<String, Option<PreviewNote>>,
    pub imports: Vec<(PreviewNote, RagHit)>,
    pub tasks: Vec<PreviewNote>,
}
pub fn location_id(loc: &Location) -> String {
    eng::digest(&serde_json::to_vec(loc).unwrap_or_default())
}
pub fn check_only(n: &PreviewNote) -> bool {
    n.id.starts_with("verify-")
}
fn change_id(prefix: &str, row: &eng::Record, kind: &str, key: &str) -> Result<String> {
    Ok(format!(
        "{prefix}-{}",
        eng::digest(&serde_json::to_vec(&(
            &row.part,
            &row.name,
            &row.revision,
            &row.source.sha256,
            kind,
            key
        ))?)
    ))
}
pub fn verify_change(ws: &str, n: &PreviewNote) -> Result<()> {
    if !n.id.starts_with("change-") {
        return Ok(());
    }
    let root = Path::new(ws);
    let ledger = eng::read(root)?;
    let mut seen = std::collections::HashSet::new();
    for row in ledger.rows.iter().rev() {
        if !seen.insert((&row.part, &row.name)) {
            continue;
        }
        for u in &row.uses {
            if u.kind == "方案"
                && change_id("change", row, &u.kind, &location_id(&u.target))? == n.id
            {
                ensure!(row.source.current(root), "变更图纸已换版或缺失，请重新复核");
                return Ok(());
            }
        }
    }
    anyhow::bail!("参数已有新版或台账已变化，请重新核对")
}
fn note(loc: &Location, bytes: &[u8]) -> Option<PreviewNote> {
    let body = std::str::from_utf8(bytes).ok()?;
    if loc.line == 0 || loc.quote.trim().is_empty() {
        return None;
    }
    let line_start: usize = body
        .split_inclusive('\n')
        .take(loc.line - 1)
        .map(str::len)
        .sum();
    let mut matches = body
        .get(line_start..)?
        .match_indices(&loc.quote)
        .take_while(|(p, _)| !body[line_start..line_start + *p].contains('\n'));
    let start = line_start + matches.next()?.0;
    if matches.next().is_some() {
        return None;
    }
    let mut n = ref_note(
        PreviewQuote {
            path: loc.path.clone(),
            version: compute_doc_version(bytes),
            text: loc.quote.clone(),
            location: String::new(),
        },
        ReviewAnchor::Lines {
            first: loc.line,
            last: loc.line,
        },
    );
    set_position(&mut n, body, start, &compute_doc_version(bytes));
    Some(n)
}
impl ProjectReview {
    pub fn read(ws: &str) -> Result<Self> {
        let root = Path::new(ws);
        let ledger = eng::read(root)?;
        let mut out = Self::default();
        let mut paths = HashMap::<&str, Vec<&Location>>::new();
        for l in ledger
            .rows
            .iter()
            .flat_map(|r| std::iter::once(&r.source).chain(r.uses.iter().map(|u| &u.target)))
            .chain(ledger.citations.iter().map(|c| &c.target))
        {
            paths.entry(&l.path).or_default().push(l);
        }
        for (path, locs) in paths {
            let Ok(p) = eng::resolve(root, path) else {
                continue;
            };
            if !p.metadata().is_ok_and(|m| m.len() <= 64 * 1024 * 1024) {
                continue;
            }
            let Ok(bytes) = std::fs::read(p) else {
                continue;
            };
            let digest = eng::digest(&bytes);
            for l in locs {
                if l.sha256 == digest {
                    out.locations.insert(location_id(l), note(l, &bytes));
                }
            }
        }
        for c in &ledger.citations {
            let id = location_id(&c.target);
            if let Some(Some(n)) = out.locations.get(&id) {
                for h in RagHit::from_tool(&c.evidence) {
                    let mut n = n.clone();
                    n.id = format!("auto-{id}-{}", eng::digest(&serde_json::to_vec(&h)?));
                    out.imports.push((n, h));
                }
            }
        }
        for row in &ledger.rows {
            if row.previous(&ledger.rows).is_none() {
                continue;
            }
            let summary = row.summary(&ledger.rows);
            let source_current = out.locations.contains_key(&location_id(&row.source));
            let source = format!(
                "{} {}，{}",
                row.source.path, row.source.locator, row.source.quote
            );
            for u in &row.uses {
                let key = location_id(&u.target);
                let editable = source_current
                    && u.kind == "方案"
                    && out.locations.get(&key).is_some_and(Option::is_some);
                let mut n = out
                    .locations
                    .get(&key)
                    .and_then(Clone::clone)
                    .unwrap_or_else(|| {
                        ref_note(
                            PreviewQuote {
                                path: u.target.path.clone(),
                                version: String::new(),
                                text: u.target.quote.clone(),
                                location: u.target.locator.clone(),
                            },
                            ReviewAnchor::Lines {
                                first: u.target.line.max(1),
                                last: u.target.line.max(1),
                            },
                        )
                    });
                let prefix = if u.kind == "方案" && u.target.line > 0 {
                    "change"
                } else {
                    "verify"
                };
                n.id = change_id(prefix, row, &u.kind, &key)?;
                let duty = match u.kind.as_str() {
                    "计算书" => "需复算，核对输入和计算结果",
                    "方案" => "核对原文并提出修订",
                    "交底" => "核对现场交底",
                    _ => "核实现场与图纸",
                };
                let status = if !source_current || !out.locations.contains_key(&key) {
                    "资料已变或缺失，先核实版本。"
                } else if row.source.line == 0 {
                    "图纸摘录待人工核验。"
                } else {
                    ""
                };
                if !editable && prefix == "change" {
                    n.quote.version.clear();
                }
                n.comment = format!(
                    "{summary}。{duty}。{status}依据为{source}。变更原因为{}",
                    row.reason
                );
                out.tasks.push(n)
            }
        }
        out.ledger = ledger;
        Ok(out)
    }
}
impl ReviewBook {
    pub fn import_project(&mut self, mut data: ProjectReview) -> Result<()> {
        ensure!(self.error.is_none(), "意见清单读取失败，请刷新");
        let mut next = self.notes.clone();
        for n in data.tasks.drain(..) {
            if !next.iter().any(|x| x.id == n.id) {
                next.push(n)
            }
        }
        if next != self.notes {
            self.persist(next).map_err(anyhow::Error::msg)?;
        }
        let j = &self.desk.journal;
        let added: Vec<_> = data
            .imports
            .drain(..)
            .filter(|(a, h)| {
                !j.imported.contains(&a.id)
                    && !j
                        .citations
                        .iter()
                        .any(|(n, c)| n.quote == a.quote && n.anchor == a.anchor && h == c)
            })
            .collect();
        if !added.is_empty() {
            self.desk
                .change(|j| {
                    for (n, h) in added {
                        if j.imported.insert(n.id.clone()) {
                            j.citations.push((n, h));
                        }
                    }
                    Ok(())
                })
                .context("自动保存引用失败")?;
        }
        self.desk.project = data;
        Ok(())
    }
}
