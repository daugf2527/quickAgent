use super::*;
use crate::state::{DbColumn, DbConnection, DbFilter, DbStructure};
use iced::widget::text_editor;
use serde_json::json;

fn fixture() -> DbStudioState {
    let mut db = DbStudioState {
        connections: vec![DbConnection {
            id: "conn-1".into(),
            name: "报表库".into(),
            driver: "mysql".into(),
            env: "prod".into(),
            read_only: true,
            database: "report_system".into(),
        }],
        target: Some(DbTarget::Saved("conn-1".into())),
        selected_schema: "report_system".into(),
        ..DbStudioState::default()
    };
    db.open(
        DbTabKind::Table,
        "cmdb_server".into(),
        "report_system".into(),
        "cmdb_server".into(),
    );
    let grid = &mut db.tab_mut().unwrap().grid;
    grid.columns = ["id", "hostname", "password"]
        .map(|name| DbColumn {
            name: name.into(),
            ..Default::default()
        })
        .into();
    grid.rows = vec![vec![
        json!(1),
        json!("raw-host-value"),
        json!("raw-password-value"),
    ]];
    grid.dirty_cells
        .insert((0, 2), json!("dirty-password-value"));
    grid.applied_filter = Some(DbFilter {
        column: "password".into(),
        op: "=".into(),
        value: "filter-password-value".into(),
    });
    grid.selection = Some(DbSelection::Cell(2, 1));
    grid.sort = Some((1, false));
    grid.offset = 50;
    db
}

#[test]
fn table_context_uses_tab_location_but_never_includes_values() {
    let mut db = fixture();
    db.target = Some(DbTarget::Saved("other".into()));
    db.selected_schema = "other_schema".into();
    let ctx = db_context(&db);
    assert_eq!(ctx.badge, "数据库");
    assert_eq!(ctx.detail, "report_system.cmdb_server");
    assert!(ctx.id.contains("conn-1:report_system:cmdb_server:table"));
    for expected in [
        "connection_id=conn-1",
        "报表库",
        "MySQL",
        "PROD",
        "read_only=true",
        "schema=report_system",
        "table=cmdb_server",
        "列：id, hostname, password",
        "第2页",
        "R53C2",
        "hostname DESC",
        "值隐藏",
    ] {
        assert!(
            ctx.prompt_text.contains(expected),
            "missing {expected}: {}",
            ctx.prompt_text
        );
    }
    for forbidden in [
        "raw-host-value",
        "raw-password-value",
        "dirty-password-value",
        "filter-password-value",
        "other_schema",
    ] {
        assert!(!ctx.prompt_text.contains(forbidden));
    }
    assert!(ctx.prompt_text.chars().count() <= MAX_PROMPT);
    db.tab_mut().unwrap().grid.offset = 100;
    assert_eq!(ctx.id, db_context(&db).id);
}

#[test]
fn database_structure_sql_and_empty_connection_are_distinct() {
    let mut db = fixture();
    let table = db_context(&db);
    db.open(
        DbTabKind::Structure,
        "cmdb_server · 结构".into(),
        "report_system".into(),
        "cmdb_server".into(),
    );
    db.tab_mut().unwrap().structure = Some(DbStructure {
        columns: vec![DbColumn {
            name: "password".into(),
            default: Some(json!("default-password-value")),
            ..Default::default()
        }],
        ddl: Some("DDL-secret-value".into()),
        ..Default::default()
    });
    let structure = db_context(&db);
    assert_ne!(structure.id, table.id);
    assert_eq!(structure.detail, table.detail);
    assert!(structure.prompt_text.contains("列：password"));
    assert!(!structure.prompt_text.contains("default-password-value"));
    assert!(!structure.prompt_text.contains("DDL-secret-value"));

    db.open(DbTabKind::Sql, "查询 1".into(), "".into(), "".into());
    db.tab_mut().unwrap().sql = text_editor::Content::with_text(
        "SELECT * FROM table_name WHERE password='sql-password-value' AND id=983454 -- comment-secret",
    );
    db.tab_mut().unwrap().grid.columns.push(DbColumn {
        name: "sql-password-value".into(),
        ..Default::default()
    });
    let sql = db_context(&db);
    assert_eq!(sql.badge, "SQL");
    assert_eq!(sql.detail, "查询 1");
    assert!(
        sql.prompt_text
            .contains("SELECT * FROM ? WHERE ? = ? AND ? = ?")
    );
    assert!(sql.prompt_text.contains("schema=report_system"));
    for forbidden in [
        "sql-password-value",
        "983454",
        "comment-secret",
        "table_name",
    ] {
        assert!(!sql.prompt_text.contains(forbidden));
    }
    for raw in [
        "SELECT $$raw-password$$",
        "SELECT /* raw-password */ 1",
        "SELECT 'raw-password'",
        "SELECT [raw-password]",
    ] {
        assert!(!sql_preview(raw).contains("raw-password"));
    }
    db.open(DbTabKind::Sql, "查询 2".into(), "".into(), "".into());
    assert_ne!(sql.id, db_context(&db).id);

    let empty = db_context(&DbStudioState::default());
    assert_eq!(empty.id, "db:none");
    assert_eq!(empty.detail, "未选择连接");
    assert!(!empty.prompt_text.contains("connection_id="));
}
