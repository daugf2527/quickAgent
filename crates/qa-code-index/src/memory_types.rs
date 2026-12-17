//! Shared symbol business-context DTOs and SQLite row mapper used by both `qa-code-index` and `context::memory`.

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Error, Debug)]
pub enum MemoryError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("database error: {0}")]
    Db(#[from] rusqlite::Error),
}

pub type Result<T> = std::result::Result<T, MemoryError>;

fn default_stale() -> bool {
    true
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct SymbolBusinessContext {
    #[serde(default)]
    pub updated_at_unix: u64,
    #[serde(default)]
    pub workspace_root: String,
    pub symbol_id: String,
    pub symbol_name: String,
    pub language: String,
    pub file_path: String,
    pub belongs_to_area: String,
    pub business_role: String,
    #[serde(default)]
    pub common_tasks: Vec<String>,
    #[serde(default)]
    pub read_when: String,
    #[serde(default)]
    pub avoid_when: String,
    #[serde(default)]
    pub risks: String,
    #[serde(default)]
    pub confidence: f64,
    #[serde(default)]
    pub qualified_name: String,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub code_hash: String,
    #[serde(default)]
    pub definition_hash: String,
    #[serde(default = "default_stale")]
    pub stale: bool,
}

#[derive(Debug, Deserialize)]
pub struct RecordSymbolBusinessContextRequest {
    #[serde(flatten)]
    pub description: crate::index::symbol_description::RecordOptions,
    pub workspace_root: String,
    #[serde(default)]
    pub symbol_id: String,
    #[serde(default)]
    pub symbol_name: String,
    #[serde(default)]
    pub language: String,
    #[serde(default)]
    pub file_path: String,
    #[serde(default)]
    pub belongs_to_area: String,
    pub business_role: String,
    #[serde(default)]
    pub common_tasks: Vec<String>,
    #[serde(default)]
    pub read_when: String,
    #[serde(default)]
    pub avoid_when: String,
    #[serde(default)]
    pub risks: String,
    #[serde(default)]
    pub confidence: f64,
}

pub const SYMBOL_CONTEXT_SELECT: &str = "SELECT updated_at_unix, workspace_root, symbol_id, symbol_name, language, file_path, belongs_to_area, business_role, common_tasks, read_when, avoid_when, risks, confidence, qualified_name, keywords, scope, source, code_hash, stale, definition_hash FROM symbol_business_contexts";

pub fn symbol_business_context_from_row(
    row: &rusqlite::Row<'_>,
) -> rusqlite::Result<SymbolBusinessContext> {
    let updated_at_unix: i64 = row.get(0)?;
    let common_tasks_json: String = row.get(8)?;
    Ok(SymbolBusinessContext {
        updated_at_unix: updated_at_unix as u64,
        workspace_root: row.get(1)?,
        symbol_id: row.get(2)?,
        symbol_name: row.get(3)?,
        language: row.get(4)?,
        file_path: row.get(5)?,
        belongs_to_area: row.get(6)?,
        business_role: row.get(7)?,
        common_tasks: serde_json::from_str(&common_tasks_json).unwrap_or_default(),
        read_when: row.get(9)?,
        avoid_when: row.get(10)?,
        risks: row.get(11)?,
        confidence: row.get(12)?,
        qualified_name: row.get(13)?,
        keywords: serde_json::from_str(&row.get::<_, String>(14)?).unwrap_or_default(),
        scope: row.get(15)?,
        source: row.get(16)?,
        code_hash: row.get(17)?,
        stale: row.get(18)?,
        definition_hash: row.get(19)?,
    })
}
