#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! External QuickAgent Database Native Studio (`db-iced`).
//!
//! Full native client for QuickAgent's `db-server` via `/agent/skill-packages/db/local-api/api/*`:
//! - Connection list (saved MySQL/Postgres/SQLite profiles + `workspace_sqlite` discovery)
//! - Inline New Connection + Test Connection drawer (`POST api/connections/test` & `POST api/connections`)
//! - 2-step schema/table tree + table filter + live column & DDL inspection
//! - Sticky-gutter SQL `NumberedEditor` (`Ctrl/Cmd+Enter` run, `Wrapping::None` + bidirectional scroll)
//! - Read-only query + safe write-SQL (`POST api/execute`) with read-only & `prod` confirmation guard
//! - Bidirectional paginated data grid with `db.focus_view`-style column/row/cell highlight & AI sync
//! - `.xlsx` export (`POST api/xlsx/export`) + offline demo & `--headless-repl` verification

use iced::widget::{button, column, container, row, scrollable, space, text, text_editor, text_input};
use iced::{Alignment, Color, Element, Length, Padding, Rectangle, Task};
use quickagent_iced_sdk::{
    cli::{StudioLaunchArgs, parse_launch_args},
    client::{KernelStudioClient, file_basename, normalize_posix_path},
    headless::{HeadlessStudioApp, run_headless_cli},
    numbered_editor::{INSET, LINE_HEIGHT, NumberedEditor, gutter_width, syntax_format, syntax_settings},
    theme::{
        Palette, StudioTone, badge, bold_font, bordered_card, divider_h, divider_v, flat_surface,
        mono_font, pill_button, primary_button, semibold_font, studio_editor_style,
        studio_input_style, studio_scroll, ui_font,
    },
};
use serde_json::{Value, json};
use std::cell::Cell;

const PRESETS: &[&str] = &["demo", "explain", "ddl", "connect", "dark"];

#[derive(Debug, Clone)]
struct DbConnectionItem {
    id: String,
    name: String,
    driver: String,
    env: String,
    read_only: bool,
    sqlite_path: Option<String>,
    host_hint: String,
}

#[derive(Debug, Clone)]
struct DbColumnInfo {
    name: String,
    col_type: String,
    pk: bool,
    nullable: bool,
}

#[derive(Debug, Clone)]
struct DbTableItem {
    name: String,
    kind: String,
    row_hint: Option<u64>,
    columns: Vec<DbColumnInfo>,
    ddl: String,
}

#[derive(Debug, Clone)]
struct SchemaTablesPayload {
    schemas: Vec<String>,
    active_schema: String,
    tables: Vec<DbTableItem>,
}

#[derive(Debug, Clone)]
struct TableDetailPayload {
    table_name: String,
    columns: Vec<DbColumnInfo>,
    ddl: String,
}

#[derive(Debug, Clone, Default)]
struct QueryResultGrid {
    columns: Vec<String>,
    rows: Vec<Vec<String>>,
    elapsed_ms: u64,
    total_rows: usize,
    truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BottomTab {
    Data,
    Explain,
    Ddl,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum FocusSelection {
    None,
    Column(usize),
    Row(usize),
    Cell(usize, usize),
}

#[derive(Debug, Clone)]
struct NewConnDraft {
    name: String,
    driver: String, // "sqlite" | "mysql" | "postgres"
    env: String,    // "dev" | "staging" | "prod"
    read_only: bool,
    host: String,
    port: String,
    database: String,
    username: String,
    password: String,
    file_path: String,
}

impl Default for NewConnDraft {
    fn default() -> Self {
        Self {
            name: String::new(),
            driver: "postgres".into(),
            env: "dev".into(),
            read_only: true,
            host: "127.0.0.1".into(),
            port: "5432".into(),
            database: String::new(),
            username: String::new(),
            password: String::new(),
            file_path: String::new(),
        }
    }
}

#[derive(Debug, Clone)]
enum Message {
    SqlEditorAction(text_editor::Action),
    SelectConnection(usize),
    SelectSchema(String),
    SelectTable(usize),
    TableFilterChanged(String),
    RunQuery,
    RunWriteExecute,
    ConfirmProdWrite,
    CancelProdWrite,
    RunExplain,
    ExportXlsx,
    SetBottomTab(BottomTab),
    FocusColumn(usize),
    FocusRow(usize),
    FocusCell(usize, usize),
    PrevPage,
    NextPage,
    CycleTheme,
    RefreshConnections,
    SyncSelectionToAgent,
    ToggleNewConnPanel,
    NewConnDriver(String),
    NewConnEnv(String),
    NewConnReadOnlyToggle,
    NewConnName(String),
    NewConnHost(String),
    NewConnPort(String),
    NewConnDatabase(String),
    NewConnUser(String),
    NewConnPassword(String),
    NewConnFilePath(String),
    TestNewConnection,
    SaveNewConnection,
    ConnectionsLoaded(Result<Vec<DbConnectionItem>, String>),
    SchemaTablesLoaded(Result<SchemaTablesPayload, String>),
    TableDetailLoaded(Result<TableDetailPayload, String>),
    QueryFinished(Result<QueryResultGrid, String>),
    WriteFinished(Result<String, String>),
    ExplainFinished(Result<String, String>),
    ExportFinished(Result<String, String>),
    ConnectionActionFinished(Result<String, String>, bool),
    PollStudioActions,
    StudioActionsLoaded(u64, Vec<Value>),
}

struct DbStudio {
    tone: StudioTone,
    kernel: Option<KernelStudioClient>,
    connections: Vec<DbConnectionItem>,
    active_conn: usize,
    schemas: Vec<String>,
    active_schema: String,
    tables: Vec<DbTableItem>,
    table_filter: String,
    active_table: usize,
    sql_editor: text_editor::Content,
    sql_text: String,
    sql_viewport: Cell<Option<Rectangle>>,
    bottom_tab: BottomTab,
    grid: QueryResultGrid,
    explain_text: String,
    selection: FocusSelection,
    page_offset: usize,
    page_size: usize,
    new_conn_open: bool,
    new_conn: NewConnDraft,
    pending_prod_write_sql: Option<String>,
    last_action_seq: u64,
    pending_focus_action: Option<Value>,
    busy: bool,
    status_notice: String,
    status_is_error: bool,
}

impl DbStudio {
    fn from_args(args: &StudioLaunchArgs) -> (Self, Task<Message>) {
        let kernel = args.kernel_url.as_ref().and_then(|url| {
            KernelStudioClient::new(
                url.clone(),
                args.plugin_id.clone(),
                args.workspace.clone(),
                args.auth_token.clone(),
            )
            .ok()
        });

        let mut app = Self::demo_state(args.theme, kernel.clone());
        if let Some(ref state) = args.state {
            let _ = app.apply_preset(state);
            return (app, Task::none());
        }

        if let Some(ref file) = args.file {
            let norm = normalize_posix_path(file);
            app.connections.insert(
                0,
                DbConnectionItem {
                    id: format!("sqlite:{norm}"),
                    name: file_basename(&norm),
                    driver: "sqlite".into(),
                    env: "local".into(),
                    read_only: false,
                    sqlite_path: Some(norm.clone()),
                    host_hint: norm,
                },
            );
            app.active_conn = 0;
        }

        let boot_task = if kernel.is_some() {
            app.status_notice = "正在通过内核连接 db-server…".into();
            if args.file.is_some() {
                app.load_schema_tables_task(None)
            } else {
                app.load_connections_task()
            }
        } else {
            Task::none()
        };
        (app, boot_task)
    }

    fn demo_state(tone: StudioTone, kernel: Option<KernelStudioClient>) -> Self {
        let connections = vec![
            DbConnectionItem {
                id: "ws-sqlite".into(),
                name: "quickagent_state.db".into(),
                driver: "sqlite".into(),
                env: "dev".into(),
                read_only: false,
                sqlite_path: Some(".codex-workspace-mcp/codex_state.db".into()),
                host_hint: ".codex-workspace-mcp/codex_state.db".into(),
            },
            DbConnectionItem {
                id: "pg-analytics".into(),
                name: "analytics_ro".into(),
                driver: "postgres".into(),
                env: "prod".into(),
                read_only: true,
                sqlite_path: None,
                host_hint: "10.0.12.88:5432/analytics".into(),
            },
        ];
        let tables = vec![
            DbTableItem {
                name: "agent_tasks".into(),
                kind: "table".into(),
                row_hint: Some(128),
                columns: vec![
                    DbColumnInfo { name: "id".into(), col_type: "TEXT".into(), pk: true, nullable: false },
                    DbColumnInfo { name: "workspace".into(), col_type: "TEXT".into(), pk: false, nullable: false },
                    DbColumnInfo { name: "status".into(), col_type: "TEXT".into(), pk: false, nullable: false },
                    DbColumnInfo { name: "model".into(), col_type: "TEXT".into(), pk: false, nullable: true },
                    DbColumnInfo { name: "tokens_used".into(), col_type: "INTEGER".into(), pk: false, nullable: false },
                    DbColumnInfo { name: "updated_at".into(), col_type: "TEXT".into(), pk: false, nullable: false },
                ],
                ddl: "CREATE TABLE agent_tasks (\n  id TEXT PRIMARY KEY,\n  workspace TEXT NOT NULL,\n  status TEXT NOT NULL,\n  model TEXT,\n  tokens_used INTEGER DEFAULT 0,\n  updated_at TEXT NOT NULL\n);".into(),
            },
            DbTableItem {
                name: "skill_packages".into(),
                kind: "table".into(),
                row_hint: Some(9),
                columns: vec![
                    DbColumnInfo { name: "id".into(), col_type: "TEXT".into(), pk: true, nullable: false },
                    DbColumnInfo { name: "renderer".into(), col_type: "TEXT".into(), pk: false, nullable: false },
                    DbColumnInfo { name: "enabled".into(), col_type: "INTEGER".into(), pk: false, nullable: false },
                ],
                ddl: "CREATE TABLE skill_packages (\n  id TEXT PRIMARY KEY,\n  renderer TEXT NOT NULL,\n  enabled INTEGER NOT NULL\n);".into(),
            },
            DbTableItem {
                name: "tool_events".into(),
                kind: "table".into(),
                row_hint: Some(2450),
                columns: vec![
                    DbColumnInfo { name: "seq".into(), col_type: "INTEGER".into(), pk: true, nullable: false },
                    DbColumnInfo { name: "task_id".into(), col_type: "TEXT".into(), pk: false, nullable: false },
                    DbColumnInfo { name: "tool_name".into(), col_type: "TEXT".into(), pk: false, nullable: false },
                ],
                ddl: "CREATE TABLE tool_events (\n  seq INTEGER PRIMARY KEY,\n  task_id TEXT NOT NULL,\n  tool_name TEXT NOT NULL\n);".into(),
            },
        ];

        let initial_sql = "SELECT id, workspace, status, model, tokens_used, updated_at\nFROM agent_tasks\nORDER BY updated_at DESC\nLIMIT 50;".to_owned();
        let grid = QueryResultGrid {
            columns: vec![
                "id".into(),
                "workspace".into(),
                "status".into(),
                "model".into(),
                "tokens_used".into(),
                "updated_at".into(),
            ],
            rows: vec![
                vec!["task_891".into(), "codex-workspace-mcp".into(), "completed".into(), "claude-sonnet-4".into(), "18420".into(), "2026-12-02 10:42".into()],
                vec!["task_890".into(), "quickagent-iced-studios".into(), "running".into(), "gpt-5".into(), "9210".into(), "2026-12-02 10:38".into()],
                vec!["task_889".into(), "codex-workspace-mcp".into(), "completed".into(), "gemini-2.5-pro".into(), "31040".into(), "2026-12-02 10:15".into()],
                vec!["task_888".into(), "rag-go".into(), "completed".into(), "claude-sonnet-4".into(), "12580".into(), "2026-12-02 09:51".into()],
                vec!["task_887".into(), "codex-workspace-mcp".into(), "paused".into(), "gpt-5".into(), "6410".into(), "2026-12-02 09:20".into()],
                vec!["task_886".into(), "doc-plugins".into(), "completed".into(), "gemini-2.5-pro".into(), "22190".into(), "2026-12-02 08:47".into()],
            ],
            elapsed_ms: 4,
            total_rows: 128,
            truncated: false,
        };
        let explain_text = "QUERY PLAN (SQLite EXPLAIN QUERY PLAN)\n`-- SCAN agent_tasks\n`-- USE TEMP B-TREE FOR ORDER BY\n\n建议：为 agent_tasks(updated_at DESC) 建立索引可消除临时 B-Tree 排序。".to_owned();

        Self {
            tone,
            kernel,
            connections,
            active_conn: 0,
            schemas: vec!["main".into()],
            active_schema: "main".into(),
            tables,
            table_filter: String::new(),
            active_table: 0,
            sql_editor: text_editor::Content::with_text(&initial_sql),
            sql_text: initial_sql,
            sql_viewport: Cell::new(None),
            bottom_tab: BottomTab::Data,
            grid,
            explain_text,
            selection: FocusSelection::Column(2),
            page_offset: 0,
            page_size: 50,
            new_conn_open: false,
            new_conn: NewConnDraft::default(),
            pending_prod_write_sql: None,
            last_action_seq: 0,
            pending_focus_action: None,
            busy: false,
            status_notice: "DB Studio 就绪（Ctrl/Cmd+Enter 执行查询 · 点击表头/行/单元格可高亮并同步 AI）".into(),
            status_is_error: false,
        }
    }

    fn active_target_json(&self) -> Value {
        if let Some(conn) = self.connections.get(self.active_conn) {
            if let Some(ref sp) = conn.sqlite_path {
                return json!({ "sqlite_path": sp });
            }
            return json!({ "connection_id": conn.id });
        }
        json!({})
    }

    fn active_target_query(&self) -> Vec<(&'static str, String)> {
        if let Some(conn) = self.connections.get(self.active_conn) {
            if let Some(ref sp) = conn.sqlite_path {
                return vec![("sqlite_path", sp.clone())];
            }
            return vec![("connection_id", conn.id.clone())];
        }
        Vec::new()
    }

    fn load_connections_task(&self) -> Task<Message> {
        let Some(client) = self.kernel.clone() else {
            return Task::none();
        };
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || -> Result<Vec<DbConnectionItem>, String> {
                    let val = client
                        .local_get_json("api/connections", &[])
                        .map_err(|e| format!("{e:#}"))?;
                    Ok(parse_connections_response(&val))
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
            },
            Message::ConnectionsLoaded,
        )
    }

    fn load_schema_tables_task(&self, preferred_schema: Option<String>) -> Task<Message> {
        let Some(client) = self.kernel.clone() else {
            return Task::none();
        };
        let target = self.active_target_query();
        if target.is_empty() {
            return Task::none();
        }
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || -> Result<SchemaTablesPayload, String> {
                    let schema_val = client
                        .local_get_json("api/schema", &target)
                        .map_err(|e| format!("{e:#}"))?;
                    let schemas: Vec<String> = schema_val["schemas"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .filter_map(|v| v.as_str().map(str::to_owned))
                                .collect()
                        })
                        .unwrap_or_default();
                    let active_schema = preferred_schema
                        .filter(|s| schemas.is_empty() || schemas.contains(s))
                        .or_else(|| schema_val["default_schema"].as_str().map(str::to_owned))
                        .or_else(|| schemas.first().cloned())
                        .unwrap_or_else(|| "main".into());

                    // Step 2: fetch tables in active schema
                    let mut q = target.clone();
                    q.push(("schema", active_schema.clone()));
                    q.push(("offset", "0".into()));
                    q.push(("limit", "500".into()));
                    let tables_val = client
                        .local_get_json("api/schema", &q)
                        .map_err(|e| format!("{e:#}"))?;
                    let tables = parse_tables_response(&tables_val);
                    Ok(SchemaTablesPayload {
                        schemas: if schemas.is_empty() {
                            vec![active_schema.clone()]
                        } else {
                            schemas
                        },
                        active_schema,
                        tables,
                    })
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
            },
            Message::SchemaTablesLoaded,
        )
    }

    fn load_table_detail_task(&self, table_name: String) -> Task<Message> {
        let Some(client) = self.kernel.clone() else {
            return Task::none();
        };
        let mut q = self.active_target_query();
        if q.is_empty() {
            return Task::none();
        }
        q.push(("schema", self.active_schema.clone()));
        q.push(("table", table_name.clone()));
        q.push(("include_ddl", "true".into()));
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || -> Result<TableDetailPayload, String> {
                    let val = client
                        .local_get_json("api/schema", &q)
                        .map_err(|e| format!("{e:#}"))?;
                    Ok(parse_table_detail_response(&table_name, &val))
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
            },
            Message::TableDetailLoaded,
        )
    }

    fn run_query_task(&mut self) -> Task<Message> {
        let sql = self.sql_text.trim().to_owned();
        if sql.is_empty() {
            return Task::none();
        }
        let Some(client) = self.kernel.clone() else {
            self.bottom_tab = BottomTab::Data;
            self.status_notice = format!("演示执行完成（{} 行 · {}ms）", self.grid.rows.len(), self.grid.elapsed_ms);
            self.status_is_error = false;
            return Task::none();
        };
        self.busy = true;
        self.bottom_tab = BottomTab::Data;
        let mut body = self.active_target_json();
        body["sql"] = json!(sql);
        body["limit"] = json!(self.page_size);
        body["offset"] = json!(self.page_offset);
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || -> Result<QueryResultGrid, String> {
                    let val = client
                        .local_post_json("api/query", body)
                        .map_err(|e| format!("{e:#}"))?;
                    Ok(parse_query_grid_response(&val))
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
            },
            Message::QueryFinished,
        )
    }

    fn run_write_execute_task(&mut self, sql: String, confirm_prod: bool) -> Task<Message> {
        let Some(conn) = self.connections.get(self.active_conn) else {
            return Task::none();
        };
        if conn.read_only {
            self.status_notice = format!("连接「{}」为只读模式，禁止执行写入 SQL", conn.name);
            self.status_is_error = true;
            return Task::none();
        }
        if conn.env == "prod" && !confirm_prod {
            self.pending_prod_write_sql = Some(sql);
            self.status_notice = "检测到生产环境写入 SQL，请在上方确认后再执行".into();
            self.status_is_error = true;
            return Task::none();
        }
        self.pending_prod_write_sql = None;
        let Some(client) = self.kernel.clone() else {
            self.status_notice = "演示模式：连接 QuickAgent 内核后可执行写入 SQL".into();
            self.status_is_error = false;
            return Task::none();
        };
        self.busy = true;
        let mut body = self.active_target_json();
        body["sql"] = json!(sql);
        if confirm_prod {
            body["confirm_prod"] = json!(true);
        }
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || -> Result<String, String> {
                    let val = client
                        .local_post_json("api/execute", body)
                        .map_err(|e| format!("{e:#}"))?;
                    let affected = val["rows_affected"]
                        .as_u64()
                        .or_else(|| val["affected_rows"].as_u64())
                        .unwrap_or(0);
                    Ok(format!("写入执行成功 · 影响 {affected} 行"))
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
            },
            Message::WriteFinished,
        )
    }

    fn run_explain_task(&mut self) -> Task<Message> {
        let sql = self.sql_text.trim().to_owned();
        if sql.is_empty() {
            return Task::none();
        }
        let Some(client) = self.kernel.clone() else {
            self.bottom_tab = BottomTab::Explain;
            self.status_notice = "已切换至 Explain 执行计划（演示）".into();
            return Task::none();
        };
        self.busy = true;
        self.bottom_tab = BottomTab::Explain;
        let mut body = self.active_target_json();
        body["sql"] = json!(sql);
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || -> Result<String, String> {
                    let val = client
                        .local_post_json("api/explain", body)
                        .map_err(|e| format!("{e:#}"))?;
                    Ok(serde_json::to_string_pretty(&val).unwrap_or_default())
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
            },
            Message::ExplainFinished,
        )
    }

    fn export_xlsx_task(&mut self) -> Task<Message> {
        let sql = self.sql_text.trim().to_owned();
        let Some(client) = self.kernel.clone() else {
            self.status_notice = "演示模式：连接 QuickAgent 内核后可直接导出 .xlsx 至工作区".into();
            return Task::none();
        };
        let table_hint = self
            .tables
            .get(self.active_table)
            .map(|t| t.name.clone())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "query-result".into());
        let output_path = format!("{table_hint}-export.xlsx");
        self.busy = true;
        let mut body = self.active_target_json();
        body["sql"] = json!(sql);
        body["output_path"] = json!(output_path);
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || -> Result<String, String> {
                    let val = client
                        .local_post_json("api/xlsx/export", body)
                        .map_err(|e| format!("{e:#}"))?;
                    Ok(format!(
                        "已导出 {} 行 → {}",
                        val["rows"].as_u64().or_else(|| val["row_count"].as_u64()).unwrap_or(0),
                        val["output_path"]
                            .as_str()
                            .or_else(|| val["path"].as_str())
                            .unwrap_or(&output_path)
                    ))
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
            },
            Message::ExportFinished,
        )
    }

    fn build_new_conn_payload(&self) -> Result<Value, String> {
        let d = &self.new_conn;
        let name = d.name.trim();
        if name.is_empty() {
            return Err("请填写连接名称".into());
        }
        if d.driver == "sqlite" {
            let fp = d.file_path.trim();
            if fp.is_empty() {
                return Err("请填写 SQLite 文件路径".into());
            }
            return Ok(json!({
                "name": name,
                "driver": "sqlite",
                "env": d.env,
                "read_only": d.read_only,
                "file_path": normalize_posix_path(fp),
            }));
        }
        let port: u16 = d
            .port
            .trim()
            .parse()
            .map_err(|_| "端口必须是 1-65535 整数".to_owned())?;
        Ok(json!({
            "name": name,
            "driver": d.driver,
            "env": d.env,
            "read_only": d.read_only,
            "host": d.host.trim(),
            "port": port,
            "database": d.database.trim(),
            "username": d.username.trim(),
            "password": d.password,
        }))
    }

    fn run_connection_action(&mut self, save: bool) -> Task<Message> {
        let payload = match self.build_new_conn_payload() {
            Ok(v) => v,
            Err(err) => {
                self.status_notice = err;
                self.status_is_error = true;
                return Task::none();
            }
        };
        let Some(client) = self.kernel.clone() else {
            self.status_notice = if save {
                "演示模式：已校验连接参数（连接内核后可真实保存到 db-server）".into()
            } else {
                "演示模式：连接参数格式有效".into()
            };
            self.status_is_error = false;
            return Task::none();
        };
        self.busy = true;
        let endpoint = if save { "api/connections" } else { "api/connections/test" };
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || -> Result<String, String> {
                    let val = client
                        .local_post_json(endpoint, payload)
                        .map_err(|e| format!("{e:#}"))?;
                    if save {
                        let cname = val["name"].as_str().unwrap_or("新连接");
                        Ok(format!("已保存数据库连接：{cname}"))
                    } else {
                        Ok(format!(
                            "连接测试通过（{}）",
                            val["server_version"]
                                .as_str()
                                .or_else(|| val["message"].as_str())
                                .unwrap_or("OK")
                        ))
                    }
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
            },
            move |res| Message::ConnectionActionFinished(res, save),
        )
    }

    fn sync_selection_to_agent(&mut self) {
        let sel_desc = match self.selection {
            FocusSelection::None => "未选中特定区域".into(),
            FocusSelection::Column(c) => format!(
                "选中整列：`{}`",
                self.grid.columns.get(c).map(String::as_str).unwrap_or("?")
            ),
            FocusSelection::Row(r) => format!("选中第 {} 行", self.page_offset + r + 1),
            FocusSelection::Cell(r, c) => format!(
                "选中单元格 (R{}, `{}` = `{}`)",
                self.page_offset + r + 1,
                self.grid.columns.get(c).map(String::as_str).unwrap_or("?"),
                self.grid
                    .rows
                    .get(r)
                    .and_then(|row| row.get(c))
                    .map(String::as_str)
                    .unwrap_or("")
            ),
        };
        if let Some(ref client) = self.kernel {
            let conn = self.connections.get(self.active_conn);
            let conn_name = conn.map(|c| c.name.as_str()).unwrap_or("db");
            let tbl_name = self
                .tables
                .get(self.active_table)
                .map(|t| t.name.as_str())
                .unwrap_or("");
            let prompt = format!(
                "当前数据库 Studio 连接：`{conn_name}`（schema `{}`，表 `{tbl_name}`），{sel_desc}\n当前 SQL：\n```sql\n{}\n```",
                self.active_schema, self.sql_text
            );
            let _ = client.report_studio_context("DB Studio", &sel_desc, &prompt);
            self.status_notice = format!("已同步选区至主 Agent · {sel_desc}");
        } else {
            self.status_notice = format!("当前焦点：{sel_desc}（离线演示）");
        }
        self.status_is_error = false;
    }

    fn update_inner(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::SqlEditorAction(action) => {
                let is_edit = action.is_edit();
                self.sql_editor.perform(action);
                if is_edit {
                    self.sql_text = self.sql_editor.text();
                }
                Task::none()
            }
            Message::SelectConnection(idx) => {
                if idx < self.connections.len() {
                    self.active_conn = idx;
                    self.active_table = 0;
                    self.pending_prod_write_sql = None;
                    self.status_notice = format!("已切换连接：{}", self.connections[idx].name);
                    self.status_is_error = false;
                    return self.load_schema_tables_task(None);
                }
                Task::none()
            }
            Message::SelectSchema(schema) => {
                self.active_schema = schema.clone();
                self.active_table = 0;
                self.status_notice = format!("正在加载 schema `{schema}` 的数据表…");
                self.load_schema_tables_task(Some(schema))
            }
            Message::SelectTable(idx) => {
                if let Some(table) = self.tables.get(idx).cloned() {
                    self.active_table = idx;
                    self.page_offset = 0;
                    let qualified = if !self.active_schema.is_empty() && self.active_schema != "main" {
                        format!("{}.{}", self.active_schema, table.name)
                    } else {
                        table.name.clone()
                    };
                    let sql = format!("SELECT * FROM {qualified}\nLIMIT {};", self.page_size);
                    self.sql_editor = text_editor::Content::with_text(&sql);
                    self.sql_text = sql;
                    self.status_notice = format!("已选中表 `{}`", table.name);
                    self.status_is_error = false;
                    if self.kernel.is_some() {
                        return Task::batch([
                            self.load_table_detail_task(table.name),
                            self.run_query_task(),
                        ]);
                    }
                }
                Task::none()
            }
            Message::TableFilterChanged(q) => {
                self.table_filter = q;
                Task::none()
            }
            Message::RunQuery => {
                let sql = self.sql_text.trim().to_owned();
                if is_write_sql(&sql) {
                    return self.run_write_execute_task(sql, false);
                }
                self.run_query_task()
            }
            Message::RunWriteExecute => {
                let sql = self.sql_text.trim().to_owned();
                if sql.is_empty() {
                    return Task::none();
                }
                self.run_write_execute_task(sql, false)
            }
            Message::ConfirmProdWrite => {
                if let Some(sql) = self.pending_prod_write_sql.take() {
                    return self.run_write_execute_task(sql, true);
                }
                Task::none()
            }
            Message::CancelProdWrite => {
                self.pending_prod_write_sql = None;
                self.status_notice = "已取消生产环境写入".into();
                self.status_is_error = false;
                Task::none()
            }
            Message::RunExplain => self.run_explain_task(),
            Message::ExportXlsx => self.export_xlsx_task(),
            Message::SetBottomTab(tab) => {
                self.bottom_tab = tab;
                Task::none()
            }
            Message::FocusColumn(col) => {
                self.selection = FocusSelection::Column(col);
                self.sync_selection_to_agent();
                Task::none()
            }
            Message::FocusRow(r) => {
                self.selection = FocusSelection::Row(r);
                self.sync_selection_to_agent();
                Task::none()
            }
            Message::FocusCell(r, c) => {
                self.selection = FocusSelection::Cell(r, c);
                self.sync_selection_to_agent();
                Task::none()
            }
            Message::PrevPage => {
                self.page_offset = self.page_offset.saturating_sub(self.page_size);
                self.run_query_task()
            }
            Message::NextPage => {
                self.page_offset += self.page_size;
                self.run_query_task()
            }
            Message::CycleTheme => {
                self.tone = self.tone.next();
                Task::none()
            }
            Message::RefreshConnections => self.load_connections_task(),
            Message::SyncSelectionToAgent => {
                self.sync_selection_to_agent();
                Task::none()
            }
            Message::ToggleNewConnPanel => {
                self.new_conn_open = !self.new_conn_open;
                Task::none()
            }
            Message::NewConnDriver(drv) => {
                self.new_conn.driver = drv.clone();
                if drv == "mysql" && self.new_conn.port == "5432" {
                    self.new_conn.port = "3306".into();
                } else if drv == "postgres" && self.new_conn.port == "3306" {
                    self.new_conn.port = "5432".into();
                }
                Task::none()
            }
            Message::NewConnEnv(env) => {
                self.new_conn.env = env;
                Task::none()
            }
            Message::NewConnReadOnlyToggle => {
                self.new_conn.read_only = !self.new_conn.read_only;
                Task::none()
            }
            Message::NewConnName(v) => {
                self.new_conn.name = v;
                Task::none()
            }
            Message::NewConnHost(v) => {
                self.new_conn.host = v;
                Task::none()
            }
            Message::NewConnPort(v) => {
                self.new_conn.port = v;
                Task::none()
            }
            Message::NewConnDatabase(v) => {
                self.new_conn.database = v;
                Task::none()
            }
            Message::NewConnUser(v) => {
                self.new_conn.username = v;
                Task::none()
            }
            Message::NewConnPassword(v) => {
                self.new_conn.password = v;
                Task::none()
            }
            Message::NewConnFilePath(v) => {
                self.new_conn.file_path = v;
                Task::none()
            }
            Message::TestNewConnection => self.run_connection_action(false),
            Message::SaveNewConnection => self.run_connection_action(true),
            Message::ConnectionsLoaded(res) => {
                match res {
                    Ok(list) if !list.is_empty() => {
                        self.connections = list;
                        self.active_conn = 0;
                        self.status_notice =
                            format!("已从 db-server 加载 {} 个数据库连接", self.connections.len());
                        self.status_is_error = false;
                        return self.load_schema_tables_task(None);
                    }
                    Ok(_) => {
                        self.status_notice = "未发现已保存连接或工作区 SQLite 文件（可点「+ 连接」新建）".into();
                    }
                    Err(err) => {
                        self.status_notice = format!("连接 db-server 失败：{err}");
                        self.status_is_error = true;
                    }
                }
                Task::none()
            }
            Message::SchemaTablesLoaded(res) => {
                match res {
                    Ok(payload) => {
                        self.schemas = payload.schemas;
                        self.active_schema = payload.active_schema;
                        self.tables = payload.tables;
                        self.active_table = 0;
                        self.status_notice = format!(
                            "schema `{}` 已加载 {} 张表",
                            self.active_schema,
                            self.tables.len()
                        );
                        self.status_is_error = false;
                        if let Some(first) = self.tables.first().cloned() {
                            return self.load_table_detail_task(first.name);
                        }
                    }
                    Err(err) => {
                        self.status_notice = format!("加载表结构失败：{err}");
                        self.status_is_error = true;
                    }
                }
                Task::none()
            }
            Message::TableDetailLoaded(res) => {
                if let Ok(detail) = res
                    && let Some(tbl) = self.tables.iter_mut().find(|t| t.name == detail.table_name)
                {
                    tbl.columns = detail.columns;
                    tbl.ddl = detail.ddl;
                }
                Task::none()
            }
            Message::QueryFinished(res) => {
                self.busy = false;
                match res {
                    Ok(grid) => {
                        self.status_notice =
                            format!("查询成功 · {} 行 · {}ms", grid.rows.len(), grid.elapsed_ms);
                        self.status_is_error = false;
                        self.grid = grid;
                        self.selection = FocusSelection::None;
                        if let Some(pending) = self.pending_focus_action.take() {
                            self.apply_focus_to_grid(&pending);
                        }
                    }
                    Err(err) => {
                        self.status_notice = format!("查询失败：{err}");
                        self.status_is_error = true;
                    }
                }
                Task::none()
            }
            Message::WriteFinished(res) => {
                self.busy = false;
                match res {
                    Ok(msg) => {
                        self.status_notice = msg;
                        self.status_is_error = false;
                    }
                    Err(err) => {
                        self.status_notice = format!("写入失败：{err}");
                        self.status_is_error = true;
                    }
                }
                Task::none()
            }
            Message::ExplainFinished(res) => {
                self.busy = false;
                match res {
                    Ok(plan) => {
                        self.explain_text = plan;
                        self.status_notice = "执行计划已更新".into();
                        self.status_is_error = false;
                    }
                    Err(err) => {
                        self.status_notice = format!("Explain 失败：{err}");
                        self.status_is_error = true;
                    }
                }
                Task::none()
            }
            Message::ExportFinished(res) => {
                self.busy = false;
                match res {
                    Ok(msg) => {
                        self.status_notice = msg;
                        self.status_is_error = false;
                    }
                    Err(err) => {
                        self.status_notice = format!("导出失败：{err}");
                        self.status_is_error = true;
                    }
                }
                Task::none()
            }
            Message::ConnectionActionFinished(res, saved) => {
                self.busy = false;
                match res {
                    Ok(msg) => {
                        self.status_notice = msg;
                        self.status_is_error = false;
                        if saved {
                            self.new_conn_open = false;
                            return self.load_connections_task();
                        }
                    }
                    Err(err) => {
                        self.status_notice = err;
                        self.status_is_error = true;
                    }
                }
                Task::none()
            }
            Message::PollStudioActions => {
                let Some(client) = self.kernel.clone() else {
                    return Task::none();
                };
                let after_seq = self.last_action_seq;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            fetch_studio_actions(&client, after_seq)
                        })
                        .await
                        .unwrap_or((after_seq, Vec::new()))
                    },
                    |(latest, actions)| Message::StudioActionsLoaded(latest, actions),
                )
            }
            Message::StudioActionsLoaded(latest, actions) => {
                if latest > self.last_action_seq {
                    self.last_action_seq = latest;
                }
                let mut tasks = Vec::new();
                for act in actions {
                    if let Some(kind) = act["action"].as_str() {
                        tasks.push(self.apply_studio_action(kind, &act["params"]));
                    }
                }
                Task::batch(tasks)
            }
        }
    }

    fn subscription(&self) -> iced::Subscription<Message> {
        if self.kernel.is_some() {
            iced::time::every(std::time::Duration::from_millis(800))
                .map(|_| Message::PollStudioActions)
        } else {
            iced::Subscription::none()
        }
    }

    fn apply_studio_action(&mut self, action: &str, params: &Value) -> Task<Message> {
        match action {
            "focus_view" => {
                // 1. Switch connection if requested
                if let Some(conn_id) = params["connection_id"].as_str().filter(|s| !s.is_empty())
                    && let Some(idx) = self.connections.iter().position(|c| c.id == conn_id)
                {
                    self.active_conn = idx;
                } else if let Some(sp) = params["sqlite_path"].as_str().filter(|s| !s.is_empty()) {
                    let norm = normalize_posix_path(sp);
                    if let Some(idx) = self
                        .connections
                        .iter()
                        .position(|c| c.sqlite_path.as_deref() == Some(norm.as_str()))
                    {
                        self.active_conn = idx;
                    }
                }
                if let Some(off) = params["offset"].as_u64() {
                    self.page_offset = off as usize;
                }
                // 2. Switch table (loading the full table with all columns preserved)
                if let Some(raw_table) = params["table"].as_str().filter(|s| !s.trim().is_empty()) {
                    let clean_table = raw_table
                        .rsplit('.')
                        .next()
                        .unwrap_or(raw_table)
                        .trim();
                    if let Some(idx) = self
                        .tables
                        .iter()
                        .position(|t| t.name.eq_ignore_ascii_case(clean_table))
                    {
                        let changed = idx != self.active_table;
                        self.active_table = idx;
                        if changed && self.kernel.is_some() {
                            self.pending_focus_action = Some(params.clone());
                            let qualified = if !self.active_schema.is_empty()
                                && self.active_schema != "main"
                            {
                                format!("{}.{}", self.active_schema, self.tables[idx].name)
                            } else {
                                self.tables[idx].name.clone()
                            };
                            let sql = format!("SELECT * FROM {qualified}\nLIMIT {};", self.page_size);
                            self.sql_editor = text_editor::Content::with_text(&sql);
                            self.sql_text = sql;
                            self.status_notice = format!("AI 正在打开完整表 `{}` 并定位焦点…", self.tables[idx].name);
                            self.status_is_error = false;
                            return Task::batch([
                                self.load_table_detail_task(self.tables[idx].name.clone()),
                                self.run_query_task(),
                            ]);
                        }
                    }
                }
                self.apply_focus_to_grid(params);
                Task::none()
            }
            "show_query" => {
                if let Some(sql) = params["sql"].as_str().filter(|s| !s.trim().is_empty()) {
                    self.sql_editor = text_editor::Content::with_text(sql);
                    self.sql_text = sql.to_owned();
                }
                if params.get("result").is_some_and(Value::is_object) {
                    self.grid = parse_query_grid_response(&params["result"]);
                    self.selection = FocusSelection::None;
                    self.bottom_tab = BottomTab::Data;
                    self.status_notice =
                        format!("AI 查询结果已同步到视图（{} 行）", self.grid.rows.len());
                    self.status_is_error = false;
                }
                Task::none()
            }
            _ => Task::none(),
        }
    }

    fn apply_focus_to_grid(&mut self, params: &Value) {
        self.bottom_tab = BottomTab::Data;
        // Try find_column + find_value first (locate specific record in full table)
        if let Some(val) = params["find_value"].as_str().filter(|s| !s.is_empty()) {
            let col_filter = params["find_column"]
                .as_str()
                .and_then(|name| self.resolve_grid_column_index(name));
            let val_lower = val.to_ascii_lowercase();
            for (ridx, row) in self.grid.rows.iter().enumerate() {
                if let Some(cidx) = col_filter {
                    if row
                        .get(cidx)
                        .is_some_and(|cell| cell.to_ascii_lowercase().contains(&val_lower))
                    {
                        self.selection = FocusSelection::Cell(ridx, cidx);
                        self.status_notice = format!(
                            "AI 已定位到第 {} 行 · 列 `{}` = `{}`",
                            self.page_offset + ridx + 1,
                            self.grid.columns[cidx],
                            row[cidx]
                        );
                        self.status_is_error = false;
                        return;
                    }
                } else if let Some((cidx, cell)) = row
                    .iter()
                    .enumerate()
                    .find(|(_, c)| c.to_ascii_lowercase().contains(&val_lower))
                {
                    self.selection = FocusSelection::Cell(ridx, cidx);
                    self.status_notice = format!(
                        "AI 已定位到第 {} 行 · 列 `{}` = `{cell}`",
                        self.page_offset + ridx + 1,
                        self.grid.columns.get(cidx).map(String::as_str).unwrap_or("?")
                    );
                    self.status_is_error = false;
                    return;
                }
            }
        }

        let col_idx = params["column"]
            .as_str()
            .and_then(|c| self.resolve_grid_column_index(c))
            .or_else(|| {
                params["column"]
                    .as_u64()
                    .and_then(|n| n.checked_sub(1))
                    .map(|n| n as usize)
                    .filter(|&i| i < self.grid.columns.len())
            });
        let row_idx = params["row"]
            .as_u64()
            .and_then(|n| n.checked_sub(1))
            .map(|n| n as usize)
            .filter(|&i| i < self.grid.rows.len());

        match (row_idx, col_idx) {
            (Some(r), Some(c)) => {
                self.selection = FocusSelection::Cell(r, c);
                self.status_notice = format!(
                    "AI 已高亮单元格 (第 {} 行, 列 `{}`)",
                    self.page_offset + r + 1,
                    self.grid.columns[c]
                );
            }
            (None, Some(c)) => {
                self.selection = FocusSelection::Column(c);
                self.status_notice = format!("AI 已高亮整列：`{}`", self.grid.columns[c]);
            }
            (Some(r), None) => {
                self.selection = FocusSelection::Row(r);
                self.status_notice = format!("AI 已高亮第 {} 行", self.page_offset + r + 1);
            }
            (None, None) => {
                self.status_notice = "AI 已切换数据库焦点视图".into();
            }
        }
        self.status_is_error = false;
    }

    fn resolve_grid_column_index(&self, raw: &str) -> Option<usize> {
        let needle = raw.trim();
        if needle.is_empty() {
            return None;
        }
        if let Some(idx) = self
            .grid
            .columns
            .iter()
            .position(|c| c.eq_ignore_ascii_case(needle))
        {
            return Some(idx);
        }
        if let Ok(one_based) = needle.parse::<usize>()
            && one_based >= 1
            && one_based <= self.grid.columns.len()
        {
            return Some(one_based - 1);
        }
        None
    }

    fn view_inner(&self) -> Element<'_, Message> {
        let p = self.tone.palette();
        let active_conn = self.connections.get(self.active_conn);

        let mut header_left = row![
            badge("DB", p.brand_soft, p.brand_deep),
            text(active_conn.map(|c| c.name.as_str()).unwrap_or("数据库工作台"))
                .size(13.5)
                .font(bold_font())
                .shaping(text::Shaping::Advanced)
                .color(p.ink_1),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        if let Some(conn) = active_conn {
            header_left = header_left
                .push(badge(conn.driver.to_uppercase(), p.bg_subtle, p.ink_2))
                .push(badge(
                    conn.env.clone(),
                    if conn.env == "prod" { p.coral_soft } else { p.ochre_soft },
                    if conn.env == "prod" { p.coral } else { p.ochre },
                ));
            if conn.read_only {
                header_left = header_left.push(badge("只读", p.bg_subtle, p.ink_3));
            }
        }

        let toolbar = container(
            row![
                header_left,
                space::horizontal(),
                button(text("同步选区给 AI").size(11.5).shaping(text::Shaping::Advanced))
                    .padding([5, 10])
                    .style(pill_button(p.bg_subtle, p.bg_hover, p.ink_2, 7.0))
                    .on_press(Message::SyncSelectionToAgent),
                button(text("导出 .xlsx").size(11.5).shaping(text::Shaping::Advanced))
                    .padding([5, 10])
                    .style(pill_button(p.bg_subtle, p.bg_hover, p.ink_2, 7.0))
                    .on_press(Message::ExportXlsx),
                button(text("Explain").size(11.5).shaping(text::Shaping::Advanced))
                    .padding([5, 10])
                    .style(pill_button(p.bg_subtle, p.bg_hover, p.ink_2, 7.0))
                    .on_press(Message::RunExplain),
                button(text("执行写入").size(11.5).shaping(text::Shaping::Advanced))
                    .padding([5, 10])
                    .style(pill_button(p.ochre_soft, p.bg_hover, p.ochre, 7.0))
                    .on_press(Message::RunWriteExecute),
                button(text(format!("主题·{}", self.tone.label())).size(11.5).shaping(text::Shaping::Advanced))
                    .padding([5, 10])
                    .style(pill_button(p.bg_subtle, p.bg_hover, p.ink_2, 7.0))
                    .on_press(Message::CycleTheme),
                button(
                    text(if self.busy { "执行中…" } else { "执行查询" })
                        .size(11.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced),
                )
                .padding([5, 14])
                .style(primary_button(p))
                .on_press(Message::RunQuery),
            ]
            .spacing(7)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        )
        .padding(Padding::from([10, 16]))
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_panel, 0.0));

        let mut right_col = column![].width(Length::Fill).height(Length::Fill);
        if self.pending_prod_write_sql.is_some() {
            right_col = right_col
                .push(
                    container(
                        row![
                            badge("生产写入确认", p.coral_soft, p.coral),
                            text("当前连接属于 prod 环境，请二次确认后再执行写入 SQL。")
                                .size(11.5)
                                .shaping(text::Shaping::Advanced)
                                .color(p.ink_1),
                            space::horizontal(),
                            button(text("取消").size(11.0).shaping(text::Shaping::Advanced))
                                .padding([4, 10])
                                .style(pill_button(p.bg_card, p.bg_hover, p.ink_2, 6.0))
                                .on_press(Message::CancelProdWrite),
                            button(text("确认执行").size(11.0).font(semibold_font()).shaping(text::Shaping::Advanced))
                                .padding([4, 10])
                                .style(pill_button(p.coral, p.coral, Color::WHITE, 6.0))
                                .on_press(Message::ConfirmProdWrite),
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center)
                        .width(Length::Fill),
                    )
                    .padding(Padding::from([8, 14]))
                    .width(Length::Fill)
                    .style(move |_| flat_surface(p.coral_soft, 0.0)),
                )
                .push(divider_h(p));
        }

        right_col = right_col
            .push(self.view_sql_pane(p))
            .push(divider_h(p))
            .push(self.view_results_pane(p));

        let body = row![self.view_schema_sidebar(p), divider_v(p), right_col]
            .width(Length::Fill)
            .height(Length::Fill);

        let status_bar = container(
            row![
                text(self.status_notice.clone())
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(if self.status_is_error { p.coral } else { p.ink_2 }),
                space::horizontal(),
                text(format!(
                    "结果 {}/{} 行{} · 列 {} · 偏移 {}",
                    self.grid.rows.len(),
                    self.grid.total_rows,
                    if self.grid.truncated { "（已截断）" } else { "" },
                    self.grid.columns.len(),
                    self.page_offset
                ))
                .size(11.0)
                .font(mono_font())
                .color(p.ink_3),
            ]
            .align_y(Alignment::Center)
            .width(Length::Fill),
        )
        .padding(Padding::from([6, 16]))
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_panel, 0.0));

        container(
            column![toolbar, divider_h(p), body, divider_h(p), status_bar]
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| flat_surface(p.bg_canvas, 0.0))
        .into()
    }

    fn view_schema_sidebar(&self, p: Palette) -> Element<'_, Message> {
        let mut col = column![
            row![
                text("连接列表")
                    .size(12.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(p.ink_2),
                space::horizontal(),
                button(
                    text(if self.new_conn_open { "收起" } else { "+ 连接" })
                        .size(10.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced),
                )
                .padding([2, 7])
                .style(pill_button(
                    if self.new_conn_open { p.brand_soft } else { p.bg_subtle },
                    p.bg_hover,
                    if self.new_conn_open { p.brand_deep } else { p.ink_2 },
                    5.0,
                ))
                .on_press(Message::ToggleNewConnPanel),
                button(text("刷新").size(10.5).shaping(text::Shaping::Advanced))
                    .padding([2, 6])
                    .style(pill_button(p.bg_subtle, p.bg_hover, p.ink_2, 5.0))
                    .on_press(Message::RefreshConnections),
            ]
            .spacing(4)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        ]
        .spacing(5)
        .width(Length::Fill);

        if self.new_conn_open {
            col = col.push(self.view_new_connection_card(p));
        }

        for (i, conn) in self.connections.iter().enumerate() {
            let active = i == self.active_conn;
            col = col.push(
                button(
                    column![
                        row![
                            text(conn.name.clone())
                                .size(12.0)
                                .font(if active { semibold_font() } else { ui_font() })
                                .wrapping(text::Wrapping::None)
                                .color(if active { p.ink_1 } else { p.ink_2 }),
                            space::horizontal(),
                            text(conn.driver.clone())
                                .size(10.0)
                                .font(mono_font())
                                .color(if active { p.brand_deep } else { p.ink_3 }),
                        ]
                        .align_y(Alignment::Center)
                        .width(Length::Fill),
                        text(if conn.host_hint.is_empty() {
                            format!("{} · {}", conn.env, if conn.read_only { "只读" } else { "读写" })
                        } else {
                            conn.host_hint.clone()
                        })
                        .size(9.5)
                        .font(mono_font())
                        .wrapping(text::Wrapping::None)
                        .color(p.ink_3),
                    ]
                    .spacing(2)
                    .width(Length::Fill),
                )
                .width(Length::Fill)
                .padding([5, 8])
                .style(pill_button(
                    if active { p.brand_soft } else { Color::TRANSPARENT },
                    p.bg_hover,
                    p.ink_1,
                    7.0,
                ))
                .on_press(Message::SelectConnection(i)),
            );
        }

        if self.schemas.len() > 1 {
            col = col.push(container(divider_h(p)).padding(Padding::from([4, 0])));
            let mut srow = row![].spacing(4);
            for s in self.schemas.iter().take(4) {
                let active = s == &self.active_schema;
                srow = srow.push(
                    button(text(s.clone()).size(10.0).font(mono_font()))
                        .padding([2, 6])
                        .style(pill_button(
                            if active { p.brand_soft } else { p.bg_subtle },
                            p.bg_hover,
                            if active { p.brand_deep } else { p.ink_2 },
                            5.0,
                        ))
                        .on_press(Message::SelectSchema(s.clone())),
                );
            }
            col = col.push(srow);
        }

        col = col.push(container(divider_h(p)).padding(Padding::from([6, 0])));
        col = col.push(
            row![
                text(format!("数据表 ({})", self.tables.len()))
                    .size(12.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(p.ink_2),
                space::horizontal(),
                text(self.active_schema.clone())
                    .size(10.0)
                    .font(mono_font())
                    .color(p.ink_3),
            ]
            .align_y(Alignment::Center)
            .width(Length::Fill),
        );
        col = col.push(
            text_input("筛选表名…", &self.table_filter)
                .on_input(Message::TableFilterChanged)
                .padding([4, 8])
                .size(11.0)
                .style(studio_input_style(p)),
        );

        let filter_lower = self.table_filter.trim().to_ascii_lowercase();
        for (i, tbl) in self.tables.iter().enumerate() {
            if !filter_lower.is_empty() && !tbl.name.to_ascii_lowercase().contains(&filter_lower) {
                continue;
            }
            let active = i == self.active_table;
            let count_txt = tbl
                .row_hint
                .map(|n| n.to_string())
                .unwrap_or_else(|| tbl.kind.clone());
            col = col.push(
                button(
                    row![
                        text(tbl.name.clone())
                            .size(11.5)
                            .font(if active { semibold_font() } else { mono_font() })
                            .wrapping(text::Wrapping::None)
                            .color(if active { p.brand_deep } else { p.ink_2 }),
                        space::horizontal(),
                        text(count_txt)
                            .size(10.0)
                            .font(mono_font())
                            .color(p.ink_3),
                    ]
                    .align_y(Alignment::Center)
                    .width(Length::Fill),
                )
                .width(Length::Fill)
                .padding([5, 8])
                .style(pill_button(
                    if active { p.brand_soft } else { Color::TRANSPARENT },
                    p.bg_hover,
                    p.ink_1,
                    7.0,
                ))
                .on_press(Message::SelectTable(i)),
            );
        }

        if let Some(tbl) = self.tables.get(self.active_table)
            && !tbl.columns.is_empty()
        {
            col = col.push(container(divider_h(p)).padding(Padding::from([6, 0])));
            col = col.push(
                text(format!("字段 · {}", tbl.name))
                    .size(11.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(p.ink_2),
            );
            for field in &tbl.columns {
                col = col.push(
                    row![
                        text(if field.pk { "PK" } else if !field.nullable { "•" } else { "◦" })
                            .size(9.5)
                            .font(mono_font())
                            .color(if field.pk { p.ochre } else { p.ink_3 }),
                        text(field.name.clone())
                            .size(11.0)
                            .font(mono_font())
                            .color(p.ink_1),
                        space::horizontal(),
                        text(field.col_type.clone())
                            .size(9.5)
                            .font(mono_font())
                            .color(p.ink_3),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center)
                    .width(Length::Fill),
                );
            }
        }

        container(studio_scroll(col, p).height(Length::Fill))
            .width(Length::Fixed(272.0))
            .height(Length::Fill)
            .padding(Padding::from([12, 10]))
            .style(move |_| flat_surface(p.bg_panel, 0.0))
            .into()
    }

    fn view_new_connection_card(&self, p: Palette) -> Element<'_, Message> {
        let drv_btn = |drv: &'static str| {
            let active = self.new_conn.driver == drv;
            button(text(drv).size(10.0).font(mono_font()))
                .padding([3, 7])
                .style(pill_button(
                    if active { p.brand_soft } else { p.bg_subtle },
                    p.bg_hover,
                    if active { p.brand_deep } else { p.ink_2 },
                    5.0,
                ))
                .on_press(Message::NewConnDriver(drv.into()))
        };
        let env_btn = |env: &'static str| {
            let active = self.new_conn.env == env;
            button(text(env).size(10.0).font(mono_font()))
                .padding([3, 7])
                .style(pill_button(
                    if active { p.ochre_soft } else { p.bg_subtle },
                    p.bg_hover,
                    if active { p.ochre } else { p.ink_2 },
                    5.0,
                ))
                .on_press(Message::NewConnEnv(env.into()))
        };

        let mut form = column![
            row![drv_btn("postgres"), drv_btn("mysql"), drv_btn("sqlite")].spacing(4),
            text_input("连接名称（如 prod-ro）", &self.new_conn.name)
                .on_input(Message::NewConnName)
                .padding([4, 7])
                .size(11.0)
                .style(studio_input_style(p)),
        ]
        .spacing(5);

        if self.new_conn.driver == "sqlite" {
            form = form.push(
                text_input("SQLite 路径（如 data/app.db）", &self.new_conn.file_path)
                    .on_input(Message::NewConnFilePath)
                    .padding([4, 7])
                    .size(11.0)
                    .style(studio_input_style(p)),
            );
        } else {
            form = form
                .push(
                    row![
                        text_input("Host", &self.new_conn.host)
                            .on_input(Message::NewConnHost)
                            .padding([4, 7])
                            .size(11.0)
                            .style(studio_input_style(p)),
                        text_input("Port", &self.new_conn.port)
                            .on_input(Message::NewConnPort)
                            .width(Length::Fixed(64.0))
                            .padding([4, 7])
                            .size(11.0)
                            .style(studio_input_style(p)),
                    ]
                    .spacing(4),
                )
                .push(
                    text_input("数据库名", &self.new_conn.database)
                        .on_input(Message::NewConnDatabase)
                        .padding([4, 7])
                        .size(11.0)
                        .style(studio_input_style(p)),
                )
                .push(
                    row![
                        text_input("用户名", &self.new_conn.username)
                            .on_input(Message::NewConnUser)
                            .padding([4, 7])
                            .size(11.0)
                            .style(studio_input_style(p)),
                        text_input("密码", &self.new_conn.password)
                            .on_input(Message::NewConnPassword)
                            .secure(true)
                            .padding([4, 7])
                            .size(11.0)
                            .style(studio_input_style(p)),
                    ]
                    .spacing(4),
                );
        }

        form = form
            .push(
                row![
                    env_btn("dev"),
                    env_btn("staging"),
                    env_btn("prod"),
                    space::horizontal(),
                    button(
                        text(if self.new_conn.read_only { "只读 ✓" } else { "读写" })
                            .size(10.0)
                            .shaping(text::Shaping::Advanced),
                    )
                    .padding([3, 7])
                    .style(pill_button(p.bg_subtle, p.bg_hover, p.ink_2, 5.0))
                    .on_press(Message::NewConnReadOnlyToggle),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
            )
            .push(
                row![
                    button(text("测试连接").size(10.5).shaping(text::Shaping::Advanced))
                        .padding([4, 8])
                        .style(pill_button(p.bg_subtle, p.bg_hover, p.ink_1, 6.0))
                        .on_press(Message::TestNewConnection),
                    space::horizontal(),
                    button(text("保存").size(10.5).font(semibold_font()).shaping(text::Shaping::Advanced))
                        .padding([4, 12])
                        .style(primary_button(p))
                        .on_press(Message::SaveNewConnection),
                ]
                .align_y(Alignment::Center)
                .width(Length::Fill),
            );

        container(form)
            .width(Length::Fill)
            .padding(8)
            .style(move |_| bordered_card(p.bg_card, p.border, 8.0))
            .into()
    }

    fn view_sql_pane(&self, p: Palette) -> Element<'_, Message> {
        let lines = self.sql_text.lines().count().max(1);
        let max_cols = self
            .sql_text
            .lines()
            .map(|l| l.chars().count())
            .max()
            .unwrap_or(60);
        let gutter = gutter_width(lines);
        let content_w = ((max_cols as f32) * 8.2 + gutter + 64.0).clamp(620.0, 4800.0);

        let editor = text_editor(&self.sql_editor)
            .font(mono_font())
            .size(13.0)
            .line_height(text::LineHeight::Absolute(iced::Pixels(LINE_HEIGHT)))
            .wrapping(text::Wrapping::None)
            .width(content_w)
            .padding(Padding {
                top: INSET,
                right: 16.0,
                bottom: 16.0,
                left: gutter + 10.0,
            })
            .height(Length::Shrink)
            .highlight_with::<iced_highlighter::Highlighter>(
                syntax_settings("sql", p.is_dark),
                syntax_format,
            )
            .key_binding(|key| {
                use iced::keyboard::{Key, key::Named};
                use text_editor::Binding;
                if matches!(key.status, text_editor::Status::Focused { .. })
                    && matches!(key.key.as_ref(), Key::Named(Named::Enter))
                    && key.modifiers.command()
                {
                    return Some(Binding::Custom(Message::RunQuery));
                }
                Binding::from_key_press(key)
            })
            .style(studio_editor_style(p))
            .on_action(Message::SqlEditorAction);

        let numbered = NumberedEditor {
            editor: editor.into(),
            count: lines,
            marked: None,
            viewport: &self.sql_viewport,
            palette: p,
        }
        .into_element();

        container(
            studio_scroll(numbered, p)
                .direction(scrollable::Direction::Both {
                    vertical: scrollable::Scrollbar::new().width(6).scroller_width(6),
                    horizontal: scrollable::Scrollbar::new().width(6).scroller_width(6),
                })
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fixed(215.0))
        .style(move |_| flat_surface(p.bg_canvas, 0.0))
        .into()
    }

    fn view_results_pane(&self, p: Palette) -> Element<'_, Message> {
        let tab_btn = |label: &'static str, tab: BottomTab| {
            let active = self.bottom_tab == tab;
            button(
                text(label)
                    .size(11.5)
                    .font(if active { semibold_font() } else { ui_font() })
                    .shaping(text::Shaping::Advanced),
            )
            .padding([4, 10])
            .style(pill_button(
                if active { p.brand_soft } else { Color::TRANSPARENT },
                p.bg_hover,
                if active { p.brand_deep } else { p.ink_2 },
                6.0,
            ))
            .on_press(Message::SetBottomTab(tab))
        };

        let tab_bar = container(
            row![
                tab_btn("查询结果", BottomTab::Data),
                tab_btn("Explain 计划", BottomTab::Explain),
                tab_btn("表 DDL", BottomTab::Ddl),
                space::horizontal(),
                button(text("上一页").size(10.5).shaping(text::Shaping::Advanced))
                    .padding([3, 8])
                    .style(pill_button(p.bg_subtle, p.bg_hover, p.ink_2, 6.0))
                    .on_press(Message::PrevPage),
                button(text("下一页").size(10.5).shaping(text::Shaping::Advanced))
                    .padding([3, 8])
                    .style(pill_button(p.bg_subtle, p.bg_hover, p.ink_2, 6.0))
                    .on_press(Message::NextPage),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        )
        .padding(Padding::from([6, 12]))
        .style(move |_| flat_surface(p.bg_panel, 0.0));

        let content: Element<'_, Message> = match self.bottom_tab {
            BottomTab::Data => self.view_data_grid(p),
            BottomTab::Explain => container(
                studio_scroll(
                    container(
                        text(self.explain_text.clone())
                            .size(12.5)
                            .line_height(1.55)
                            .font(mono_font())
                            .shaping(text::Shaping::Advanced)
                            .color(p.ink_1),
                    )
                    .padding(16)
                    .width(Length::Fill),
                    p,
                )
                .height(Length::Fill),
            )
            .width(Length::Fill)
            .height(Length::Fill)
            .into(),
            BottomTab::Ddl => {
                let ddl = self
                    .tables
                    .get(self.active_table)
                    .map(|t| t.ddl.clone())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "-- 选中左侧数据表后自动加载 DDL 信息".into());
                container(
                    studio_scroll(
                        container(
                            text(ddl)
                                .size(12.5)
                                .line_height(1.55)
                                .font(mono_font())
                                .shaping(text::Shaping::Advanced)
                                .color(p.ink_1),
                        )
                        .padding(16)
                        .width(Length::Fill),
                        p,
                    )
                    .height(Length::Fill),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .into()
            }
        };

        column![tab_bar, divider_h(p), content]
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
    }

    fn view_data_grid(&self, p: Palette) -> Element<'_, Message> {
        if self.grid.columns.is_empty() {
            return container(
                text("执行 SQL 后在此展示虚拟分页结果网格（点击表头/行号/单元格可高亮并同步至 AI）")
                    .size(12.5)
                    .shaping(text::Shaping::Advanced)
                    .color(p.ink_3),
            )
            .padding(20)
            .into();
        }

        let col_widths: Vec<f32> = self
            .grid
            .columns
            .iter()
            .enumerate()
            .map(|(cidx, name)| {
                let max_len = self
                    .grid
                    .rows
                    .iter()
                    .take(60)
                    .filter_map(|r| r.get(cidx))
                    .map(|s| s.chars().count())
                    .max()
                    .unwrap_or(0)
                    .max(name.chars().count());
                ((max_len as f32) * 7.8 + 26.0).clamp(112.0, 280.0)
            })
            .collect();
        let total_w = (46.0 + col_widths.iter().sum::<f32>()).max(760.0);
        let mut table_col = column![].spacing(0).width(Length::Fixed(total_w));

        let mut hrow = row![
            container(text("#").size(11.0).font(mono_font()).color(p.ink_3))
                .width(Length::Fixed(46.0))
                .padding([6, 8])
                .style(move |_| flat_surface(p.bg_subtle, 0.0)),
        ]
        .spacing(0)
        .width(Length::Fixed(total_w));

        for (cidx, col_name) in self.grid.columns.iter().enumerate() {
            let col_w = col_widths[cidx];
            let col_selected = self.selection == FocusSelection::Column(cidx);
            hrow = hrow.push(
                button(
                    container(
                        text(col_name.clone())
                            .size(11.5)
                            .font(semibold_font())
                            .wrapping(text::Wrapping::None)
                            .color(if col_selected { p.brand_deep } else { p.ink_1 }),
                    )
                    .width(Length::Fill)
                    .clip(true),
                )
                .width(Length::Fixed(col_w))
                .padding([6, 10])
                .style(pill_button(
                    if col_selected { p.brand_soft } else { p.bg_subtle },
                    p.bg_hover,
                    p.ink_1,
                    0.0,
                ))
                .on_press(Message::FocusColumn(cidx)),
            );
        }
        table_col = table_col.push(hrow).push(divider_h(p));

        for (ridx, rdata) in self.grid.rows.iter().take(200).enumerate() {
            let row_selected = self.selection == FocusSelection::Row(ridx);
            let zebra = if ridx % 2 == 1 { p.bg_panel } else { p.bg_card };
            let mut drow = row![
                button(
                    text((self.page_offset + ridx + 1).to_string())
                        .size(11.0)
                        .font(mono_font())
                        .color(if row_selected { p.brand_deep } else { p.ink_3 }),
                )
                .width(Length::Fixed(46.0))
                .padding([5, 8])
                .style(pill_button(
                    if row_selected { p.brand_soft } else { zebra },
                    p.bg_hover,
                    p.ink_3,
                    0.0,
                ))
                .on_press(Message::FocusRow(ridx)),
            ]
            .spacing(0)
            .width(Length::Fixed(total_w));

            for (cidx, cell) in rdata.iter().enumerate() {
                let col_w = col_widths.get(cidx).copied().unwrap_or(144.0);
                let highlighted = row_selected
                    || self.selection == FocusSelection::Column(cidx)
                    || self.selection == FocusSelection::Cell(ridx, cidx);
                let is_null = cell == "NULL";
                let cell_bg = if highlighted { p.brand_mist } else { zebra };
                drow = drow.push(
                    button(
                        container(
                            text(cell.clone())
                                .size(11.5)
                                .font(mono_font())
                                .wrapping(text::Wrapping::None)
                                .color(if is_null { p.ink_3 } else { p.ink_1 }),
                        )
                        .width(Length::Fill)
                        .clip(true),
                    )
                    .width(Length::Fixed(col_w))
                    .padding([5, 10])
                    .style(pill_button(cell_bg, p.bg_hover, p.ink_1, 0.0))
                    .on_press(Message::FocusCell(ridx, cidx)),
                );
            }
            table_col = table_col.push(drow).push(divider_h(p));
        }

        container(
            studio_scroll(table_col, p)
                .direction(scrollable::Direction::Both {
                    vertical: scrollable::Scrollbar::new().width(6).scroller_width(6),
                    horizontal: scrollable::Scrollbar::new().width(6).scroller_width(6),
                })
                .width(Length::Fill)
                .height(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding::from([8, 12]))
        .style(move |_| bordered_card(p.bg_card, p.border, 0.0))
        .into()
    }
}

fn parse_connections_response(val: &Value) -> Vec<DbConnectionItem> {
    let mut out = Vec::new();
    if let Some(arr) = val.get("connections").and_then(Value::as_array) {
        for item in arr {
            let driver = item["driver"]
                .as_str()
                .or_else(|| item["engine"].as_str())
                .unwrap_or("db")
                .to_owned();
            let host_hint = if let Some(fp) = item["file_path"].as_str().filter(|s| !s.is_empty()) {
                normalize_posix_path(fp)
            } else if let Some(host) = item["host"].as_str().filter(|s| !s.is_empty()) {
                let port = item["port"].as_u64().map(|p| format!(":{p}")).unwrap_or_default();
                let db = item["database"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .map(|d| format!("/{d}"))
                    .unwrap_or_default();
                format!("{host}{port}{db}")
            } else {
                String::new()
            };
            out.push(DbConnectionItem {
                id: item["id"].as_str().unwrap_or("conn").to_owned(),
                name: item["name"]
                    .as_str()
                    .or_else(|| item["id"].as_str())
                    .unwrap_or("连接")
                    .to_owned(),
                driver,
                env: item["env"].as_str().unwrap_or("dev").to_owned(),
                read_only: item["read_only"].as_bool().unwrap_or(false),
                sqlite_path: item["sqlite_path"]
                    .as_str()
                    .or_else(|| item["file_path"].as_str())
                    .filter(|s| !s.is_empty())
                    .map(normalize_posix_path),
                host_hint,
            });
        }
    }
    if let Some(files) = val
        .get("workspace_sqlite")
        .or_else(|| val.get("sqlite_files"))
        .and_then(Value::as_array)
    {
        for f in files {
            let path = f.as_str().or_else(|| f["path"].as_str());
            if let Some(raw_path) = path {
                let norm = normalize_posix_path(raw_path);
                out.push(DbConnectionItem {
                    id: format!("sqlite:{norm}"),
                    name: file_basename(&norm),
                    driver: "sqlite".into(),
                    env: "local".into(),
                    read_only: false,
                    sqlite_path: Some(norm.clone()),
                    host_hint: norm,
                });
            }
        }
    }
    out
}

fn parse_tables_response(val: &Value) -> Vec<DbTableItem> {
    let mut tables = Vec::new();
    if let Some(arr) = val.get("tables").and_then(Value::as_array) {
        for item in arr {
            let name = item["name"]
                .as_str()
                .or_else(|| item.as_str())
                .unwrap_or("")
                .to_owned();
            if name.is_empty() {
                continue;
            }
            tables.push(DbTableItem {
                name,
                kind: item["kind"].as_str().unwrap_or("table").to_owned(),
                row_hint: item["estimated_rows"]
                    .as_u64()
                    .or_else(|| item["row_count"].as_u64()),
                columns: Vec::new(),
                ddl: item["ddl"].as_str().unwrap_or("").to_owned(),
            });
        }
    }
    tables
}

fn parse_table_detail_response(table_name: &str, val: &Value) -> TableDetailPayload {
    let columns = val["columns"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|c| {
                    let name = c["name"].as_str()?.to_owned();
                    Some(DbColumnInfo {
                        name,
                        col_type: c["type"].as_str().unwrap_or("").to_owned(),
                        pk: c["primary_key"].as_bool().unwrap_or(false),
                        nullable: c["nullable"].as_bool().unwrap_or(true),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let ddl = val["ddl"].as_str().unwrap_or("").to_owned();
    TableDetailPayload {
        table_name: table_name.to_owned(),
        columns,
        ddl,
    }
}

fn parse_query_grid_response(val: &Value) -> QueryResultGrid {
    let columns = val["columns"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|c| {
                    c.as_str()
                        .or_else(|| c["name"].as_str())
                        .unwrap_or("")
                        .to_owned()
                })
                .collect()
        })
        .unwrap_or_default();
    let rows: Vec<Vec<String>> = val["rows"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|r| {
                    r.as_array()
                        .map(|cells| cells.iter().map(format_cell).collect())
                        .unwrap_or_default()
                })
                .collect()
        })
        .unwrap_or_default();
    let total_rows = val["row_count"]
        .as_u64()
        .map(|n| n as usize)
        .unwrap_or_else(|| rows.len());
    QueryResultGrid {
        columns,
        rows,
        elapsed_ms: val["elapsed_ms"].as_u64().unwrap_or(0),
        total_rows,
        truncated: val["truncated"].as_bool().unwrap_or(false),
    }
}

fn is_write_sql(sql: &str) -> bool {
    let first = sql
        .trim_start()
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_uppercase();
    matches!(
        first.as_str(),
        "INSERT" | "UPDATE" | "DELETE" | "REPLACE" | "CREATE" | "ALTER" | "DROP" | "TRUNCATE"
    )
}

fn fetch_studio_actions(client: &KernelStudioClient, after_seq: u64) -> (u64, Vec<Value>) {
    let url = format!(
        "{}/agent/skill-packages/{}/studio-actions?after_seq={after_seq}",
        client.base_url,
        urlencoding::encode(&client.plugin_id)
    );
    let Ok(http) = reqwest::blocking::Client::builder()
        .no_proxy()
        .timeout(std::time::Duration::from_secs(2))
        .build()
    else {
        return (after_seq, Vec::new());
    };
    let mut req = http.get(url);
    if let Some(ref tok) = client.auth_token {
        req = req.header("x-quickagent-token", tok);
    }
    let Ok(resp) = req.send() else {
        return (after_seq, Vec::new());
    };
    let Ok(val) = resp.json::<Value>() else {
        return (after_seq, Vec::new());
    };
    let latest = val["latest_seq"].as_u64().unwrap_or(after_seq);
    let actions = val["actions"].as_array().cloned().unwrap_or_default();
    (latest, actions)
}

fn format_cell(v: &Value) -> String {
    match v {
        Value::Null => "NULL".into(),
        Value::String(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        other => other.to_string(),
    }
}

impl HeadlessStudioApp for DbStudio {
    type Message = Message;

    fn studio_name() -> &'static str {
        "db-iced"
    }

    fn presets() -> &'static [&'static str] {
        PRESETS
    }

    fn boot_headless(args: &StudioLaunchArgs) -> (Self, Task<Self::Message>) {
        Self::from_args(args)
    }

    fn apply_preset(&mut self, preset: &str) -> Task<Self::Message> {
        self.tone = StudioTone::PureWhite;
        self.new_conn_open = false;
        match preset {
            "explain" => self.bottom_tab = BottomTab::Explain,
            "ddl" => self.bottom_tab = BottomTab::Ddl,
            "connect" => {
                self.bottom_tab = BottomTab::Data;
                self.new_conn_open = true;
            }
            "dark" => {
                self.bottom_tab = BottomTab::Data;
                self.tone = StudioTone::Dark;
            }
            _ => self.bottom_tab = BottomTab::Data,
        }
        Task::none()
    }

    fn set_tone(&mut self, tone: StudioTone) {
        self.tone = tone;
    }

    fn tone(&self) -> StudioTone {
        self.tone
    }

    fn update(&mut self, message: Self::Message) -> Task<Self::Message> {
        self.update_inner(message)
    }

    fn view(&self) -> Element<'_, Self::Message> {
        self.view_inner()
    }

    fn info_json(&self) -> Value {
        json!({
            "studio": "db-iced",
            "connections": self.connections.len(),
            "schema": self.active_schema,
            "tables": self.tables.len(),
            "rows": self.grid.rows.len(),
            "theme": self.tone.as_str(),
        })
    }
}

fn main() -> iced::Result {
    let argv: Vec<String> = std::env::args().collect();
    let launch = match parse_launch_args("db", &argv) {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!("db-iced error: {err:#}");
            std::process::exit(2);
        }
    };
    if launch.is_headless_mode() {
        if let Err(err) = run_headless_cli::<DbStudio>(&launch) {
            eprintln!("db-iced headless error: {err:#}");
            std::process::exit(1);
        }
        return Ok(());
    }

    let launch_for_boot = launch.clone();
    iced::application(
        move || DbStudio::from_args(&launch_for_boot),
        DbStudio::update_inner,
        DbStudio::view_inner,
    )
    .title(|app: &DbStudio| {
        let name = app
            .connections
            .get(app.active_conn)
            .map(|c| c.name.as_str())
            .unwrap_or("DB Studio");
        format!("{name} — QuickAgent DB Studio")
    })
    .theme(|app: &DbStudio| app.tone.iced_theme())
    .subscription(DbStudio::subscription)
    .window_size(launch.size)
    .run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn db_studio_focus_selection_and_presets_work() {
        let args = StudioLaunchArgs::default_for("db");
        let (mut app, _) = DbStudio::from_args(&args);
        assert_eq!(app.grid.rows.len(), 6);
        let _ = app.update_inner(Message::FocusCell(1, 2));
        assert_eq!(app.selection, FocusSelection::Cell(1, 2));
        let _ = app.apply_preset("explain");
        assert_eq!(app.bottom_tab, BottomTab::Explain);
        let _ = app.apply_preset("connect");
        assert!(app.new_conn_open);
        let _ = app.apply_preset("dark");
        assert_eq!(app.tone, StudioTone::Dark);
    }

    #[test]
    fn parses_live_db_server_connections_schema_and_write_sql_guard() {
        let raw = json!({
            "connections": [
                {
                    "id": "c1",
                    "name": "prod-mysql",
                    "driver": "mysql",
                    "env": "prod",
                    "read_only": true,
                    "host": "10.0.0.1",
                    "port": 3306,
                    "database": "report"
                }
            ],
            "workspace_sqlite": [
                { "path": r"data\local.sqlite" }
            ]
        });
        let conns = parse_connections_response(&raw);
        assert_eq!(conns.len(), 2);
        assert_eq!(conns[0].driver, "mysql");
        assert!(conns[0].read_only);
        assert_eq!(conns[0].host_hint, "10.0.0.1:3306/report");
        assert_eq!(conns[1].driver, "sqlite");
        assert_eq!(conns[1].sqlite_path.as_deref(), Some("data/local.sqlite"));

        assert!(is_write_sql("  UPDATE users SET name = 'a' WHERE id = 1"));
        assert!(!is_write_sql("SELECT * FROM users"));

        // AI UI driving (`focus_view` highlights column/row/find_value without dropping full table)
        let args = StudioLaunchArgs::default_for("db");
        let (mut app, _) = DbStudio::from_args(&args);
        let _ = app.apply_studio_action("focus_view", &json!({ "column": "model" }));
        assert_eq!(app.selection, FocusSelection::Column(3));
        let _ = app.apply_studio_action(
            "focus_view",
            &json!({ "find_column": "workspace", "find_value": "rag-go" }),
        );
        assert_eq!(app.selection, FocusSelection::Cell(3, 1));
    }
}
