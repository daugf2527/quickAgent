//! Thin desktop facade over `qa_iced_kernel::tool_format_core` + Pure-Paper tool block renderer.

mod render;
#[cfg(test)]
mod tests;

#[allow(unused_imports)]
use crate::icons::ToolIcon;
#[allow(unused_imports)]
use crate::kernel::compute_diff_render_lines;
#[allow(unused_imports)]
use serde_json::Value;

pub use qa_iced_kernel::tool_format_core::*;
pub use render::view_tool_block;
