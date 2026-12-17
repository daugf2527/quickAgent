//! Thin desktop facade over `qa_iced_kernel` and `qa_iced_state::kernel_db`.

#[cfg(test)]
mod tests;

pub use qa_iced_kernel::*;
pub use qa_iced_state::kernel_db::*;
