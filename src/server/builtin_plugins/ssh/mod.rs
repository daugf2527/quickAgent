//! Interactive SSH workbench and AI remote operations tools.
//! Core SSH/SFTP/PTY/vault/store/routes live in `qa-plugin-ssh`; this module bridges `ToolHandler`.

pub use qa_plugin_ssh::{client, credentials, live, sftp, store};

pub(crate) mod routes {
    pub use qa_plugin_ssh::routes::*;

    pub(crate) fn router() -> axum::Router {
        with_directory(crate::server::ai_proxy::config_dir())
    }
}

mod package;

pub(super) use package::package;
pub(crate) use package::{is_tool, requires_approval, scoped_with_policy};

#[cfg(all(test, unix))]
mod integration_tests;
