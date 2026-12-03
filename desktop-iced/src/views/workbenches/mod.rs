//! Dedicated domain workbenches (each strictly < 2,000 lines):
//! - `blueprint_graph` / `blueprint` / `blueprint_drawer`: Knowledge Graph & Blueprint Studio
//! - `git`: Git Workbench
//! - `daily_report`: Daily Report Studio
//! - `flows`: Skill/Flow Workbench Shell

mod blueprint;
mod blueprint_drawer;
mod blueprint_graph;
mod daily_report;
mod flows;
mod git;

pub use daily_report::view_daily_report;
pub use flows::view_workbench_shell;
pub use git::view_git;
