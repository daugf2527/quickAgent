use super::{
    ast_patch::{self, MetadataPatch},
    js_modules,
    model::{Entity, EntityKind, EntityProperty, Manifest, PropertyKind, clean_anchor_path, clean_anchor_ref},
    store::Store,
    turn_evidence::{self, TurnEvidenceCard},
    verify,
};
use rusqlite::{Connection, params};
use serde_json::json;
use std::{path::{Path, PathBuf}, time::{SystemTime, UNIX_EPOCH}};

fn temp_root(label: &str) -> PathBuf {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let root = std::env::temp_dir().join(format!("blueprint-general-{label}-{nonce}"));
    std::fs::create_dir_all(&root).unwrap();
    root
}

fn event(conn: &Connection, seq: i64, kind: &str, value: serde_json::Value) {
    conn.execute(
        "INSERT INTO agent_task_events(task_id,seq,timestamp,kind,data,node_id) VALUES('task',?1,?1,?2,?3,'request')",
        params![seq, kind, value.to_string()],
    ).unwrap();
}

#[test]
fn knowledge_evidence_tracks_office_db_ssh_web_attachments_and_decisions() {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch("CREATE TABLE agent_task_events(task_id TEXT,seq INTEGER,timestamp INTEGER,kind TEXT,data TEXT,node_id TEXT);").unwrap();
    turn_evidence::ensure_schema(&conn).unwrap();
    event(&conn, 1, "user/message", json!({"turn":1,"message":{"content":"Review Q4预算.xlsx and policy.md"}}));
    event(&conn, 2, "tool/call", json!({"name":"io.read","arguments":{"paths":["report.docx","budget.xlsx","policy.md"]}}));
    event(&conn, 3, "tool/call", json!({"name":"db__query","arguments":{"connection":"warehouse","table":"revenue"}}));
    event(&conn, 4, "tool/call", json!({"name":"ssh__exec","arguments":{"host":"prod-eu"}}));
    event(&conn, 5, "tool/call", json!({"name":"web_search","arguments":{"query":"new tax policy"}}));
    event(&conn, 6, "assistant/message", json!({"message":{"content":"结论：新规则从下季度生效。业务政策统一以财务确认的版本为准，并保留来源及适用范围。"}}));
    let card = turn_evidence::extract_turn_evidence(&conn, Path::new("/workspace"), "task", 1).unwrap();
    assert_eq!(card.read_files, ["budget.xlsx", "policy.md", "report.docx"]);
    assert!(card.touched_resources.iter().any(|r| r.starts_with("attachment:")));
    assert!(card.touched_resources.iter().any(|r| r == "db:revenue"));
    assert!(card.touched_resources.iter().any(|r| r == "ssh:prod-eu"));
    assert!(card.touched_resources.iter().any(|r| r == "web:new tax policy"));
    assert!(card.worth_archiving);
    assert_eq!(turn_evidence::read_or_extract(&conn, Path::new("/workspace"), "task", 1).unwrap().touched_resources, card.touched_resources);
}


#[test]
fn chat_task_graph_uses_personal_assets_root_without_leaking_into_project_graph() {
    let state_root = temp_root("chat-graph");
    let project_root = state_root.join("project");
    std::fs::create_dir_all(&project_root).unwrap();
    let conn = crate::server::agent_service::open_db(&state_root).unwrap();
    conn.execute("INSERT INTO agent_session_meta(task_id,workspace,kind) VALUES('chat-task',NULL,'chat')", []).unwrap();
    conn.execute("INSERT INTO agent_session_meta(task_id,workspace,kind) VALUES('code-task',?1,'code')", [project_root.to_string_lossy().as_ref()]).unwrap();
    drop(conn);

    let chat_workspace = crate::context::session_browser::task_workspace(&state_root, "chat-task").unwrap();
    let code_workspace = crate::context::session_browser::task_workspace(&state_root, "code-task").unwrap();
    assert_eq!(chat_workspace, state_root.join("chat-assets"));
    assert_eq!(code_workspace, state_root.join("project"));

    let chat_store = Store::open(&chat_workspace).unwrap();
    let project_store = Store::open(&code_workspace).unwrap();
    chat_store.upsert_js_module("domain.personal", "export class Preference {}\n").unwrap();
    assert!(chat_store.read_js_module("domain.personal").unwrap().is_some());
    assert!(project_store.read_js_module("domain.personal").unwrap().is_none());
    drop(chat_store);
    drop(project_store);
    std::fs::remove_dir_all(state_root).unwrap();
}

#[test]
fn dense_dialogue_is_archived_but_small_talk_is_not() {
    let dense = TurnEvidenceCard {
        assistant_summary: "决策：报价流程必须由财务复核，客户折扣超过百分之十时升级负责人批准。规则适用于续约与新签合同，例外需要留存原因和审批人。该口径可避免销售团队在不同区域采用不一致的折扣标准，并以季度复盘数据调整阈值。新员工培训、销售报价、合同审批以及财务月度核对都必须遵循同一规则。每次批准都需要关联客户、合同版本、折扣比例、审批人和生效日期，以便之后审计和追踪。对于渠道合作方或战略客户的特别条件，应单独建立有责任人和到期时间的例外决策，不能用口头确认覆盖本规则。季度复盘时比较实际折扣、续约率和毛利变化，只有财务负责人确认后才更新阈值，并保留旧决策来源。".into(),
        ..Default::default()
    };
    let greeting = TurnEvidenceCard { assistant_summary: "你好，收到。".into(), ..Default::default() };
    assert!(turn_evidence::is_worth_archiving(&dense));
    assert!(!turn_evidence::is_worth_archiving(&greeting));
}

#[test]
fn general_metadata_patch_and_structured_anchors_are_backward_compatible() {
    assert_eq!(clean_anchor_ref("https://docs.example.test/policy" ).as_deref(), Some("https://docs.example.test/policy"));
    assert_eq!(clean_anchor_ref("db://warehouse/revenue").as_deref(), Some("db://warehouse/revenue"));
    assert_eq!(clean_anchor_ref("ssh://prod-eu/host").as_deref(), Some("ssh://prod-eu/host"));
    assert_eq!(clean_anchor_path(r".\docs\policy.md#L12").as_deref(), Some("docs/policy.md"));
    assert!(clean_anchor_ref("db://warehouse/../secret").is_none());

    let root = temp_root("metadata");
    let store = Store::open(&root).unwrap();
    let source = "export class PricingPolicy { static summary = 'Discount rules'; static anchors = ['https://docs.example.test/pricing', 'db://warehouse/revenue']; }\n";
    store.upsert_js_module("decision.pricing", source).unwrap();
    let parsed = js_modules::parse_js_module("decision.pricing", source).unwrap();
    assert_eq!(parsed.classes[0].domain, "decision");
    assert_eq!(parsed.classes[0].anchors, ["db://warehouse/revenue", "https://docs.example.test/pricing"]);
    let patch: MetadataPatch = serde_json::from_value(json!({
        "namespace":"decision.pricing", "class_name":"PricingPolicy",
        "expected_code_hash":ast_patch::code_hash(source), "add_tags":["pricing"],
        "entity_kind":"policy", "domain":"business"
    })).unwrap();
    store.patch_class_metadata(patch).unwrap();
    let saved = store.read_js_module("decision.pricing").unwrap().unwrap().code;
    let parsed = js_modules::parse_js_module("decision.pricing", &saved).unwrap();
    assert_eq!(parsed.classes[0].entity_kind.as_deref(), Some("policy"));
    assert_eq!(parsed.classes[0].tags, ["pricing"]);
    assert_eq!(parsed.classes[0].domain, "business");
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn verify_sync_does_not_report_concepts_or_resource_anchors_as_missing_files() {
    let root = temp_root("verify");
    let store = Store::open(&root).unwrap();
    let entity = Entity {
        id: "decision.pricing".into(), name: "PricingPolicy".into(), namespace: "decision".into(),
        extends: None, kind: EntityKind::Policy, traits: vec![], file_path: None, summary: "Discount approval policy".into(),
        properties: vec![EntityProperty { id: "source".into(), name: "source".into(), kind: PropertyKind::File,
            value: "db://warehouse/revenue".into(), summary: String::new() }], ports: vec![],
    };
    let report = verify::verify(&store, Some(&Manifest::default()), &[entity], &[], &[]);
    assert!(!report.stale);
    assert_eq!(report.entities["decision.pricing"].status, super::model::PortStatus::Ok);
    drop(store);
    std::fs::remove_dir_all(root).unwrap();
}
