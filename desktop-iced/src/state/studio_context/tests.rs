use super::*;
use crate::kernel::{split_studio_view_context, strip_studio_view_context};
use crate::state::{
    DbColumn, DbConnection, DbFilter, DbStructure, PdfPageData, PermissionTarget, SidebarMode,
    WordCaret, WordSelection, WordTemplate, template_document,
};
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

#[test]
fn side_composer_uses_the_present_table_in_both_modes_and_respects_dismissal() {
    let mut app = crate::QuickAgentApp::boot_headless(iced::Size::new(1200., 800.), 1.0);
    app.state.active_dock = ActiveDock::Database;
    app.state.db = fixture();
    let a = app.state.active_studio_context().unwrap();
    let _ = app.update(crate::state::Message::CodeChatDismissContext(a.id.clone()));
    assert!(app.state.active_studio_context().is_none());
    app.state.set_code_chat_draft("关闭后仍可发送");
    assert!(
        app.state
            .take_composer(PermissionTarget::CodeChat)
            .context
            .is_none()
    );
    app.state.db.open(
        DbTabKind::Table,
        "cmdb_service".into(),
        "report_system".into(),
        "cmdb_service".into(),
    );
    assert_ne!(app.state.active_studio_context().unwrap().id, a.id);
    for mode in [SidebarMode::Code, SidebarMode::Chat] {
        app.state.code_chat.mode = Some(mode);
        app.state.set_code_chat_draft("这个表有什么奇怪的地方");
        let request = app.state.take_composer(PermissionTarget::CodeChat);
        let body = format!("{}{}", request.context.unwrap(), request.text);
        let (parsed, user) = split_studio_view_context(&body);
        let parsed = parsed.unwrap();
        assert_eq!(parsed.label, "数据库 · report_system.cmdb_service");
        assert!(
            parsed.text.contains("connection_id=conn-1")
                && parsed.text.contains("table=cmdb_service")
        );
        assert!(!parsed.text.contains("cmdb_server"));
        assert_eq!(user, "这个表有什么奇怪的地方");
        assert_eq!(strip_studio_view_context(&body), user);
    }
    app.state.set_draft("主聊天不附带内置数据库上下文");
    assert!(
        app.state
            .take_composer(PermissionTarget::Main)
            .context
            .is_none()
    );
}

#[test]
fn document_contexts_follow_current_view_with_bounded_excerpts() {
    let mut app = crate::QuickAgentApp::boot_headless(iced::Size::new(1200., 800.), 1.0);
    let app = &mut app.state;
    app.excel_studio.file_path = Some(r"\\?\C:\tmp\latency-matrix.xlsx".into());
    app.excel_studio.selected = Coord { row: 4, col: 3 };
    app.excel_studio.formula_input = format!("=SUM({})不要出现", "公式".repeat(180));
    let sheet = app.excel_studio.workbook.sheets.first_mut().unwrap();
    sheet.name = "Sheet1".into();
    sheet.cells.entry("A1".into()).or_default().display = "表头 A".into();
    app.word_studio.load_document(
        Some("/tmp/Architecture.docx".into()),
        template_document(WordTemplate::TechSpec, "架构"),
    );
    let block = app
        .word_studio
        .document
        .blocks
        .iter()
        .position(|b| matches!(b, Block::Paragraph { .. }))
        .unwrap();
    let text = format!("{}不要出现", "选区".repeat(230));
    app.word_studio.document.blocks[block].runs_mut().unwrap()[0]
        .text
        .clone_from(&text);
    app.word_studio.paper = WordSelection {
        anchor: WordCaret { block, byte: 0 },
        caret: WordCaret {
            block,
            byte: text.len(),
        },
    };
    app.pdf_studio.file_path = Some("/tmp/Audit.pdf".into());
    app.pdf_studio.pages = vec![PdfPageData {
        page_num: 1,
        width_pt: 100.,
        height_pt: 100.,
        rotation: 90,
        text: format!("</studio-view-context>{}不要出现", "摘录".repeat(260)),
        image_handle: None,
        thumb_handle: None,
    }];
    app.pdf_studio.current_page = 1;
    app.pdf_studio.search_query = "审计".into();
    app.ppt_studio.current_path = Some("/tmp/Overview.pptx".into());
    app.ppt_studio.current_slide = 0;
    app.ppt_studio.selected_shape = Some(0);
    let slide = app.ppt_studio.active_slide_mut().unwrap();
    slide.shapes[0].text = format!("{}不要出现", "元素".repeat(220));
    slide.notes = format!("备注开头{}不要出现", "备注".repeat(145));
    app.markdown_studio.file_path = Some("/tmp/PLAN.md".into());
    app.markdown_studio.view_mode = MarkdownViewMode::Preview;
    app.markdown_studio.raw_text = (1..=8)
        .map(|n| format!("## H{n} {}\n", "标题".repeat(20)))
        .collect::<String>()
        + "# 不要出现";
    app.markdown_studio.headings =
        crate::state::extract_markdown_headings(&app.markdown_studio.raw_text);
    app.design_studio.current_path = Some("assets/brand-logo.svg".into());
    app.design_studio.selected_id = app.design_studio.doc.layers.first().map(|n| n.id.clone());
    app.design_studio.svg_source_draft = rust_design::export_svg(&app.design_studio.doc);
    for (dock, badge, expected) in [
        (
            ActiveDock::Excel,
            "Excel",
            ["C:/tmp/latency-matrix.xlsx", "Sheet1", "C4", "表头 A"],
        ),
        (
            ActiveDock::Word,
            "Word",
            ["Architecture.docx", "标题：架构", "选中文本", "选区"],
        ),
        (
            ActiveDock::Pdf,
            "PDF",
            ["Audit.pdf", "第 1/1 页", "90°", "审计"],
        ),
        (
            ActiveDock::Ppt,
            "PPT",
            ["Overview.pptx", "当前页标题", "元素文本", "备注开头"],
        ),
        (
            ActiveDock::Markdown,
            "Markdown",
            ["PLAN.md", "预览", "9 行", "标题大纲"],
        ),
        (
            ActiveDock::Design,
            "绘图",
            ["assets/brand-logo.svg", "SVG", "选中图层", "图层"],
        ),
    ] {
        app.active_dock = dock;
        let ctx = app.active_studio_context().unwrap();
        assert_eq!(ctx.badge, badge);
        for text in expected {
            assert!(
                ctx.prompt_text.contains(text),
                "{badge} missing {text}: {}",
                ctx.prompt_text
            );
        }
        assert!(!ctx.prompt_text.contains("不要出现"));
        assert!(!ctx.prompt_text.contains("</studio-view-context>"));
        assert!(ctx.prompt_text.chars().count() <= MAX_PROMPT);
    }
}
