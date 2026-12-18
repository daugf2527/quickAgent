#![allow(dead_code)]
//! Office & Design Studio views (Word, Excel, PPT, PDF, Markdown, Design Studio, Hub) for `quickagent-iced`.

pub(crate) use qa_iced_core::{icons, theme};
pub(crate) use qa_iced_state::kernel;
pub(crate) use qa_iced_state::state;
pub(crate) use qa_iced_ui::{markdown_view, numbered_editor, preview_syntax, text_cache, widgets};

pub mod views {
    pub use crate::office;
    pub use qa_iced_core::{bold_font, mono_font, semibold_font, ui_font};
    pub use qa_iced_ui::{leaf_primary_btn, panel_resizer, split_portions, status_color, typography, ui};
}

pub mod office;
pub use office::*;
