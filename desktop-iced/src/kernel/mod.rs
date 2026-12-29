//! Thin desktop facade over `qa_iced_kernel` and `qa_iced_state::kernel_db`.

#[cfg(test)]
mod tests;

pub(crate) mod hub;
pub(crate) mod hub_share;
pub(crate) mod hub_voice;

pub use qa_iced_kernel::*;
pub use qa_iced_state::kernel_db::*;
