#![allow(dead_code)]
//! Central Elm-architecture state, studio models, DB SQL builders, and snow effect for `quickagent-iced`.

pub(crate) use qa_iced_core::{theme, workspace_columns};
pub(crate) use qa_iced_kernel::{gpu_guard, tool_format_core as tool_format, weather};

pub mod kernel {
    pub use crate::kernel_db::*;
    pub use qa_iced_kernel::*;
}

pub mod views {
    pub use crate::composer_shader;
    pub use crate::snow_effect;
    pub use qa_iced_core::{bold_font, mono_font, semibold_font, ui_font};
}

pub mod composer_shader;
pub mod kernel_db;
pub mod snow_effect;
pub mod state;

pub use state::*;
