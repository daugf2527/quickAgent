use crate::kernel::{DbApiPage, DbDialect, build_delete, build_insert, build_update, build_where};
use iced::widget::text_editor;
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct DbConnection {
    pub id: String,
    pub name: String,
    pub driver: String,
    pub env: String,
    pub read_only: bool,
    pub database: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct DbColumn {
    pub name: String,
    #[serde(rename = "type")]
    pub data_type: String,
    pub nullable: bool,
    pub primary_key: bool,
    pub generated: bool,
    pub default: Option<Value>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DbTarget {
    Saved(String),
    File(String),
}

impl DbTarget {
    pub fn payload(&self) -> Value {
        match self {
            Self::Saved(id) => json!({"connection_id":id}),
            Self::File(path) => json!({"sqlite_path":path}),
        }
    }

    pub fn label(&self) -> &str {
        match self {
            Self::Saved(id) | Self::File(id) => id,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DbTabKind {
    Table,
    Sql,
    Structure,
    Ai,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DbSelection {
    Cell(usize, usize),
    Row(usize),
    Column(usize),
}

impl DbSelection {
    pub fn row(self) -> Option<usize> {
        match self {
            Self::Cell(r, _) | Self::Row(r) => Some(r),
            _ => None,
        }
    }
    pub fn column(self) -> Option<usize> {
        match self {
            Self::Cell(_, c) | Self::Column(c) => Some(c),
            _ => None,
        }
    }
    pub fn contains(self, r: usize, c: usize) -> bool {
        self.row().is_none_or(|row| row == r) && self.column().is_none_or(|col| col == c)
    }
}

#[derive(Clone, Debug, Default)]
pub struct DbFilter {
    pub column: String,
    pub op: String,
    pub value: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct DbStructure {
    pub columns: Vec<DbColumn>,
    pub ddl: Option<String>,
    pub indexes: Vec<Value>,
}

#[derive(Debug)]
pub struct DbGrid {
    pub columns: Vec<DbColumn>,
    pub rows: Vec<Vec<Value>>,
    pub offset: usize,
    pub limit: usize,
    pub next_offset: Option<usize>,
    pub total: Option<usize>,
    pub selection: Option<DbSelection>,
    pub col_widths: Vec<f32>,
    pub row_height: f32,
    pub sort: Option<(usize, bool)>,
    pub filter: DbFilter,
    pub applied_filter: Option<DbFilter>,
    pub read_only_reason: Option<String>,
    pub dirty_cells: BTreeMap<(usize, usize), Value>,
    pub pending_deletes: BTreeSet<usize>,
    pub pending_inserts: Vec<BTreeMap<usize, Value>>,
    pub editing: Option<(usize, usize, text_editor::Content)>,
    pub show_inspector: bool,
    pub needs_reload: bool,
}

impl Default for DbGrid {
    fn default() -> Self {
        Self {
            columns: vec![],
            rows: vec![],
            offset: 0,
            limit: 50,
            next_offset: None,
            total: None,
            selection: None,
            col_widths: vec![],
            row_height: 32.0,
            sort: None,
            filter: DbFilter {
                op: "=".into(),
                ..DbFilter::default()
            },
            applied_filter: None,
            read_only_reason: Some("查询结果仅供浏览".into()),
            dirty_cells: BTreeMap::new(),
            pending_deletes: BTreeSet::new(),
            pending_inserts: vec![],
            editing: None,
            show_inspector: true,
            needs_reload: false,
        }
    }
}

impl DbGrid {
    pub fn load(&mut self, page: DbApiPage, columns: Option<Vec<DbColumn>>) {
        let first_load = self.columns.is_empty();
        self.columns = columns.unwrap_or(page.columns);
        self.rows = page.rows;
        self.next_offset = page.next_offset;
        self.total = page.total.or(self.total);
        self.selection = None;
        self.needs_reload = false;
        if first_load || self.col_widths.len() != self.columns.len() {
            self.reset_widths();
        }
    }
    fn natural_width(&self, i: usize) -> f32 {
        fn units(s: &str) -> usize {
            s.lines()
                .map(|line| line.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum())
                .max()
                .unwrap_or(0)
        }
        let sample = self
            .rows
            .iter()
            .take(20)
            .filter_map(|r| r.get(i))
            .map(|value| units(&value_text(value)))
            .max()
            .unwrap_or(0);
        units(&self.columns[i].name).max(sample) as f32 * 7.0 + 38.0
    }
    pub fn reset_widths(&mut self) {
        self.col_widths = (0..self.columns.len())
            .map(|i| self.natural_width(i).clamp(72.0, 360.0))
            .collect();
    }
    pub fn resize_column(&mut self, i: usize, delta: f32) {
        if let Some(w) = self.col_widths.get_mut(i) {
            *w = (*w + delta).clamp(56.0, 900.0);
        }
    }
    pub fn autofit_column(&mut self, i: usize) {
        if i < self.col_widths.len() {
            self.col_widths[i] = self.natural_width(i).clamp(56.0, 900.0);
        }
    }
    pub fn resize_row_height(&mut self, delta: f32) {
        self.set_row_density(self.row_height + delta);
    }
    pub fn set_row_density(&mut self, px: f32) {
        self.row_height = px.clamp(24.0, 160.0);
    }
    pub fn row_count(&self) -> usize {
        self.rows.len() + self.pending_inserts.len()
    }
    pub fn value(&self, r: usize, c: usize) -> Option<&Value> {
        if r < self.rows.len() {
            self.dirty_cells
                .get(&(r, c))
                .or_else(|| self.rows.get(r)?.get(c))
        } else {
            self.pending_inserts.get(r - self.rows.len())?.get(&c)
        }
    }
    pub fn editable(&self) -> bool {
        self.read_only_reason.is_none() && !self.needs_reload
    }
    pub fn changes(&self) -> usize {
        self.dirty_cells.len() + self.pending_inserts.len() + self.pending_deletes.len()
    }
    pub fn discard(&mut self) {
        self.editing = None;
        self.dirty_cells.clear();
        self.pending_inserts.clear();
        self.pending_deletes.clear();
        if self
            .selection
            .and_then(DbSelection::row)
            .is_some_and(|r| r >= self.rows.len())
        {
            self.selection = None;
        }
    }
    pub fn set_value(&mut self, r: usize, c: usize, value: Value) {
        if r < self.rows.len() {
            if self.rows[r].get(c) == Some(&value) {
                self.dirty_cells.remove(&(r, c));
            } else {
                self.dirty_cells.insert((r, c), value);
            }
        } else if let Some(insert) = self.pending_inserts.get_mut(r - self.rows.len()) {
            insert.insert(c, value);
        }
    }
    pub fn where_clause(&self, dialect: DbDialect) -> anyhow::Result<String> {
        let Some(filter) = &self.applied_filter else {
            return Ok(String::new());
        };
        let column = self
            .columns
            .iter()
            .find(|c| c.name == filter.column)
            .ok_or_else(|| anyhow::anyhow!("筛选列不存在"))?;
        let value = if filter.op == "LIKE" {
            Value::String(filter.value.clone())
        } else {
            parse_cell(&filter.value, &column.data_type)
        };
        Ok(format!(
            " WHERE {}",
            build_where(dialect, &filter.column, &filter.op, Some(&value))?
        ))
    }
    pub fn row_pairs(&self, r: usize) -> Vec<(String, Value)> {
        self.columns
            .iter()
            .enumerate()
            .filter_map(|(i, col)| Some((col.name.clone(), self.value(r, i)?.clone())))
            .collect()
    }
    pub fn statements(
        &self,
        d: DbDialect,
        schema: &str,
        table: &str,
    ) -> anyhow::Result<Vec<String>> {
        anyhow::ensure!(self.editable(), "当前表不能写入");
        let keys = |r: usize| -> anyhow::Result<Vec<(String, Value)>> {
            self.columns
                .iter()
                .enumerate()
                .filter(|(_, c)| c.primary_key)
                .map(|(i, c)| {
                    let value = self
                        .rows
                        .get(r)
                        .and_then(|row| row.get(i))
                        .filter(|v| !v.is_null())
                        .ok_or_else(|| anyhow::anyhow!("原始主键缺失或为空，不能安全写入"))?;
                    Ok((c.name.clone(), value.clone()))
                })
                .collect()
        };
        let mut updates: BTreeMap<usize, Vec<_>> = BTreeMap::new();
        for (&(r, c), value) in &self.dirty_cells {
            if !self.pending_deletes.contains(&r) {
                updates
                    .entry(r)
                    .or_default()
                    .push((self.columns[c].name.clone(), value.clone()));
            }
        }
        let mut result = vec![];
        for (r, changes) in updates {
            result.push(build_update(d, schema, table, &changes, &keys(r)?)?);
        }
        for &r in &self.pending_deletes {
            result.push(build_delete(d, schema, table, &keys(r)?)?);
        }
        for values in &self.pending_inserts {
            let values = values
                .iter()
                .map(|(&c, v)| (self.columns[c].name.clone(), v.clone()))
                .collect::<Vec<_>>();
            result.push(build_insert(d, schema, table, &values)?);
        }
        Ok(result)
    }
}

#[derive(Debug)]
pub struct DbTab {
    pub id: u64,
    pub kind: DbTabKind,
    pub title: String,
    pub target: Option<DbTarget>,
    pub workspace: String,
    pub schema: String,
    pub table: String,
    pub grid: DbGrid,
    pub sql: text_editor::Content,
    pub executed_sql: String,
    pub explain: Option<String>,
    pub structure: Option<DbStructure>,
    pub busy: bool,
    pub error: Option<String>,
    pub focus: Option<Value>,
}

impl DbTab {
    pub fn dialect(&self, connections: &[DbConnection]) -> DbDialect {
        DbDialect::from_driver(
            self.connection(connections)
                .map_or("sqlite", |c| c.driver.as_str()),
        )
    }
    pub fn connection<'a>(&self, connections: &'a [DbConnection]) -> Option<&'a DbConnection> {
        match &self.target {
            Some(DbTarget::Saved(id)) => connections.iter().find(|c| &c.id == id),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub enum DbFilterField {
    Column,
    Operator,
    Value,
}
#[derive(Clone, Copy, Debug)]
pub enum DbCopy {
    Cell,
    Tsv,
    Insert,
    Json,
    Ai,
}
#[derive(Clone, Copy, Debug)]
pub enum DbResize {
    Column(usize),
    RowHeight,
}
#[derive(Clone, Copy, Debug)]
pub enum DbConnectionField {
    Name,
    Driver,
    Env,
    File,
    Host,
    Port,
    Database,
    User,
    Password,
}

#[derive(Default)]
pub struct DbConnectionDraft {
    pub name: String,
    pub driver: String,
    pub env: String,
    pub file: String,
    pub host: String,
    pub port: String,
    pub database: String,
    pub user: String,
    pub password: String,
    pub read_only: bool,
}

pub struct DbCommit {
    pub tab: u64,
    pub statements: Vec<String>,
    pub prod: bool,
    pub confirmed: bool,
}

#[derive(Default)]
pub struct DbStudioState {
    pub connections: Vec<DbConnection>,
    pub target: Option<DbTarget>,
    pub workspace: String,
    pub selected_schema: String,
    pub schemas: Vec<String>,
    pub schema_menu_open: bool,
    pub tables: Vec<String>,
    pub search: String,
    pub tabs: Vec<DbTab>,
    pub active_tab: Option<u64>,
    pub next_tab: u64,
    pub query_history: VecDeque<String>,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub action_seq: u64,
    pub action_polling: bool,
    pub drawer: Option<DbConnectionDraft>,
    pub connection_busy: bool,
    pub commit: Option<DbCommit>,
    pub export_path: Option<String>,
    pub pointer: (f32, f32),
    pub drag: Option<(u64, DbResize, f32)>,
}

impl DbStudioState {
    pub fn tab(&self) -> Option<&DbTab> {
        self.tabs.iter().find(|t| Some(t.id) == self.active_tab)
    }
    pub fn tab_mut(&mut self) -> Option<&mut DbTab> {
        self.tabs.iter_mut().find(|t| Some(t.id) == self.active_tab)
    }
    pub fn tab_by_id(&mut self, id: u64) -> Option<&mut DbTab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }
    pub fn open(&mut self, kind: DbTabKind, title: String, schema: String, table: String) -> u64 {
        self.next_tab += 1;
        let id = self.next_tab;
        self.tabs.push(DbTab {
            id,
            kind,
            title,
            schema,
            table,
            target: self.target.clone(),
            workspace: self.workspace.clone(),
            grid: DbGrid::default(),
            sql: text_editor::Content::new(),
            executed_sql: String::new(),
            explain: None,
            structure: None,
            busy: false,
            error: None,
            focus: None,
        });
        self.active_tab = Some(id);
        id
    }
}

#[derive(Clone, Debug)]
pub enum DbMessage {
    Enter(Option<String>),
    Connections,
    ConnectionsLoaded(Result<Value, String>),
    Target(DbTarget),
    Schema(String),
    ToggleSchemaMenu,
    Catalog,
    CatalogLoaded(
        DbTarget,
        String,
        String,
        Result<(Vec<String>, String, Vec<String>), String>,
    ),
    Search(String),
    Drawer(bool),
    Field(DbConnectionField, String),
    ReadOnly(bool),
    SaveConnection(bool),
    ConnectionDone(bool, Result<Value, String>),
    Open(String, DbTabKind),
    NewSql,
    Activate(u64),
    Close(u64),
    TableLoaded(
        u64,
        Result<(String, DbStructure, Option<DbApiPage>), String>,
    ),
    PageLoaded(u64, Result<DbApiPage, String>),
    Select(DbSelection),
    Sort(usize),
    Density(f32),
    Fit(usize),
    ResetWidths,
    BeginResize(DbResize),
    Pointer(f32, f32),
    EndResize,
    Filter(DbFilterField, String),
    ApplyFilter(bool),
    Page(bool),
    Reload,
    Limit(usize),
    Inspector,
    Copy(DbCopy),
    EditCell,
    EditAction(text_editor::Action),
    SaveCell(bool),
    AddRow,
    DeleteRow,
    Discard,
    Preview,
    ConfirmProd(bool),
    CancelDialog,
    Commit,
    Committed(u64, Result<usize, (usize, String)>),
    SqlAction(text_editor::Action),
    History(String),
    Run(bool),
    SqlLoaded(u64, String, bool, Result<Value, String>),
    ExportDialog,
    ExportPath(String),
    Export,
    Exported(Result<Value, String>),
    ActionPoll(Result<Value, String>),
    Shortcut,
}

pub fn value_text(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => "NULL".into(),
        other => other.to_string(),
    }
}

pub fn parse_cell(input: &str, data_type: &str) -> Value {
    let ty = data_type.to_ascii_lowercase();
    if [
        "int", "numeric", "decimal", "float", "real", "double", "bool", "json",
    ]
    .iter()
    .any(|hint| ty.contains(hint))
    {
        if let Ok(value) = serde_json::from_str(input) {
            return value;
        }
    }
    Value::String(input.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patches_use_original_composite_keys_and_discard_restores_cells() {
        let columns = serde_json::from_value(json!([
            {"name":"tenant","primary_key":true},
            {"name":"id","primary_key":true},
            {"name":"body","nullable":true}
        ]))
        .unwrap();
        let mut grid = DbGrid::default();
        grid.load(
            DbApiPage {
                columns,
                rows: vec![
                    vec![json!(7), json!(3), json!("old")],
                    vec![json!(7), json!(4), json!("drop")],
                ],
                ..Default::default()
            },
            None,
        );
        grid.read_only_reason = None;
        grid.set_value(0, 1, json!(9));
        grid.set_value(0, 2, Value::Null);
        grid.pending_deletes.insert(1);
        grid.pending_inserts
            .push(BTreeMap::from([(0, json!(7)), (1, json!(5))]));
        let statements = grid
            .statements(DbDialect::Postgres, "app", "records")
            .unwrap();
        assert_eq!(statements.len(), 3);
        assert!(statements[0].ends_with(r#"WHERE "tenant" = 7 AND "id" = 3"#));
        assert!(statements[0].contains(r#""body" = NULL"#));
        assert!(statements[1].ends_with(r#"WHERE "tenant" = 7 AND "id" = 4"#));
        assert!(statements[2].ends_with("VALUES (7, 5)"));
        grid.discard();
        assert_eq!(grid.changes(), 0);
        assert_eq!(grid.value(0, 2), Some(&json!("old")));
    }

    #[test]
    fn resizing_clamps_and_fit_restores_content_width() {
        let mut grid = DbGrid::default();
        grid.load(
            DbApiPage {
                columns: vec![DbColumn {
                    name: "name".into(),
                    ..Default::default()
                }],
                rows: vec![vec![json!("示例名称")]],
                ..Default::default()
            },
            None,
        );
        let natural = grid.col_widths[0];
        grid.resize_column(0, 2000.0);
        assert_eq!(grid.col_widths[0], 900.0);
        grid.resize_column(0, -2000.0);
        assert_eq!(grid.col_widths[0], 56.0);
        grid.autofit_column(0);
        assert_eq!(grid.col_widths[0], natural);
        grid.resize_row_height(2000.0);
        assert_eq!(grid.row_height, 160.0);
        grid.resize_row_height(-2000.0);
        assert_eq!(grid.row_height, 24.0);
    }
}
