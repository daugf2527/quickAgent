use super::*;
use anyhow::{Result, ensure};
use quickagent_bridge::engineering::archive::{self, Archive, Text};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, atomic::AtomicBool},
};
#[derive(Default)]
pub struct Filing {
    pub data: Archive,
    pub mode: usize,
    pub limit: usize,
    pub job: String,
    pub stop: Option<Arc<AtomicBool>>,
    pub status: String,
}
pub fn file_project(ws: &str, folder: &str, cancel: &AtomicBool) -> Result<Archive> {
    let handle = tokio::runtime::Handle::current();
    archive::scan(
        Path::new(ws),
        Path::new(folder),
        |root, rel, ext, bytes| {
            let mut t = Text::default();
            match ext {
                "dwg" | "dxf" => return handle.block_on(archive::cad_text(root, rel)),
                "pdf" => {
                    let doc = lopdf::Document::load_mem(bytes)?;
                    for page in doc.get_pages().into_keys() {
                        ensure!(!cancel.load(std::sync::atomic::Ordering::Relaxed), "已取消");
                        match pdf_page(&doc, page) {
                            Ok(text) => {
                                for l in text.lines() {
                                    t.push(format!("第 {page} 页"), l)?
                                }
                            }
                            Err(_) => t
                                .warnings
                                .push(format!("第 {page} 页无可读文字，需核对扫描件")),
                        }
                    }
                }
                "xls" | "xlsx" => {
                    let book = SheetPreview::load(rel, bytes).map_err(anyhow::Error::msg)?;
                    for sheet in book.sheets.iter() {
                        let mut rows = BTreeMap::<u32, BTreeMap<u32, String>>::new();
                        for (addr, cell) in &sheet.cells {
                            if cell.formula.is_some() || cell.display.trim().is_empty() {
                                continue;
                            }
                            let Ok(c) = excel_editor_engine::model::Coord::parse(addr) else {
                                continue;
                            };
                            rows.entry(c.row)
                                .or_default()
                                .insert(c.col, cell.display.trim().to_owned());
                        }
                        let mut headers = BTreeMap::new();
                        for (r, cells) in rows {
                            let row = cells.values().cloned().collect::<Vec<_>>().join(" ");
                            if cells.values().any(|s| {
                                matches!(
                                    s.as_str(),
                                    "部位" | "工程部位" | "工区" | "项目" | "施工部位"
                                )
                            }) {
                                headers = cells;
                                continue;
                            }
                            let label = format!("{} · 第 {} 行", sheet.name, r);
                            t.push(label, &row)?;
                            let part = cells
                                .iter()
                                .find(|(col, _)| {
                                    headers.get(*col).is_some_and(|v: &String| {
                                        matches!(
                                            v.as_str(),
                                            "部位" | "工程部位" | "工区" | "项目" | "施工部位"
                                        )
                                    })
                                })
                                .map(|(_, s)| s.as_str())
                                .unwrap_or("");
                            for (col, value) in &cells {
                                let Some(h) = headers.get(col) else { continue };
                                let Some((name, unit)) = h.split_once(['(', '（']) else {
                                    continue;
                                };
                                let unit = unit.trim_end_matches([')', '）']);
                                if value.parse::<f64>().is_err() || part.is_empty() {
                                    continue;
                                }
                                let addr =
                                    excel_editor_engine::model::Coord { row: r, col: *col }.a1();
                                t.push(
                                    format!("{}!{addr} · 表头 {h}", sheet.name),
                                    &format!("部位：{part} {name} {value}{unit}"),
                                )?;
                            }
                        }
                    }
                }
                _ => {
                    let body = plain(rel, bytes)?;
                    for (i, l) in body.lines().enumerate() {
                        t.push(
                            if ext == "docx" {
                                format!("正文第 {} 行", i + 1)
                            } else {
                                format!("第 {} 行", i + 1)
                            },
                            l,
                        )?;
                    }
                }
            }
            Ok(t)
        },
        cancel,
    )
}
