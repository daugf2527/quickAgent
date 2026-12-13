pub mod package;
mod reader;
mod template;
mod writer;
pub use reader::parse;
pub use writer::export;

use roxmltree::Node;
pub(crate) const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
pub(crate) const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const CT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const PIC: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
const DE: &str = "urn:quick-editor:docx:1";
const CP: &str = "http://schemas.openxmlformats.org/package/2006/metadata/core-properties";
const DC: &str = "http://purl.org/dc/elements/1.1/";
const DOC: &str = "word/document.xml";
const STYLES: &str = "word/styles.xml";
const NUM: &str = "word/numbering.xml";
const COMMENTS: &str = "word/comments.xml";
const DOC_RELS: &str = "word/_rels/document.xml.rels";
const CONTENT_TYPES: &str = "[Content_Types].xml";
const CORE: &str = "docProps/core.xml";

fn xml<'a>(
    parts: &'a package::Parts,
    part: &str,
) -> anyhow::Result<Option<roxmltree::Document<'a>>> {
    parts
        .get(part)
        .map(|v| Ok(roxmltree::Document::parse(std::str::from_utf8(v)?)?))
        .transpose()
}
fn w(n: Node<'_, '_>, tag: &str) -> bool {
    n.has_tag_name((W, tag))
}
fn child<'a, 'b>(n: Node<'a, 'b>, tag: &str) -> Option<Node<'a, 'b>> {
    n.children().find(|&n| w(n, tag))
}
fn attr<'a>(n: Node<'a, '_>, name: &str) -> Option<&'a str> {
    n.attribute((W, name))
}
fn val<'a>(n: Node<'a, '_>) -> Option<&'a str> {
    attr(n, "val")
}
fn esc(s: &str) -> std::borrow::Cow<'_, str> {
    quick_xml::escape::escape(s)
}
