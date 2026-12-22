use crate::kernel::{WorkspaceDoc, compute_doc_version};
use crate::state::{
    OfficeFormat, OfficePreview, OpenPreviewTab, PreviewQuote, PreviewSelection, ReviewAnchor,
    SheetPreview, pdf_page,
};
use rust_docx::{ast::Block, ooxml, ops};

pub(super) fn capture(
    tab: &mut OpenPreviewTab,
    position: iced::Point,
    rendered: Option<(usize, usize, String)>,
) -> Option<PreviewSelection> {
    let doc = tab.doc.as_ref()?;
    if tab.loading || doc.binary || tab.error.is_some() {
        return None;
    }
    let (location, text, anchor) = if let Some(office) = &mut tab.office {
        match office {
            OfficePreview::Pdf {
                page,
                body: Some(Ok(_)),
                ..
            } => {
                let (block, offset, text) = rendered?;
                (
                    format!("第 {page} 页"),
                    text,
                    ReviewAnchor::Pdf {
                        page: *page,
                        block,
                        offset,
                    },
                )
            }
            OfficePreview::Pdf { .. } => return None,
            OfficePreview::Excel(sheet) => {
                sheet.anchor.take()?;
                let (label, text) = sheet.excerpt()?;
                (
                    label,
                    text,
                    ReviewAnchor::Cells {
                        sheet: sheet.sheets[sheet.current].name.clone(),
                        range: sheet.selected?.a1(),
                    },
                )
            }
        }
    } else if let Some((block, offset, text)) = rendered {
        (
            format!("预览第 {block} 段"),
            text,
            ReviewAnchor::Block { block, offset },
        )
    } else {
        let c = tab.editor.cursor();
        let other = c.selection?.line;
        let first = c.position.line.min(other) + 1;
        let last = c.position.line.max(other) + 1;
        let label = if first == last {
            format!("第 {first} 行")
        } else {
            format!("第 {first} 至 {last} 行")
        };
        let a = c.position;
        let b = c.selection?;
        let col = if (a.line, a.column) < (b.line, b.column) {
            a.column
        } else {
            b.column
        };
        let start = doc
            .text
            .split_inclusive('\n')
            .take(first - 1)
            .map(str::len)
            .sum::<usize>()
            + col;
        (
            label,
            tab.editor.selection()?,
            ReviewAnchor::Exact { first, last, start },
        )
    };
    if text.trim().is_empty() {
        return None;
    }
    let version = if tab.dirty {
        "未保存草稿".to_owned()
    } else {
        doc.version.clone()
    };
    Some(PreviewSelection {
        anchor,
        position,
        quote: PreviewQuote {
            path: tab.path.clone(),
            version,
            location,
            text,
        },
    })
}

pub(crate) fn block_text(block: &Block) -> String {
    match block {
        Block::Table { rows, .. } => rows
            .iter()
            .map(|row| {
                row.cells
                    .iter()
                    .map(|cell| {
                        cell.blocks
                            .iter()
                            .map(block_text)
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .collect::<Vec<_>>()
                    .join("　│　")
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ => block.runs().map(ops::text).unwrap_or_default(),
    }
}

pub(crate) fn word_text(bytes: &[u8]) -> Result<String, String> {
    let doc = ooxml::parse(bytes).map_err(|e| format!("解析 Word 文件失败，{e}"))?;
    let text = doc
        .blocks
        .iter()
        .map(block_text)
        .collect::<Vec<_>>()
        .join("\n");
    if text.trim().is_empty() {
        return Err("未提取到正文，请打开 Word 查看原稿".into());
    }
    Ok(text)
}

pub(super) fn office_bytes(
    format: OfficeFormat,
    path: String,
    bytes: Vec<u8>,
) -> Result<(WorkspaceDoc, Option<OfficePreview>), String> {
    let mut text = String::new();
    let office = match format {
        OfficeFormat::Word => {
            text = word_text(&bytes)?;
            None
        }
        OfficeFormat::Pdf => {
            let doc = rust_pdf::load(&bytes).map_err(|e| format!("无法打开 PDF，{e}"))?;
            let count = doc.get_pages().len() as u32;
            let body = Some(pdf_page(&doc, 1));
            Some(OfficePreview::Pdf {
                doc: std::sync::Arc::new(doc),
                page: 1,
                count,
                body,
            })
        }
        OfficeFormat::Excel => Some(OfficePreview::Excel(SheetPreview::load(&path, &bytes)?)),
    };
    Ok((
        WorkspaceDoc {
            path,
            version: compute_doc_version(&bytes),
            bytes: bytes.len(),
            line_ending: "\n".into(),
            truncated: false,
            binary: false,
            editable: false,
            text,
        },
        office,
    ))
}
