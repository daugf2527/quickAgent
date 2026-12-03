use crate::{QuickAgentApp, kernel::*, state::*};
use iced::{
    Task,
    widget::{operation, scrollable, text_editor},
};
use serde_json::{Value, json};

fn work<T: Send + 'static>(
    run: impl FnOnce() -> anyhow::Result<T> + Send + 'static,
    reply: impl Fn(Result<T, String>) -> DbMessage + Send + 'static,
) -> Task<Message> {
    Task::perform(
        async move {
            tokio::task::spawn_blocking(run)
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())
        },
        move |result| Message::Db(reply(result)),
    )
}

fn request_target(target: &DbTarget, workspace: &str) -> Value {
    let mut body = target.payload();
    if !workspace.is_empty() {
        body["workspace_root"] = json!(workspace);
    }
    body
}

fn payload(target: &Value, sql: &str, limit: usize, offset: usize) -> Value {
    let mut body = target.clone();
    body["sql"] = json!(sql);
    body["limit"] = json!(limit);
    body["offset"] = json!(offset);
    body
}

fn select_sql(tab: &DbTab, dialect: DbDialect) -> anyhow::Result<(String, String)> {
    let source = dialect.qualified_table(&tab.schema, &tab.table);
    let condition = tab.grid.where_clause(dialect)?;
    let count = format!("SELECT COUNT(*) AS total FROM {source}{condition}");
    let mut sql = format!("SELECT * FROM {source}{condition}");
    let mut order = Vec::new();
    if let Some((index, desc)) = tab.grid.sort
        && let Some(col) = tab.grid.columns.get(index)
    {
        order.push(
            build_order_by(dialect, &col.name, desc)
                .trim_start_matches("ORDER BY ")
                .to_owned(),
        );
    }
    for (index, col) in tab.grid.columns.iter().enumerate() {
        if col.primary_key && tab.grid.sort.is_none_or(|(i, _)| i != index) {
            order.push(dialect.quote_identifier(&col.name));
        }
    }
    if !order.is_empty() {
        sql.push_str(" ORDER BY ");
        sql.push_str(&order.join(", "));
    }
    Ok((sql, count))
}

fn read_page(
    client: &KernelClient,
    target: &Value,
    sql: &str,
    count: &str,
    limit: usize,
    offset: usize,
) -> anyhow::Result<DbApiPage> {
    let mut page: DbApiPage =
        serde_json::from_value(client.db_query(&payload(target, sql, limit, offset))?)?;
    if page.total.is_none()
        && let Ok(total) = client.db_query(&payload(target, count, 1, 0))
    {
        let val = &total["rows"][0][0];
        page.total = val
            .as_u64()
            .and_then(|v| usize::try_from(v).ok())
            .or_else(|| val.as_str()?.parse().ok());
    }
    Ok(page)
}

fn focus_grid(tab: &mut DbTab) -> Task<Message> {
    let Some(focus) = tab.focus.take() else {
        return Task::none();
    };
    let g = &mut tab.grid;
    let find_col = |name: &str| {
        g.columns
            .iter()
            .position(|c| c.name.eq_ignore_ascii_case(name))
            .or_else(|| {
                name.parse::<usize>()
                    .ok()?
                    .checked_sub(1)
                    .filter(|&c| c < g.columns.len())
            })
            .or_else(|| {
                let col = name
                    .bytes()
                    .try_fold(0usize, |n, c| {
                        c.is_ascii_alphabetic().then_some(())?;
                        n.checked_mul(26)?
                            .checked_add(usize::from(c.to_ascii_uppercase() - b'A' + 1))
                    })?
                    .checked_sub(1)?;
                (col < g.columns.len()).then_some(col)
            })
    };
    let mut c = focus["column"].as_str().and_then(find_col);
    let mut r = focus["row"]
        .as_u64()
        .and_then(|r| usize::try_from(r).ok())
        .and_then(|r| r.checked_sub(g.offset.saturating_add(1)))
        .filter(|r| *r < g.rows.len());
    if let (Some(col), Some(needle)) = (
        focus["find_column"].as_str().and_then(find_col),
        focus["find_value"].as_str(),
    ) {
        let needle = needle.to_lowercase();
        if let Some(found) = g.rows.iter().position(|row| {
            row.get(col)
                .is_some_and(|val| value_text(val).to_lowercase().contains(&needle))
        }) {
            r = Some(found);
            c = Some(col);
        }
    }
    g.selection = match (r, c) {
        (Some(r), Some(c)) => Some(DbSelection::Cell(r, c)),
        (Some(r), None) => Some(DbSelection::Row(r)),
        (None, Some(c)) => Some(DbSelection::Column(c)),
        _ => None,
    };
    let x = c.map_or(0.0, |c| g.col_widths.iter().take(c).sum::<f32>());
    let y = r.map_or(0.0, |r| r as f32 * g.row_height);
    Task::batch([
        operation::scroll_to(
            crate::views::db::horizontal_id(tab.id),
            scrollable::AbsoluteOffset { x, y: 0.0 },
        ),
        operation::scroll_to(
            crate::views::db::vertical_id(tab.id),
            scrollable::AbsoluteOffset { x: 0.0, y },
        ),
    ])
}

impl QuickAgentApp {
    pub(super) fn update_db(&mut self, msg: DbMessage) -> Task<Message> {
        use DbMessage::*;
        let workspace = matches!(msg, Enter(_) | Connections | Target(_) | NewSql)
            .then(|| strip_verbatim_prefix(&self.state.active_workspace()).replace('\\', "/"))
            .unwrap_or_default();
        match msg {
            Enter(file) => {
                self.state.active_dock = ActiveDock::Database;
                if let Some(file) = file {
                    return self.update_db(Target(DbTarget::File(file)));
                }
                if self.state.db.connections.is_empty() {
                    return self.update_db(Connections);
                }
            }
            Connections => {
                if let Some(c) = self.state.client.clone() {
                    if self.state.db.workspace.is_empty() {
                        self.state.db.workspace = workspace;
                    }
                    let workspace = self.state.db.workspace.clone();
                    return work(move || c.db_list_connections(&workspace), ConnectionsLoaded);
                }
            }
            ConnectionsLoaded(result) => match result {
                Ok(v) => {
                    let db = &mut self.state.db;
                    db.connections =
                        serde_json::from_value(v["connections"].clone()).unwrap_or_default();
                    if db.target.is_none() {
                        db.target = db
                            .connections
                            .first()
                            .map(|c| DbTarget::Saved(c.id.clone()));
                    }
                    return self.update_db(Catalog);
                }
                Err(e) => self.state.db.error = Some(e),
            },
            Target(target) => {
                let db = &mut self.state.db;
                if db.target.as_ref() != Some(&target) || db.workspace != workspace {
                    db.workspace = workspace;
                    db.schemas.clear();
                    db.tables.clear();
                    db.selected_schema.clear();
                }
                db.target = Some(target);
                db.schema_menu_open = false;
                return self.update_db(Catalog);
            }
            Schema(schema) => {
                self.state.db.selected_schema = schema;
                self.state.db.schema_menu_open = false;
                self.state.db.tables.clear();
                return self.update_db(Catalog);
            }
            ToggleSchemaMenu => {
                self.state.db.schema_menu_open = !self.state.db.schema_menu_open;
            }
            Catalog => {
                let db = &mut self.state.db;
                if let (Some(c), Some(target)) = (self.state.client.clone(), db.target.clone()) {
                    db.error = None;
                    let requested = db.selected_schema.clone();
                    let workspace = db.workspace.clone();
                    let returned = (target.clone(), requested.clone(), workspace.clone());
                    return work(
                        move || {
                            let target = request_target(&target, &workspace);
                            let info = c.db_schema(&target, None, None)?;
                            let schemas: Vec<String> =
                                serde_json::from_value(info["schemas"].clone()).unwrap_or_default();
                            let schema = if requested.is_empty() {
                                info["default_schema"]
                                    .as_str()
                                    .map(str::to_owned)
                                    .or_else(|| schemas.first().cloned())
                                    .unwrap_or_default()
                            } else {
                                requested
                            };
                            let tables = c.db_tables(&target, &schema)?;
                            Ok((schemas, schema, tables))
                        },
                        move |r| {
                            CatalogLoaded(
                                returned.0.clone(),
                                returned.1.clone(),
                                returned.2.clone(),
                                r,
                            )
                        },
                    );
                }
            }
            CatalogLoaded(target, requested, workspace, result) => {
                let db = &mut self.state.db;
                if db.target.as_ref() == Some(&target)
                    && db.selected_schema == requested
                    && db.workspace == workspace
                {
                    match result {
                        Ok((schemas, schema, tables)) => {
                            db.schemas = schemas;
                            db.selected_schema = schema;
                            db.tables = tables;
                        }
                        Err(e) => db.error = Some(e),
                    }
                }
            }
            Search(value) => self.state.db.search = value,
            Drawer(open) => {
                if !self.state.db.connection_busy {
                    self.state.db.schema_menu_open = false;
                    self.state.db.drawer = open.then(|| DbConnectionDraft {
                        driver: "sqlite".into(),
                        env: "dev".into(),
                        ..Default::default()
                    });
                }
            }
            Field(field, value) => {
                if let Some(d) = &mut self.state.db.drawer {
                    *match field {
                        DbConnectionField::Name => &mut d.name,
                        DbConnectionField::Driver => &mut d.driver,
                        DbConnectionField::Env => &mut d.env,
                        DbConnectionField::File => &mut d.file,
                        DbConnectionField::Host => &mut d.host,
                        DbConnectionField::Port => &mut d.port,
                        DbConnectionField::Database => &mut d.database,
                        DbConnectionField::User => &mut d.user,
                        DbConnectionField::Password => &mut d.password,
                    } = value;
                }
            }
            ReadOnly(value) => {
                if let Some(d) = &mut self.state.db.drawer {
                    d.read_only = value;
                }
            }
            SaveConnection(save) => return self.db_save_connection(save),
            ConnectionDone(save, result) => {
                let db = &mut self.state.db;
                db.connection_busy = false;
                match result {
                    Ok(v) if save => {
                        db.drawer = None;
                        db.notice = Some("连接已保存".into());
                        if let Some(id) = v["connection"]["id"].as_str() {
                            db.target = Some(DbTarget::Saved(id.into()));
                            db.selected_schema.clear();
                        }
                        return self.update_db(Connections);
                    }
                    Ok(v) if v["ok"].as_bool() == Some(true) => {
                        db.notice = Some("连接测试成功".into())
                    }
                    Ok(v) => db.error = Some(v["error"].as_str().unwrap_or("连接测试失败").into()),
                    Err(e) => db.error = Some(e),
                }
            }
            Open(table, kind) => {
                let schema = self.state.db.selected_schema.clone();
                return self.db_open_table(schema, table, kind, None);
            }
            NewSql => {
                if self.state.db.workspace.is_empty() {
                    self.state.db.workspace = workspace;
                }
                self.state.db.open(
                    DbTabKind::Sql,
                    "SQL 查询".into(),
                    String::new(),
                    String::new(),
                );
            }
            Activate(id) => {
                self.state.db.active_tab = Some(id);
                self.state.db.drag = None;
            }
            Close(id) => {
                let db = &mut self.state.db;
                if let Some(index) = db.tabs.iter().position(|t| t.id == id) {
                    if db.tabs[index].busy
                        || db.tabs[index].grid.changes() > 0
                        || db.tabs[index].grid.editing.is_some()
                    {
                        db.error = Some("请先完成操作、提交或放弃修改".into());
                    } else {
                        db.tabs.remove(index);
                        if db.active_tab == Some(id) {
                            db.active_tab = db.tabs.get(index.saturating_sub(1)).map(|t| t.id);
                        }
                    }
                }
            }
            TableLoaded(id, result) => {
                let db = &mut self.state.db;
                let lock = db
                    .tabs
                    .iter()
                    .find(|t| t.id == id)
                    .and_then(|t| t.connection(&db.connections))
                    .is_some_and(|c| c.read_only);
                if let Some(t) = db.tab_by_id(id) {
                    t.busy = false;
                    match result {
                        Ok((schema, structure, page)) => {
                            t.schema = schema;
                            if let Some(page) = page {
                                t.grid.load(page, Some(structure.columns.clone()));
                                t.grid.read_only_reason = if lock {
                                    Some("该连接为只读".into())
                                } else if !structure.columns.iter().any(|c| c.primary_key) {
                                    Some("表没有主键".into())
                                } else {
                                    None
                                };
                            }
                            t.structure = Some(structure);
                            return focus_grid(t);
                        }
                        Err(e) => t.error = Some(e),
                    }
                }
            }
            PageLoaded(id, result) => {
                if let Some(t) = self.state.db.tab_by_id(id) {
                    t.busy = false;
                    match result {
                        Ok(page) => {
                            t.grid
                                .load(page, t.structure.as_ref().map(|s| s.columns.clone()));
                            t.error = None;
                            if t.focus.is_some() {
                                return focus_grid(t);
                            }
                            return operation::scroll_to(
                                crate::views::db::vertical_id(id),
                                scrollable::AbsoluteOffset { x: 0.0, y: 0.0 },
                            );
                        }
                        Err(e) => {
                            t.grid.needs_reload = true;
                            t.error = Some(e);
                        }
                    }
                }
            }
            Select(selection) => {
                if let Some(t) = self.state.db.tab_mut() {
                    t.grid.selection = Some(selection);
                }
            }
            Density(height) => self.db_grid(|g| g.set_row_density(height)),
            Fit(i) => self.db_grid(|g| g.autofit_column(i)),
            ResetWidths => self.db_grid(DbGrid::reset_widths),
            BeginResize(target) => {
                let db = &mut self.state.db;
                if let Some(id) = db.active_tab {
                    let (x, y) = db.pointer;
                    db.drag = Some((
                        id,
                        target,
                        match target {
                            DbResize::Column(_) => x,
                            DbResize::RowHeight => y,
                        },
                    ));
                }
            }
            Pointer(x, y) => {
                let db = &mut self.state.db;
                db.pointer = (x, y);
                if let Some((id, resize, old)) = db.drag {
                    let next = match resize {
                        DbResize::Column(_) => x,
                        DbResize::RowHeight => y,
                    };
                    db.drag = Some((id, resize, next));
                    if let Some(tab) = db.tab_by_id(id) {
                        match resize {
                            DbResize::Column(i) => tab.grid.resize_column(i, next - old),
                            DbResize::RowHeight => tab.grid.resize_row_height(next - old),
                        }
                    }
                }
            }
            EndResize => self.state.db.drag = None,
            Filter(field, value) => self.db_grid(|g| match field {
                DbFilterField::Column => g.filter.column = value,
                DbFilterField::Operator => g.filter.op = value,
                DbFilterField::Value => g.filter.value = value,
            }),
            m @ (Sort(_) | ApplyFilter(_) | Page(_) | Limit(_) | Reload) => return self.db_page(m),
            Inspector => self.db_grid(|g| g.show_inspector = !g.show_inspector),
            Copy(mode) => return self.db_copy(mode),
            EditCell => {
                if let Some(t) = self.state.db.tab_mut()
                    && !t.busy
                    && t.grid.editable()
                    && let Some(DbSelection::Cell(r, c)) = t.grid.selection
                    && t.grid.columns.get(c).is_some_and(|col| !col.generated)
                    && !t.grid.pending_deletes.contains(&r)
                {
                    let text = t
                        .grid
                        .value(r, c)
                        .filter(|v| !v.is_null())
                        .map(value_text)
                        .unwrap_or_default();
                    t.grid.show_inspector = true;
                    t.grid.editing = Some((r, c, text_editor::Content::with_text(&text)));
                }
            }
            EditAction(action) => self.db_grid(|g| {
                if let Some((_, _, edit)) = &mut g.editing {
                    edit.perform(action);
                }
            }),
            SaveCell(null) => self.db_grid(|g| {
                if let Some((r, c, edit)) = g.editing.take() {
                    let text = editor_text(&edit);
                    let value = if null {
                        Value::Null
                    } else {
                        parse_cell(&text, &g.columns[c].data_type)
                    };
                    g.set_value(r, c, value);
                }
            }),
            AddRow => {
                if let Some(t) = self.state.db.tab_mut()
                    && !t.busy
                    && t.grid.editable()
                {
                    let r = t.grid.row_count();
                    t.grid.pending_inserts.push(Default::default());
                    if let Some(c) = t.grid.columns.iter().position(|c| !c.generated) {
                        t.grid.selection = Some(DbSelection::Cell(r, c));
                        let _ = self.update_db(EditCell);
                    }
                }
            }
            DeleteRow => {
                if let Some(t) = self.state.db.tab_mut()
                    && !t.busy
                    && t.grid.editable()
                    && let Some(r) = t.grid.selection.and_then(DbSelection::row)
                {
                    let g = &mut t.grid;
                    g.editing = None;
                    if r < g.rows.len() {
                        if !g.pending_deletes.remove(&r) {
                            g.pending_deletes.insert(r);
                        }
                    } else if r < g.row_count() {
                        g.pending_inserts.remove(r - g.rows.len());
                        g.selection = None;
                    }
                }
            }
            Discard => {
                if let Some(t) = self.state.db.tab_mut()
                    && !t.busy
                {
                    t.grid.discard();
                }
            }
            Preview => self.db_preview(),
            ConfirmProd(confirmed) => {
                if let Some(commit) = &mut self.state.db.commit {
                    commit.confirmed = confirmed;
                }
            }
            CancelDialog => {
                if self.state.db.commit.take().is_none()
                    && self.state.db.export_path.take().is_none()
                {
                    self.db_grid(|g| g.editing = None);
                }
            }
            Commit => return self.db_commit(),
            Committed(id, result) => {
                if let Some(t) = self.state.db.tab_by_id(id) {
                    t.busy = false;
                }
                match result {
                    Ok(n) => {
                        self.state.db.notice = Some(format!("已执行 {n} 条写入"));
                        if let Some(t) = self.state.db.tab_by_id(id) {
                            t.grid.discard();
                        }
                        return self.db_reload(id);
                    }
                    Err((n, err)) => {
                        // An interrupted HTTP reply cannot prove whether the request was applied.
                        if let Some(t) = self.state.db.tab_by_id(id) {
                            t.grid.needs_reload = true;
                            t.error = Some(format!(
                                "{n} 条已确认；外部状态可能已改变。草稿已保留供核对，请放弃更改后重新查询：{err}"
                            ));
                        }
                    }
                }
            }
            SqlAction(action) => {
                if let Some(t) = self.state.db.tab_mut()
                    && t.kind == DbTabKind::Sql
                {
                    t.sql.perform(action);
                }
            }
            History(sql) => {
                if let Some(t) = self.state.db.tab_mut()
                    && t.kind == DbTabKind::Sql
                {
                    t.sql = text_editor::Content::with_text(&sql);
                }
            }
            Run(explain) => return self.db_run(explain),
            SqlLoaded(id, sql, explain, result) => {
                let db = &mut self.state.db;
                if let Some(t) = db.tab_by_id(id) {
                    t.busy = false;
                    let result = result.and_then(|value| {
                        if explain {
                            t.explain =
                                Some(serde_json::to_string_pretty(&value).unwrap_or_default());
                        } else {
                            let page = serde_json::from_value(value).map_err(|e| e.to_string())?;
                            t.grid = DbGrid {
                                limit: 500,
                                ..Default::default()
                            };
                            t.grid.load(page, None);
                            t.explain = None;
                        }
                        t.executed_sql = sql.clone();
                        Ok(())
                    });
                    if let Err(e) = result {
                        t.error = Some(e);
                    } else {
                        db.query_history.retain(|item| item != &sql);
                        db.query_history.push_front(sql);
                        db.query_history.truncate(20);
                    }
                }
            }
            ExportDialog => self.state.db.export_path = Some("query-result.xlsx".into()),
            ExportPath(path) => self.state.db.export_path = Some(path),
            Export => return self.db_export(),
            Exported(result) => match result {
                Ok(v) => {
                    self.state.db.notice = Some(format!(
                        "XLSX 已导出 · {}",
                        v["output_path"].as_str().unwrap_or("工作区")
                    ))
                }
                Err(e) => self.state.db.error = Some(e),
            },
            ActionPoll(result) => return self.db_actions(result),
            Shortcut => {
                if self.state.active_dock == ActiveDock::Database
                    && self.state.db.commit.is_none()
                    && self.state.db.export_path.is_none()
                    && self
                        .state
                        .db
                        .tab()
                        .is_some_and(|t| t.kind == DbTabKind::Sql)
                {
                    return self.db_run(false);
                }
            }
        }
        Task::none()
    }

    fn db_grid(&mut self, f: impl FnOnce(&mut DbGrid)) {
        if let Some(t) = self.state.db.tab_mut() {
            f(&mut t.grid);
        }
    }

    fn db_open_table(
        &mut self,
        schema: String,
        table: String,
        kind: DbTabKind,
        focus: Option<Value>,
    ) -> Task<Message> {
        let db = &mut self.state.db;
        let Some(target) = db.target.clone() else {
            return Task::none();
        };
        if let Some(t) = db.tabs.iter_mut().find(|t| {
            t.target.as_ref() == Some(&target)
                && t.workspace == db.workspace
                && t.kind == kind
                && t.schema == schema
                && t.table == table
        }) {
            let id = t.id;
            db.active_tab = Some(id);
            if let Some(focus) = focus {
                let offset = if focus["row"].is_null() && focus["offset"].is_null() {
                    t.grid.offset
                } else {
                    focus_offset(&focus, t.grid.limit)
                };
                t.focus = Some(focus);
                if !t.busy
                    && t.grid.changes() == 0
                    && t.grid.editing.is_none()
                    && offset != t.grid.offset
                {
                    t.grid.offset = offset;
                    return self.db_reload(id);
                }
                if !t.busy {
                    return focus_grid(t);
                }
            }
            return Task::none();
        }
        let Some(client) = self.state.client.clone() else {
            return Task::none();
        };
        let title = if kind == DbTabKind::Structure {
            format!("{table} · 结构")
        } else {
            table.clone()
        };
        let id = db.open(kind, title, schema.clone(), table.clone());
        let t = db.tabs.last_mut().unwrap();
        t.busy = true;
        let connection_dialect = t
            .connection(&db.connections)
            .map(|c| DbDialect::from_driver(&c.driver));
        t.grid.offset = focus.as_ref().map_or(0, |f| focus_offset(f, t.grid.limit));
        t.focus = focus;
        let offset = t.grid.offset;
        let target = request_target(&target, &t.workspace);
        work(
            move || {
                let meta = client.db_schema(
                    &target,
                    (!schema.is_empty()).then_some(schema.as_str()),
                    Some(&table),
                )?;
                let dialect = meta["driver"]
                    .as_str()
                    .map(DbDialect::from_driver)
                    .or(connection_dialect)
                    .unwrap_or(DbDialect::Sqlite);
                let schema = meta["schema"].as_str().unwrap_or(&schema).to_owned();
                let structure: DbStructure = serde_json::from_value(meta)?;
                let page = if kind == DbTabKind::Table {
                    let source = dialect.qualified_table(&schema, &table);
                    let keys: Vec<_> = structure
                        .columns
                        .iter()
                        .filter(|c| c.primary_key)
                        .map(|c| dialect.quote_identifier(&c.name))
                        .collect();
                    let mut sql = format!("SELECT * FROM {source}");
                    if !keys.is_empty() {
                        sql.push_str(&format!(" ORDER BY {}", keys.join(", ")));
                    }
                    Some(read_page(
                        &client,
                        &target,
                        &sql,
                        &format!("SELECT COUNT(*) FROM {source}"),
                        50,
                        offset,
                    )?)
                } else {
                    None
                };
                Ok((schema, structure, page))
            },
            move |r| DbMessage::TableLoaded(id, r),
        )
    }

    fn db_reload(&mut self, id: u64) -> Task<Message> {
        let Some(client) = self.state.client.clone() else {
            return Task::none();
        };
        let db = &mut self.state.db;
        let Some(t) = db.tabs.iter_mut().find(|t| t.id == id) else {
            return Task::none();
        };
        let Some(target) = t.target.clone() else {
            return Task::none();
        };
        let (sql, count) = match select_sql(t, t.dialect(&db.connections)) {
            Ok(pair) => pair,
            Err(e) => {
                t.error = Some(e.to_string());
                return Task::none();
            }
        };
        t.busy = true;
        let (limit, offset) = (t.grid.limit, t.grid.offset);
        let target = request_target(&target, &t.workspace);
        work(
            move || read_page(&client, &target, &sql, &count, limit, offset),
            move |r| DbMessage::PageLoaded(id, r),
        )
    }

    fn db_page(&mut self, msg: DbMessage) -> Task<Message> {
        use DbMessage::*;
        let online = self.state.client.is_some();
        let Some(t) = self.state.db.tab_mut() else {
            return Task::none();
        };
        let g = &mut t.grid;
        if t.busy {
            return Task::none();
        }
        if g.changes() > 0 || g.editing.is_some() {
            t.error = Some("请先提交或放弃更改".into());
            return Task::none();
        }
        if t.kind != DbTabKind::Table {
            if let Sort(c) = msg {
                let desc = g.sort.is_some_and(|s| s == (c, false));
                g.rows.sort_by_key(|row| row.get(c).map(value_text));
                if desc {
                    g.rows.reverse();
                }
                g.sort = Some((c, desc));
                g.selection = None;
            }
            return Task::none();
        }
        match msg {
            Sort(c) => {
                g.sort = match g.sort {
                    Some((i, false)) if i == c => Some((c, true)),
                    Some((i, true)) if i == c => None,
                    _ => Some((c, false)),
                };
                g.offset = 0;
            }
            ApplyFilter(apply) => {
                if apply && !g.columns.iter().any(|c| c.name == g.filter.column) {
                    t.error = Some("请选择筛选列".into());
                    return Task::none();
                }
                if !apply {
                    g.filter = DbFilter {
                        op: "=".into(),
                        ..Default::default()
                    };
                }
                g.applied_filter = apply.then(|| g.filter.clone());
                g.total = None;
                g.offset = 0;
            }
            Page(next) => {
                g.offset = if next {
                    g.next_offset.unwrap_or(g.offset)
                } else {
                    g.offset.saturating_sub(g.limit)
                }
            }
            Limit(limit) => {
                g.limit = limit.clamp(1, 500);
                g.offset = 0;
            }
            _ => {}
        }
        let id = t.id;
        if online {
            self.db_reload(id)
        } else {
            Task::none()
        }
    }

    fn db_run(&mut self, explain: bool) -> Task<Message> {
        let Some(client) = self.state.client.clone() else {
            return Task::none();
        };
        let db = &mut self.state.db;
        let selected = db.target.clone();
        let Some(t) = db.tab_mut().filter(|t| t.kind == DbTabKind::Sql && !t.busy) else {
            return Task::none();
        };
        if t.target.is_none() {
            t.target = selected;
        }
        let Some(target) = t.target.clone() else {
            t.error = Some("请选择连接".into());
            return Task::none();
        };
        let sql = editor_text(&t.sql);
        if sql.trim().is_empty() {
            return Task::none();
        }
        let id = t.id;
        let target = request_target(&target, &t.workspace);
        let request = if explain {
            let mut body = target;
            body["sql"] = json!(sql);
            body
        } else {
            payload(&target, &sql, 500, 0)
        };
        t.busy = true;
        t.error = None;
        work(
            move || {
                if explain {
                    client.db_explain(&request)
                } else {
                    client.db_query(&request)
                }
            },
            move |r| DbMessage::SqlLoaded(id, sql.clone(), explain, r),
        )
    }

    fn db_export(&mut self) -> Task<Message> {
        let Some(client) = self.state.client.clone() else {
            return Task::none();
        };
        let db = &mut self.state.db;
        let Some(path) = db.export_path.take().filter(|s| !s.trim().is_empty()) else {
            return Task::none();
        };
        let Some(t) = db.tab() else {
            return Task::none();
        };
        let Some(target) = &t.target else {
            return Task::none();
        };
        let sql = if t.executed_sql.is_empty() {
            editor_text(&t.sql)
        } else {
            t.executed_sql.clone()
        };
        if sql.trim().is_empty() {
            db.error = Some("没有可导出的 SQL".into());
            return Task::none();
        }
        let mut request = request_target(target, &t.workspace);
        request["sql"] = json!(sql);
        request["output_path"] = json!(path.trim());
        work(move || client.db_export_xlsx(&request), DbMessage::Exported)
    }

    fn db_preview(&mut self) {
        let db = &mut self.state.db;
        let Some(t) = db.tab() else {
            return;
        };
        if t.busy || t.grid.editing.is_some() || t.kind != DbTabKind::Table {
            return;
        }
        match t
            .grid
            .statements(t.dialect(&db.connections), &t.schema, &t.table)
        {
            Ok(statements) if !statements.is_empty() => {
                db.commit = Some(DbCommit {
                    tab: t.id,
                    statements,
                    prod: t
                        .connection(&db.connections)
                        .is_some_and(|c| c.env == "prod"),
                    confirmed: false,
                });
                db.error = None;
            }
            Err(e) => db.error = Some(e.to_string()),
            _ => {}
        }
    }

    fn db_commit(&mut self) -> Task<Message> {
        let db = &mut self.state.db;
        let Some(commit) = db.commit.as_ref().filter(|c| !c.prod || c.confirmed) else {
            return Task::none();
        };
        let Some(client) = self.state.client.clone() else {
            db.error = Some("内核未连接，未提交任何写入".into());
            return Task::none();
        };
        let Some(t) = db
            .tabs
            .iter_mut()
            .find(|t| t.id == commit.tab && !t.busy && t.grid.editable())
        else {
            return Task::none();
        };
        let Some(target) = t.target.clone() else {
            return Task::none();
        };
        if let DbTarget::Saved(_) = target {
            let Some(current) = t.connection(&db.connections) else {
                return Task::none();
            };
            if current.read_only || (current.env == "prod") != commit.prod {
                db.commit = None;
                db.error = Some("连接权限或环境已变更，请重新确认".into());
                return Task::none();
            }
        }
        let request = request_target(&target, &t.workspace);
        t.busy = true;
        let commit = db.commit.take().unwrap();
        Task::perform(
            async move {
                let id = commit.tab;
                let result = tokio::task::spawn_blocking(move || {
                    let mut body = request;
                    body["confirm_prod"] = json!(commit.prod && commit.confirmed);
                    for (index, statement) in commit.statements.iter().enumerate() {
                        body["sql"] = json!(statement);
                        match client.db_execute(&body) {
                            Ok(v) if v["ok"].as_bool() != Some(false) && v["error"].is_null() => {}
                            Ok(v) => return Err((index, v.to_string())),
                            Err(e) => return Err((index, e.to_string())),
                        }
                    }
                    Ok(commit.statements.len())
                })
                .await
                .unwrap_or_else(|e| Err((0, e.to_string())));
                (id, result)
            },
            |(id, r)| Message::Db(DbMessage::Committed(id, r)),
        )
    }

    fn db_copy(&mut self, mode: DbCopy) -> Task<Message> {
        let db = &self.state.db;
        let Some(t) = db.tab() else {
            return Task::none();
        };
        let Some(selection) = t.grid.selection else {
            return Task::none();
        };
        let row = selection.row();
        let pairs = row.map(|r| t.grid.row_pairs(r)).unwrap_or_default();
        let value = row
            .zip(selection.column())
            .and_then(|(r, c)| t.grid.value(r, c));
        let text = match mode {
            DbCopy::Cell => value.map(value_text).unwrap_or_default(),
            DbCopy::Tsv => pairs
                .iter()
                .map(|(_, v)| {
                    let text = value_text(v);
                    if text.contains(['\t', '\n', '\r', '"']) {
                        format!("\"{}\"", text.replace('"', "\"\""))
                    } else {
                        text
                    }
                })
                .collect::<Vec<_>>()
                .join("\t"),
            DbCopy::Insert if !t.table.is_empty() && !pairs.is_empty() => {
                let values: Vec<_> = pairs
                    .into_iter()
                    .filter(|(name, _)| {
                        t.grid
                            .columns
                            .iter()
                            .any(|c| &c.name == name && !c.generated)
                    })
                    .collect();
                match build_insert(t.dialect(&db.connections), &t.schema, &t.table, &values) {
                    Ok(sql) => format!("{sql};"),
                    Err(e) => return self.notify_toast(e.to_string(), true),
                }
            }
            DbCopy::Insert => return Task::none(),
            DbCopy::Json => pretty_db_value(value, pairs),
            DbCopy::Ai => {
                let name = selection
                    .column()
                    .and_then(|i| t.grid.columns.get(i))
                    .map(|c| c.name.as_str())
                    .unwrap_or("全部列");
                let source = t.target.as_ref().map_or("未绑定", DbTarget::label);
                let where_at = row
                    .map(|r| format!(" · R{}", t.grid.offset + r + 1))
                    .unwrap_or_default();
                let data = if let DbSelection::Column(c) = selection {
                    let values: Vec<_> = (0..t.grid.row_count())
                        .filter_map(|r| t.grid.value(r, c))
                        .collect();
                    serde_json::to_string_pretty(&values).unwrap_or_default()
                } else {
                    pretty_db_value(value, pairs)
                };
                let context = format!(
                    "DB Studio · {source} · {} · {name}{where_at}\n{data}",
                    t.title
                );
                self.state.code_chat.open = true;
                let draft = &self.state.code_chat.draft;
                self.state.set_code_chat_draft(if draft.is_empty() {
                    context
                } else {
                    format!("{draft}\n\n{context}")
                });
                return self.notify_toast("已将选区加入 AI 草稿，尚未发送", false);
            }
        };
        self.update(Message::CopyToClipboard(text, "已复制数据库选区".into()))
    }

    fn db_save_connection(&mut self, save: bool) -> Task<Message> {
        let db = &mut self.state.db;
        let (Some(client), Some(d)) = (self.state.client.clone(), db.drawer.as_ref()) else {
            return Task::none();
        };
        if db.connection_busy {
            return Task::none();
        }
        let mut request =
            json!({"name":d.name.trim(),"driver":d.driver,"env":d.env,"read_only":d.read_only});
        if !db.workspace.is_empty() {
            request["workspace_root"] = json!(db.workspace);
        }
        if d.driver == "sqlite" {
            request["file_path"] = json!(d.file.trim());
        } else {
            if !d.port.trim().is_empty() {
                let Ok(port) = d.port.trim().parse::<u16>() else {
                    db.error = Some("端口无效".into());
                    return Task::none();
                };
                if port == 0 {
                    db.error = Some("端口无效".into());
                    return Task::none();
                }
                request["port"] = json!(port);
            }
            request["host"] = json!(d.host.trim());
            request["database"] = json!(d.database.trim());
            request["username"] = json!(d.user.trim());
            request["password"] = json!(d.password);
            request["ssl_mode"] = json!("preferred");
        }
        db.connection_busy = true;
        db.error = None;
        db.notice = None;
        work(
            move || {
                if save {
                    client.db_save_connection(&request)
                } else {
                    client.db_test_connection(&request)
                }
            },
            move |r| DbMessage::ConnectionDone(save, r),
        )
    }

    fn db_actions(&mut self, result: Result<Value, String>) -> Task<Message> {
        self.state.db.action_polling = false;
        let Ok(raw) = result else {
            return Task::none();
        };
        let mut tasks = vec![];
        if let Some(actions) = raw["actions"].as_array() {
            for a in actions {
                let p = &a["params"];
                let kind = a["action"].as_str().unwrap_or_default();
                if !matches!(kind, "focus_view" | "show_query") {
                    continue;
                }
                self.state.active_dock = ActiveDock::Database;
                let target = p["connection_id"]
                    .as_str()
                    .map(|id| DbTarget::Saved(id.into()))
                    .or_else(|| {
                        p["sqlite_path"]
                            .as_str()
                            .map(|path| DbTarget::File(path.into()))
                    });
                if let Some(target) = target {
                    tasks.push(self.update_db(DbMessage::Target(target)));
                }
                if self.state.db.connections.is_empty() {
                    tasks.push(self.update_db(DbMessage::Connections));
                }
                if kind == "show_query" {
                    let db = &mut self.state.db;
                    let id = db.open(
                        DbTabKind::Ai,
                        "AI 查询".into(),
                        String::new(),
                        String::new(),
                    );
                    let t = db.tab_by_id(id).unwrap();
                    t.executed_sql = p["sql"].as_str().unwrap_or_default().into();
                    t.sql = text_editor::Content::with_text(&t.executed_sql);
                    match serde_json::from_value(p["result"].clone()) {
                        Ok(page) => t.grid.load(page, None),
                        Err(e) => t.error = Some(e.to_string()),
                    }
                } else if let Some(table) = p["table"].as_str() {
                    let (schema, table) = if let Some(s) = p["schema"].as_str() {
                        (
                            s,
                            table
                                .strip_prefix(s)
                                .and_then(|t| t.strip_prefix('.'))
                                .unwrap_or(table),
                        )
                    } else if let Some(pair) = table.split_once('.') {
                        pair
                    } else {
                        (self.state.db.selected_schema.as_str(), table)
                    };
                    let (schema, table) = (schema.to_owned(), table.to_owned());
                    if !schema.is_empty() {
                        tasks.push(self.update_db(DbMessage::Schema(schema.clone())));
                    }
                    tasks.push(self.db_open_table(
                        schema,
                        table,
                        DbTabKind::Table,
                        Some(p.clone()),
                    ));
                } else if let Some(t) = self.state.db.tab_mut() {
                    let offset = if p["row"].is_null() && p["offset"].is_null() {
                        t.grid.offset
                    } else {
                        focus_offset(p, t.grid.limit)
                    };
                    t.focus = Some(p.clone());
                    if t.kind == DbTabKind::Table
                        && !t.busy
                        && t.grid.editing.is_none()
                        && t.grid.changes() == 0
                        && offset != t.grid.offset
                    {
                        t.grid.offset = offset;
                        let id = t.id;
                        tasks.push(self.db_reload(id));
                    } else {
                        tasks.push(focus_grid(t));
                    }
                }
            }
        }
        if let Some(seq) = raw["latest_seq"].as_u64() {
            self.state.db.action_seq = self.state.db.action_seq.max(seq);
        }
        Task::batch(tasks)
    }
}

fn focus_offset(focus: &Value, limit: usize) -> usize {
    focus["offset"]
        .as_u64()
        .or_else(|| {
            focus["row"]
                .as_u64()
                .map(|n| n.saturating_sub(1) / limit as u64 * limit as u64)
        })
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(0)
}

fn editor_text(content: &text_editor::Content) -> String {
    let mut text = content.text();
    if text.ends_with('\n') {
        text.pop();
    }
    text
}

fn pretty_db_value(value: Option<&Value>, pairs: Vec<(String, Value)>) -> String {
    let data = value
        .cloned()
        .unwrap_or_else(|| Value::Object(pairs.into_iter().collect()));
    serde_json::to_string_pretty(&data).unwrap_or_default()
}
