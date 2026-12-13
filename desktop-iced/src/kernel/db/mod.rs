use super::KernelClient;
use crate::state::{DbBrowseMetadata, DbBrowsePosition, DbColumn, DbStructure};
use anyhow::{Context, Result, bail};
use reqwest::Method;
use serde::Deserialize;
use serde_json::Value;

mod mutations;
mod workspace_detect;
#[cfg(test)]
mod tests;

#[allow(unused_imports)]
pub use mutations::{
    DbLargeCellQuery, build_commit_rollback_sql, build_delete, build_insert, build_order_by,
    build_update, build_where, db_large_cell_query,
};
#[allow(unused_imports)]
pub use workspace_detect::{
    DetectedDbProfile, detect_workspace_db_configs, format_unix_timestamp_hint,
};
#[allow(unused_imports)]
use mutations::BrowseLob;
#[cfg(test)]
#[allow(unused_imports)]
use mutations::*;

const DB_API: &str = "/agent/skill-packages/db/local-api/api/";

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct DbApiPage {
    pub columns: Vec<crate::state::DbColumn>,
    pub rows: Vec<Vec<Value>>,
    pub next_offset: Option<usize>,
    #[serde(alias = "total_rows", alias = "total_count")]
    pub total: Option<usize>,
}

#[derive(Clone, Debug)]
pub struct DbCatalogObject {
    pub name: String,
    pub kind: Option<String>,
    pub estimated_rows: Option<usize>,
}

impl DbCatalogObject {
    fn parse(value: &Value) -> Option<Self> {
        Some(Self {
            name: value
                .as_str()
                .or_else(|| value["name"].as_str())?
                .to_owned(),
            kind: value["kind"].as_str().map(str::to_owned),
            estimated_rows: db_row_count(&value["estimated_rows"]),
        })
    }
}

pub fn db_row_count(value: &Value) -> Option<usize> {
    value
        .as_u64()
        .and_then(|n| usize::try_from(n).ok())
        .or_else(|| value.as_str()?.parse().ok())
}

impl KernelClient {
    pub fn db_list_connections(&self, workspace: &str) -> Result<Value> {
        let workspace = urlencoding::encode(workspace);
        self.get_json(
            &format!("{DB_API}connections?workspace_root={workspace}"),
            false,
        )
    }
    pub fn db_test_connection(&self, payload: &Value) -> Result<Value> {
        self.send_json(
            Method::POST,
            &format!("{DB_API}connections/test"),
            payload,
            false,
        )
    }
    pub fn db_save_connection(&self, payload: &Value) -> Result<Value> {
        self.send_json(
            Method::POST,
            &format!("{DB_API}connections"),
            payload,
            false,
        )
    }
    pub fn db_schema(
        &self,
        target: &Value,
        schema: Option<&str>,
        table: Option<&str>,
    ) -> Result<Value> {
        let mut url = reqwest::Url::parse(&format!("{}{}schema", self.base_url, DB_API))?;
        for (key, value) in target.as_object().into_iter().flatten() {
            if let Some(s) = value.as_str() {
                url.query_pairs_mut().append_pair(key, s);
            }
        }
        if let Some(schema) = schema {
            url.query_pairs_mut().append_pair("schema", schema);
        }
        if let Some(table) = table {
            url.query_pairs_mut().append_pair("table", table);
        }
        if table.is_some() {
            url.query_pairs_mut().append_pair("include_ddl", "true");
        }
        let response = self.http()?.get(url).send()?;
        let status = response.status();
        let text = response.text()?;
        if !status.is_success() {
            bail!("DB schema HTTP {status}: {text}");
        }
        serde_json::from_str(&text).context("invalid DB schema response")
    }
    pub fn db_schemas(&self, target: &Value) -> Result<(Vec<String>, String)> {
        let (schemas, default) = self.db_schema_list(target, None, "schemas", |item| {
            item.as_str().map(str::to_owned)
        })?;
        let default = default
            .or_else(|| schemas.first().cloned())
            .unwrap_or_default();
        Ok((schemas, default))
    }

    pub fn db_tables(&self, target: &Value, schema: &str) -> Result<Vec<DbCatalogObject>> {
        let (tables, _) =
            self.db_schema_list(target, Some(schema), "tables", DbCatalogObject::parse)?;
        Ok(tables)
    }

    fn db_schema_list<T>(
        &self,
        target: &Value,
        schema: Option<&str>,
        key: &str,
        parse: impl Fn(&Value) -> Option<T>,
    ) -> Result<(Vec<T>, Option<String>)> {
        let mut output = Vec::new();
        let mut default_schema = None;
        let mut offset = 0u64;
        for _ in 0..20 {
            let mut args = target.clone();
            args["offset"] = Value::String(offset.to_string());
            args["limit"] = Value::String("500".into());
            let page = self.db_schema(&args, schema, None)?;
            if offset == 0 {
                default_schema = page["default_schema"].as_str().map(str::to_owned);
            }
            if let Some(items) = page[key].as_array() {
                output.extend(items.iter().filter_map(&parse));
            }
            match page["next_offset"].as_u64() {
                Some(next) if next > offset => offset = next,
                _ => break,
            }
        }
        Ok((output, default_schema))
    }
    pub fn db_cancel_query(&self, query: &str) -> Result<Value> {
        self.send_json(
            Method::POST,
            &format!("{DB_API}query/cancel"),
            &serde_json::json!({"diagnostic_id":query,"allow_early":true}),
            false,
        )
    }

    pub fn db_query(&self, payload: &Value) -> Result<Value> {
        self.db_post_traced(&format!("{DB_API}query"), "query", payload)
    }
    pub fn db_execute(&self, payload: &Value) -> Result<Value> {
        self.db_post_traced(&format!("{DB_API}execute"), "execute", payload)
    }
    pub fn db_explain(&self, payload: &Value) -> Result<Value> {
        self.db_post_traced(&format!("{DB_API}explain"), "explain", payload)
    }
    pub fn db_export_xlsx(&self, payload: &Value) -> Result<Value> {
        self.send_json(
            Method::POST,
            &format!("{DB_API}xlsx/export"),
            payload,
            false,
        )
    }
    pub fn plugin_studio_actions(&self, plugin_id: &str, after_seq: u64) -> Result<Value> {
        let url = format!(
            "{}/agent/skill-packages/{plugin_id}/studio-actions?after_seq={after_seq}",
            self.base_url
        );
        let response = self.http()?.get(url).send()?;
        let status = response.status();
        let text = response.text()?;
        if !status.is_success() {
            bail!("{plugin_id} studio actions HTTP {status}: {text}");
        }
        serde_json::from_str(&text)
            .with_context(|| format!("invalid {plugin_id} studio action response"))
    }
    pub fn db_studio_actions(&self, after_seq: u64) -> Result<Value> {
        self.plugin_studio_actions("db", after_seq)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DbDialect {
    Sqlite,
    Mysql,
    Postgres,
}
impl DbDialect {
    pub fn from_driver(driver: &str) -> Self {
        match driver.to_ascii_lowercase().as_str() {
            "mysql" | "mariadb" => Self::Mysql,
            "postgres" | "postgresql" => Self::Postgres,
            _ => Self::Sqlite,
        }
    }
    pub fn qualified_table(self, schema: &str, table: &str) -> String {
        let name = self.quote_identifier(table);
        if schema.is_empty() {
            name
        } else {
            format!("{}.{name}", self.quote_identifier(schema))
        }
    }

    pub fn quote_identifier(self, name: &str) -> String {
        match self {
            Self::Mysql => format!("`{}`", name.replace('`', "``")),
            _ => format!("\"{}\"", name.replace('"', "\"\"")),
        }
    }
}
const DB_PREVIEW_BYTES: usize = 1024;
const DB_PREVIEW_PREFIX: usize = 256;
pub const DB_POINT_READ_BYTES: usize = 64 * 1024;

#[derive(Clone, Copy)]
pub(super) struct BrowseOrder {
    column: usize,
    descending: bool,
}

#[derive(Clone, Copy)]
pub(super) enum BrowseInteger {
    Signed,
    Unsigned,
}

impl BrowseInteger {
    fn bind(self, value: &Value) -> Option<Value> {
        // The API sends integers outside the JSON safe range as decimal strings.
        match self {
            Self::Signed => value
                .as_i64()
                .or_else(|| value.as_str()?.parse().ok())
                .map(Value::from),
            Self::Unsigned => value
                .as_u64()
                .or_else(|| value.as_str()?.parse().ok())
                .map(Value::from),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum BrowseKey {
    Integer(BrowseInteger),
    Text,
    Char,
    Uuid,
    Date,
    Time,
    Timestamp,
    TimestampTz,
}

impl BrowseKey {
    fn postgres(column: &DbColumn) -> Option<Self> {
        if column.nullable {
            return None;
        }
        let ty = column.data_type.as_str();
        Some(match ty {
            "smallint" | "integer" | "bigint" => Self::Integer(BrowseInteger::Signed),
            "text" => Self::Text,
            "uuid" => Self::Uuid,
            "date" => Self::Date,
            _ => match ty.split('(').next()? {
                "character varying" if !ty.ends_with(']') => Self::Text,
                "character" if !ty.ends_with(']') => Self::Char,
                "time" | "time without time zone" if !ty.ends_with(" with time zone") => {
                    Self::Time
                }
                "timestamp" | "timestamp with time zone" | "timestamp without time zone" => {
                    if ty.ends_with(" with time zone") {
                        Self::TimestampTz
                    } else {
                        Self::Timestamp
                    }
                }
                _ => return None,
            },
        })
    }

    fn mysql(column: &DbColumn) -> Option<Self> {
        if column.nullable {
            return None;
        }
        let ty = column.data_type.to_ascii_lowercase();
        Some(match ty.split(['(', ' ']).next()? {
            "date" => Self::Date,
            "time" => Self::Time,
            "datetime" => Self::Timestamp,
            "char" | "varchar" | "tinytext" | "text" | "mediumtext" | "longtext" => Self::Text,
            // TIMESTAMP depends on session time zone.
            _ => Self::Integer(mysql_integer(column)?),
        })
    }

    fn bind(self, value: &Value) -> Option<Value> {
        if let Self::Integer(ty) = self {
            return ty.bind(value);
        }
        let text = value.as_str()?;
        match self {
            Self::Uuid if uuid::Uuid::parse_str(text).is_err() => return None,
            Self::Date | Self::Timestamp | Self::TimestampTz => {
                // Chrono emits signed/extended years outside the ordinary ISO
                // range. Those strings aren't portable SQL date input.
                let year = text.get(..4)?;
                if !year.bytes().all(|b| b.is_ascii_digit())
                    || year == "0000"
                    || text.as_bytes().get(4) != Some(&b'-')
                {
                    return None;
                }
            }
            _ => {}
        }
        Some(value.clone())
    }

    fn placeholder(self, dialect: DbDialect, n: usize) -> String {
        match dialect {
            DbDialect::Postgres => {
                // SQLx sends strings as TEXT, so cast the parameter (not the
                // column) from TEXT. Leave text collation to the column.
                let target = match self {
                    Self::Integer(_) => return format!("${n}::pg_catalog.int8"),
                    Self::Text => return format!("${n}::pg_catalog.text"),
                    Self::Char => "bpchar",
                    Self::Uuid => "uuid",
                    Self::Date => "date",
                    Self::Time => "time",
                    Self::Timestamp => "timestamp",
                    Self::TimestampTz => "timestamptz",
                };
                format!("${n}::pg_catalog.text::pg_catalog.{target}")
            }
            DbDialect::Mysql => match self {
                Self::Date => "CAST(? AS DATE)".into(),
                Self::Time => "CAST(? AS TIME(6))".into(),
                Self::Timestamp => "CAST(? AS DATETIME(6))".into(),
                _ => "?".into(),
            },
            DbDialect::Sqlite => "?".into(),
        }
    }
}

pub struct DbBrowseQuery {
    pub sql: String,
    pub params: Vec<Value>,
    pub api_offset: usize,
    pub postgres_snapshot: bool,
    offset: usize,
    expected_columns: Option<Vec<String>>,
    seek: Vec<(usize, BrowseKey)>,
    projection: Vec<(usize, BrowseLob)>,
    point_key: Option<usize>,
}

pub fn sqlite_rowid_key(meta: &DbBrowseMetadata, structure: &DbStructure) -> Option<usize> {
    if meta.dialect != DbDialect::Sqlite || !meta.is_table || meta.primary_key.len() != 1 {
        return None;
    }
    let mut ddl = structure.ddl.as_deref()?.split_whitespace();
    if !ddl.next()?.eq_ignore_ascii_case("CREATE") || !ddl.next()?.eq_ignore_ascii_case("TABLE") {
        return None;
    }
    let name = &meta.primary_key[0];
    let i = structure.columns.iter().position(|c| {
        c.name == *name && c.primary_key && c.data_type.eq_ignore_ascii_case("integer")
    })?;
    // A true INTEGER PRIMARY KEY rowid alias has no backing PK index. An indexed
    // INTEGER PRIMARY KEY (including the DESC exception) need not reject NULL.
    structure
        .indexes
        .iter()
        .all(|index| {
            index["columns"]
                .as_array()
                .is_some_and(|cols| cols.len() != 1 || cols[0].as_str() != Some(name.as_str()))
        })
        .then_some(i)
}

pub(super) fn mysql_integer(column: &DbColumn) -> Option<BrowseInteger> {
    if column.nullable {
        return None;
    }
    let ty = column.data_type.to_ascii_lowercase();
    let base = ty.split(['(', ' ']).next()?;
    // TINYINT(1) may be serialized as BOOLEAN by the driver.
    matches!(
        base,
        "smallint" | "mediumint" | "int" | "integer" | "bigint"
    )
    .then(|| {
        if ty.contains("unsigned") || ty.contains("zerofill") {
            BrowseInteger::Unsigned
        } else {
            BrowseInteger::Signed
        }
    })
}

pub fn build_db_browse_query(
    dialect: DbDialect,
    schema: &str,
    table: &str,
    structure: &DbStructure,
    meta: Option<&DbBrowseMetadata>,
    sort: Option<(usize, bool)>,
    condition: &str,
    position: &DbBrowsePosition,
) -> Result<DbBrowseQuery> {
    let columns = &structure.columns;
    let declared_keys = || {
        let keys: Vec<_> = meta?
            .primary_key
            .iter()
            .map(|name| {
                columns
                    .iter()
                    .position(|c| c.primary_key && c.name == *name)
            })
            .collect::<Option<_>>()?;
        (!keys.is_empty()
            && keys.len() == columns.iter().filter(|c| c.primary_key).count()
            && keys.iter().enumerate().all(|(i, key)| !keys[..i].contains(key)))
        .then_some(keys)
    };
    let declared = declared_keys();
    let keys = declared.clone().unwrap_or_else(|| {
        columns
            .iter()
            .enumerate()
            .filter_map(|(i, c)| c.primary_key.then_some(i))
            .collect()
    });
    let sort = sort.filter(|&(i, _)| i < columns.len());
    let mut order: Vec<_> = sort
        .into_iter()
        .chain(
            keys.iter()
                .copied()
                .filter(|i| sort.is_none_or(|(s, _)| s != *i))
                .map(|i| (i, false)),
        )
        .map(|(column, descending)| BrowseOrder { column, descending })
        .collect();
    let rowid = meta.and_then(|m| sqlite_rowid_key(m, structure));
    let seek_order = || -> Option<Vec<(usize, BrowseKey)>> {
        let meta = meta.filter(|m| m.is_table && m.dialect == dialect)?;
        let pk = declared.as_ref()?;
        if order.is_empty() || order.len() > 4 {
            return None;
        }
        match dialect {
            DbDialect::Sqlite if order.len() == 1 && rowid == Some(order[0].column) => Some(vec![(
                order[0].column,
                BrowseKey::Integer(BrowseInteger::Signed),
            )]),
            DbDialect::Mysql => {
                // The PK guarantees a total order. The older MySQL catalog can
                // identify indexed leading columns, but not certify index order.
                let indexed = sort.is_none_or(|(i, _)| {
                    pk.first() == Some(&i)
                        || structure.indexes.iter().any(|idx| {
                            idx["columns"][0].as_str() == Some(columns[i].name.as_str())
                        })
                });
                if !indexed {
                    return None;
                }
                // Text comparisons use the column collation. Require full-column
                // B-tree keys before using text as an ordered cursor component.
                let full = |name: &str, primary: bool| {
                    structure.indexes.iter().any(|idx| {
                        (!primary || idx["name"] == "PRIMARY")
                            && idx["full_btree_columns"].as_array().is_some_and(|cols| {
                                if primary {
                                    cols.iter().any(|c| c.as_str() == Some(name))
                                } else {
                                    cols.first().and_then(Value::as_str) == Some(name)
                                }
                            })
                    })
                };
                order.iter().map(|o| {
                    let column = &columns[o.column];
                    let key = BrowseKey::mysql(column)?;
                    if matches!(key, BrowseKey::Text)
                        && (!full(&column.name, pk.contains(&o.column))
                            || (sort.is_some_and(|(i, _)| i == o.column)
                                && !full(&column.name, false)))
                    {
                        return None;
                    }
                    Some((o.column, key))
                }).collect()
            }
            DbDialect::Postgres if meta.postgres_primary_seek => {
                // Match the entire order (including unique PK tie breakers),
                // not merely a leading sort column or the pretty-printed DDL.
                if !structure.indexes.iter().any(|idx| {
                    idx["seek_columns"].as_array().is_some_and(|names| {
                        names.len() >= order.len()
                            && order.iter().zip(names).all(|(o, name)| {
                                name.as_str() == Some(columns[o.column].name.as_str())
                            })
                    })
                }) {
                    return None;
                }
                order
                    .iter()
                    .map(|o| Some((o.column, BrowseKey::postgres(&columns[o.column])?)))
                    .collect()
            }
            _ => None,
        }
    };
    let mut seek = seek_order().unwrap_or_default();
    if dialect == DbDialect::Postgres && !seek.is_empty() {
        // An ordered B-tree scan can run backward, but every tie breaker must
        // reverse with the selected sort column. Keep this order for OFFSET too.
        let descending = order[0].descending;
        for o in &mut order {
            o.descending = descending;
        }
    }
    if position.offset != 0 && position.after.is_none() {
        seek.clear();
    }
    let mut params = Vec::new();
    let source = dialect.qualified_table(schema, table);
    let alias = dialect.quote_identifier("__qa_src");
    let col = |i: usize| format!("{alias}.{}", dialect.quote_identifier(&columns[i].name));
    let point_key = rowid.filter(|_| dialect == DbDialect::Sqlite && columns.len() <= 128);
    let lob_kind = |c: &DbColumn| {
        if c.primary_key || (dialect == DbDialect::Sqlite && point_key.is_none()) {
            return None;
        }
        BrowseLob::for_column(dialect, c)
    };
    let projection: Vec<_> = columns
        .iter()
        .enumerate()
        .filter_map(|(i, c)| Some((i, lob_kind(c)?)))
        .collect();
    let select = if projection.is_empty() {
        format!("{alias}.*")
    } else {
        let mut fields: Vec<_> = columns
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let raw = col(i);
                let Some(kind) = lob_kind(c) else {
                    return raw;
                };
                let name = dialect.quote_identifier(&c.name);
                let len = kind.length(dialect, &raw);
                let value = kind.transfer_value(dialect, &raw);
                let prefix = if kind == BrowseLob::Sqlite {
                    format!("substr({raw}, 1, {DB_PREVIEW_PREFIX})")
                } else {
                    "NULL".to_owned()
                };
                format!("CASE WHEN {len} > {DB_PREVIEW_BYTES} THEN {prefix} ELSE {value} END AS {name}")
            })
            .collect();
        for &(i, kind) in &projection {
            let raw = col(i);
            let len = kind.length(dialect, &raw);
            let size = dialect.quote_identifier(&format!("__qa_lob_{i}"));
            fields.push(format!("CASE WHEN {len} > {DB_PREVIEW_BYTES} THEN {len} END AS {size}"));
            if let Some(excerpt) = kind.excerpt(dialect, &raw) {
                let name = dialect.quote_identifier(&format!("__qa_lob_text_{i}"));
                fields.push(format!("CASE WHEN {len} > {DB_PREVIEW_BYTES} THEN {excerpt} END AS {name}"));
            }
        }
        fields.join(", ")
    };
    let mut sql = format!("SELECT {select} FROM {source} AS {alias}");
    if let Some(after) = &position.after {
        anyhow::ensure!(
            !seek.is_empty() && after.len() == seek.len(),
            "分页游标已失效，请回到首页"
        );
        let after: Vec<_> = seek
            .iter()
            .zip(after)
            .map(|((_, ty), v)| ty.bind(v))
            .collect::<Option<_>>()
            .context("分页游标值与列类型不符")?;
        let predicate = if dialect == DbDialect::Postgres {
            // A homogeneous-direction tuple comparison is a single B-tree range.
            let fields = order.iter().map(|o| col(o.column)).collect::<Vec<_>>();
            let args = seek
                .iter()
                .enumerate()
                .map(|(i, &(_, ty))| ty.placeholder(dialect, i + 1))
                .collect::<Vec<_>>();
            params = after;
            let op = if order[0].descending { '<' } else { '>' };
            if fields.len() == 1 {
                format!("{} OPERATOR(pg_catalog.{op}) {}", fields[0], args[0])
            } else {
                format!(
                    "({}) OPERATOR(pg_catalog.{op}) ({})",
                    fields.join(", "),
                    args.join(", ")
                )
            }
        } else {
            // Range branches handle mixed directions and let MySQL consider
            // composite index ranges instead of a row constructor comparison.
            order
                .iter()
                .enumerate()
                .map(|(j, o)| {
                    let mut prefix = Vec::with_capacity(j + 1);
                    for (i, p) in order[..j].iter().enumerate() {
                        let arg = seek[i].1.placeholder(dialect, params.len() + 1);
                        params.push(after[i].clone());
                        prefix.push(format!("{} = {arg}", col(p.column)));
                    }
                    let arg = seek[j].1.placeholder(dialect, params.len() + 1);
                    params.push(after[j].clone());
                    let op = if o.descending { '<' } else { '>' };
                    prefix.push(format!("{} {op} {arg}", col(o.column)));
                    format!("({})", prefix.join(" AND "))
                })
                .collect::<Vec<_>>()
                .join(" OR ")
        };
        if condition.is_empty() {
            sql.push_str(" WHERE ");
            sql.push_str(&predicate);
        } else {
            let filter = condition.strip_prefix(" WHERE ").context("无效的筛选条件")?;
            sql.push_str(&format!(" WHERE ({filter}) AND ({predicate})"));
        }
    } else {
        sql.push_str(condition);
    }
    if !order.is_empty() {
        let terms: Vec<_> = order
            .iter()
            .map(|o| {
                let direction = if o.descending { "DESC" } else { "ASC" };
                format!("{} {direction}", col(o.column))
            })
            .collect();
        sql.push_str(&format!(" ORDER BY {}", terms.join(", ")));
    }
    Ok(DbBrowseQuery {
        postgres_snapshot: dialect == DbDialect::Postgres,
        sql,
        params,
        api_offset: if position.after.is_some() {
            0
        } else {
            position.offset
        },
        offset: position.offset,
        expected_columns: (!seek.is_empty() || !projection.is_empty())
            .then(|| columns.iter().map(|c| c.name.clone()).collect()),
        seek,
        projection,
        point_key,
    })
}

