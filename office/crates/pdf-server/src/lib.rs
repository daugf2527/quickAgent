#![deny(warnings)]

pub mod annotate;
pub mod inspect;
pub mod render;
pub mod sample;
pub mod server;
pub mod tool_rpc;
pub mod transform;
mod uploads;

use anyhow::{ensure, Result};
use lopdf::Document;
use std::{
    fs::File,
    io::{BufReader, Read, Write},
    path::Path,
};

pub const DEFAULT_MAX_PDF: u64 = 512 * 1024 * 1024;
pub const HARD_MAX_PDF: u64 = 2 * 1024 * 1024 * 1024;
const MIN_MAX_PDF: u64 = 64 * 1024 * 1024;

pub fn max_pdf_bytes() -> u64 {
    let raw = std::env::var("PDF_MAX_BYTES").ok();
    configured_limit(raw.as_deref())
}

fn configured_limit(raw: Option<&str>) -> u64 {
    raw.and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_MAX_PDF)
        .clamp(MIN_MAX_PDF, HARD_MAX_PDF)
}

pub(crate) fn check_size(size: u64) -> Result<()> {
    ensure!(
        size <= max_pdf_bytes(),
        "PDF exceeds PDF_MAX_BYTES ({} bytes)",
        max_pdf_bytes()
    );
    Ok(())
}

fn validate(doc: Document) -> Result<Document> {
    ensure!(!doc.is_encrypted(), "encrypted PDFs are not supported");
    ensure!(!doc.get_pages().is_empty(), "PDF has no readable pages");
    Ok(doc)
}

pub fn load(bytes: &[u8]) -> Result<Document> {
    check_size(bytes.len() as u64)?;
    validate(Document::load_mem(bytes)?)
}

pub fn load_file(path: &Path) -> Result<Document> {
    let file = File::open(path)?;
    let metadata = file.metadata()?;
    ensure!(metadata.is_file(), "expected a regular PDF file");
    load_reader(BufReader::new(file), metadata.len())
}

pub fn load_reader<R: Read>(reader: R, size: u64) -> Result<Document> {
    check_size(size)?;
    // lopdf still buffers the input internally; do not allocate a second full copy here.
    validate(Document::load_from(reader.take(size))?)
}

pub fn save_to_writer<W: Write>(mut doc: Document, writer: &mut W) -> Result<()> {
    doc.save_to(writer)?;
    Ok(())
}

pub fn save(doc: Document) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    save_to_writer(doc, &mut bytes)?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limit_clamps() {
        assert_eq!(configured_limit(None), DEFAULT_MAX_PDF);
        assert_eq!(configured_limit(Some("bad")), DEFAULT_MAX_PDF);
        assert_eq!(configured_limit(Some("1")), MIN_MAX_PDF);
        assert_eq!(configured_limit(Some("99999999999")), HARD_MAX_PDF);
    }
}
