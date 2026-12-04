#![recursion_limit = "512"]

mod cli;
mod embedded;
mod resources;
mod index;
mod media;
mod model;
mod context;
mod tools;
mod runtime;
mod server;

pub use cli::run_cli;
pub use embedded::{EmbeddedKernel, EmbeddedKernelOptions, TaskEventStream};
pub use server::agent_service::{HttpEvent as TaskEvent, TaskEventsPage};
