//! Extended Word Studio handlers (Typst PDF export, table valign/keep-together/zebra,
//! image alignment, and dynamic `Block::Toc` insertion).
//!
//! Kept separate from `update_word.rs` to respect the `< 2000` line per-file modular rule.

use crate::QuickAgentApp;
use crate::state::{Message, WordMessage};
use iced::Task;
use rust_docx::ast::{Align, Block, VAlign};
use std::path::{Path, PathBuf};

fn strip_verbatim(raw: &str) -> String {
    if let Some(rest) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{rest}")
    } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
        rest.to_owned()
    } else {
        raw.to_owned()
    }
}

impl QuickAgentApp {
    pub(super) fn handle_word_ext(&mut self, msg: WordMessage) -> Task<Message> {
        use WordMessage::*;
        match msg {
            TableSetCellValign(valign) => {
                let st = &mut self.state.word_studio;
                let Some(idx) = st.selected_block else {
                    return Task::none();
                };
                if !matches!(st.document.blocks.get(idx), Some(Block::Table { .. })) {
                    return Task::none();
                }
                st.push_undo();
                let selected_cell = st.selected_cell;
                if let Some(Block::Table { rows, .. }) = st.document.blocks.get_mut(idx) {
                    if let Some((r, c)) = selected_cell {
                        if let Some(cell) = rows.get_mut(r).and_then(|row| row.cells.get_mut(c)) {
                            cell.valign = valign;
                        }
                    } else {
                        for row in rows.iter_mut() {
                            for cell in row.cells.iter_mut() {
                                cell.valign = valign;
                            }
                        }
                    }
                    st.dirty = true;
                    let label = match valign {
                        VAlign::Top => "顶对齐",
                        VAlign::Center => "垂直居中",
                        VAlign::Bottom => "底对齐",
                    };
                    st.notice = Some(format!("已设置单元格{label}"));
                }
                Task::none()
            }
            TableToggleKeepTogether => {
                let st = &mut self.state.word_studio;
                let Some(idx) = st.selected_block else {
                    return Task::none();
                };
                if !matches!(st.document.blocks.get(idx), Some(Block::Table { .. })) {
                    return Task::none();
                }
                st.push_undo();
                if let Some(Block::Table {
                    rows,
                    keep_together,
                    ..
                }) = st.document.blocks.get_mut(idx)
                {
                    let effective = keep_together.unwrap_or(rows.len() <= 14);
                    let next = !effective;
                    *keep_together = Some(next);
                    st.dirty = true;
                    st.notice = Some(if next {
                        "已启用整表防跨页（导出 PDF 时整体保持同页）".into()
                    } else {
                        "已允许长表跨页（导出 PDF 时自动重复表头）".into()
                    });
                }
                Task::none()
            }
            TableApplyZebra => {
                let st = &mut self.state.word_studio;
                let Some(idx) = st.selected_block else {
                    return Task::none();
                };
                if !matches!(st.document.blocks.get(idx), Some(Block::Table { .. })) {
                    return Task::none();
                }
                st.push_undo();
                if let Some(Block::Table { rows, .. }) = st.document.blocks.get_mut(idx) {
                    for (ri, row) in rows.iter_mut().enumerate() {
                        let shade = if ri == 0 {
                            Some("#E2E8F0".to_owned())
                        } else if ri % 2 == 0 {
                            Some("#F8FAFC".to_owned())
                        } else {
                            None
                        };
                        for cell in row.cells.iter_mut() {
                            cell.shading = shade.clone();
                        }
                    }
                    st.dirty = true;
                    st.notice = Some("已为当前表格应用斑马纹底纹".into());
                }
                Task::none()
            }
            SetImageAlign(idx, align) => {
                let st = &mut self.state.word_studio;
                if matches!(st.document.blocks.get(idx), Some(Block::Image { .. })) {
                    st.push_undo();
                    if let Some(Block::Image {
                        align: img_align, ..
                    }) = st.document.blocks.get_mut(idx)
                    {
                        *img_align = Some(align);
                        st.dirty = true;
                        let label = match align {
                            Align::Left => "左对齐",
                            Align::Center => "居中对齐",
                            Align::Right => "右对齐",
                            Align::Justify => "居中对齐",
                        };
                        st.notice = Some(format!("已设置图片{label}"));
                    }
                }
                Task::none()
            }
            InsertTocBlock => {
                let st = &mut self.state.word_studio;
                st.push_undo();
                let toc_id = st.next_id("toc");
                let insert_at = st
                    .selected_block
                    .map(|i| i + 1)
                    .unwrap_or(0)
                    .min(st.document.blocks.len());
                st.document.blocks.insert(
                    insert_at,
                    Block::Toc {
                        id: toc_id,
                        title: Some("目录".into()),
                        depth: Some(3),
                        page_break_after: Some(true),
                    },
                );
                st.selected_block = Some(insert_at);
                st.dirty = true;
                st.rebuild_derived();
                st.notice = Some("已插入动态目录块（导出 Typst PDF 时自动生成真实页码）".into());
                Task::none()
            }
            ExportTypesetPdf => {
                let doc = self.state.word_studio.document.clone();
                let ws = self.state.active_workspace();
                let target = if let Some(p) = self.state.word_studio.file_path.as_deref() {
                    PathBuf::from(strip_verbatim(p)).with_extension("pdf")
                } else {
                    let base = if doc.title.trim().is_empty() {
                        "untitled".to_owned()
                    } else {
                        doc.title.trim().replace(['/', '\\', ':'], "_")
                    };
                    let rel = format!("{base}.pdf");
                    if ws.trim().is_empty() {
                        PathBuf::from(rel)
                    } else {
                        Path::new(&ws).join(rel)
                    }
                };
                self.state.word_studio.notice = Some("正在使用 Typst 引擎排版导出 PDF…".into());
                self.state.word_studio.error = None;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || -> Result<String, String> {
                            let opts = rust_docx::typeset::RenderOptions::default();
                            let rendered = rust_docx::typeset::render_to_pdf(
                                &doc,
                                &[],
                                &opts,
                                rust_docx::typeset::Engine::Typst,
                                60,
                            )
                            .map_err(|e| format!("{e:#}"))?;
                            if let Some(parent) = target.parent() {
                                let _ = std::fs::create_dir_all(parent);
                            }
                            let tmp = target.with_extension("pdf.tmp");
                            std::fs::write(&tmp, &rendered.pdf_bytes)
                                .map_err(|e| format!("写入 PDF 临时文件失败：{e}"))?;
                            if let Err(e) = std::fs::rename(&tmp, &target) {
                                let _ = std::fs::remove_file(&tmp);
                                return Err(format!("替换目标 PDF 失败：{e}"));
                            }
                            let display =
                                strip_verbatim(&target.to_string_lossy()).replace('\\', "/");
                            let pages = rendered
                                .page_count
                                .map(|n| format!("（{n} 页，{} ms）", rendered.compile_ms))
                                .unwrap_or_else(|| format!("（{} ms）", rendered.compile_ms));
                            Ok(format!("已导出排版 PDF：{display} {pages}"))
                        })
                        .await
                        .map_err(|e| format!("PDF 导出任务异常：{e}"))?
                    },
                    |res| Message::Word(ExportTypesetPdfDone(res)),
                )
            }
            ExportTypesetPdfDone(Ok(msg)) => {
                self.state.word_studio.notice = Some(msg);
                Task::none()
            }
            ExportTypesetPdfDone(Err(err)) => {
                self.state.word_studio.error = Some(format!("导出 PDF 失败：{err}"));
                Task::none()
            }
            _ => Task::none(),
        }
    }
}
