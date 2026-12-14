#![deny(warnings)]

pub mod model;
pub mod ops;
pub mod package;
pub mod svg_import;
pub mod tool_rpc;
pub mod write;

pub use model::{
    AlignOnSlide, PptAlign, PptDeck, PptLayout, PptShape, PptSlide, PptTheme, PptVAlign,
    PptVisual, ZOrderOp,
};
pub use package::{normalize_new_ppt_relpath, strip_verbatim_path};
