//! Right-side panels split by domain:
//! - `inspector`: Files / Changes / Diff / Editor Overview
//! - `code_chat`: Companion Side AI Chat (sharing composer controls from `views::ui`)
//! - `flow_graph`: Turn FlowView graph
//! - `observer`: Live Observer panel

mod code_chat;
mod flow_edges;
mod flow_graph;
mod flow_model;
mod inspector;
mod observer;
mod selection;
pub(super) mod review;
mod office;
pub(crate) use office::reveal_sheet_range;

pub use code_chat::{view_code_chat_dock, view_code_chat_launcher};
pub use flow_graph::view_flow_canvas;
pub use inspector::{
    PREVIEW_CODE_LINE_HEIGHT, preview_code_scroll_id, view_editor_explorer, view_editor_overview,
    view_right_inspector,
};
