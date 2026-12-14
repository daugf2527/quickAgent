//! Unified in-window Office Studios & 3x2 Office Hub (`views/office/`).

mod design;
mod excel;
mod hub;
mod markdown;
pub(super) mod menu_icons;
mod pdf;
mod ppt;
mod word;

pub use design::view_design_studio;
pub(crate) use design::svg_code::format_pretty_svg;
pub use excel::view_excel_studio;
pub use hub::view_office_hub;
pub use markdown::view_markdown_studio;
pub use pdf::view_pdf_studio;
pub use ppt::view_ppt_studio;
pub use word::view_word_studio;
