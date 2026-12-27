//! In-process Pure-CPU HermitCrab Incremental Memory Engine (`qa-hermitcrab`).
//!
//! Embedded directly inside QuickAgent (`codex-workspace-mcp`) — zero child processes,
//! zero external `.exe`, zero Python, zero network ports.

pub mod clause_hippo_256;
pub mod code_vectors;
pub mod hcom1_operator;
pub mod math64;
pub mod memory_engine;
pub mod reasoning_layer;
pub mod sync;

pub use clause_hippo_256::ClauseHippo256;
pub use code_vectors::{BoundBlueprintRef, CodeSymbolHit, CodeVectorStats, ResolvedCodeAnchor};
pub use hcom1_operator::{Hcom1OperatorReasoner, Hcom1Output};
pub use memory_engine::{
    CodeSymbolCardInput, CompactStaleReport, ConflictHit, FileSymbolsSyncReport,
    Hcom1RecallSummary, HermitCrabMemoryEngine, IngestReport, InvalidateReport,
    InvalidateRequest, MemoryRecordInput, RecallHit, RecallRequest, RecallResponse,
    TeacherCommitReport, TeacherQuestion, TrajectoryInput,
};
pub use sync::{
    WorkspaceEnginePool, build_teacher_prompt_messages, db_path_for_workspace, norm_ws_key,
    parse_teacher_lesson_response, sync_workspace_sources,
};
