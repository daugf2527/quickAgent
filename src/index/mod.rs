//! Source and semantic indexes — thin facade over `qa-code-index`.

pub(crate) mod index_refresh;

pub use qa_code_index::index::{
    code_map, go_index, python_index, rust_index, source_read, symbol_description,
    symbol_index_state, symbol_query, syntax_guard, ts_index,
};

fn host_workspace_path(root: &std::path::Path, raw: &str) -> anyhow::Result<std::path::PathBuf> {
    crate::tools::file_edit::workspace_path(root, raw).map_err(anyhow::Error::from)
}

pub(crate) fn ensure_host_hooks() {
    qa_code_index::register_host_hooks(qa_code_index::HostHooks {
        init_db: crate::context::database::init_db,
        get_index_generated_at: crate::context::database::get_index_generated_at,
        upsert_index_metadata: crate::context::database::upsert_index_metadata,
        check_source_access: crate::context::database::check_source_access,
        strip_verbatim_prefix: crate::tools::file_edit::strip_verbatim_prefix,
        workspace_path: host_workspace_path,
    });
}
