use super::KernelClient;
use crate::state::{DbBrowseMetadata, DbBrowsePage, DbBrowsePosition, DbColumn, DbStructure, DbTab};
use anyhow::{Context, Result, bail};
use reqwest::Method;
use serde::Deserialize;
use serde_json::Value;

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
    pub fn db_studio_actions(&self, after_seq: u64) -> Result<Value> {
        let url = format!(
            "{}{}studio-actions?after_seq={after_seq}",
            self.base_url, "/agent/skill-packages/db/"
        );
        let response = self.http()?.get(url).send()?;
        let status = response.status();
        let text = response.text()?;
        if !status.is_success() {
            bail!("DB studio actions HTTP {status}: {text}");
        }
        serde_json::from_str(&text).context("invalid DB studio action response")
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
struct BrowseOrder {
    column: usize,
    descending: bool,
}

#[derive(Clone, Copy)]
enum BrowseInteger {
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
enum BrowseKey {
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

fn mysql_integer(column: &DbColumn) -> Option<BrowseInteger> {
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum BrowseLob {
    Sqlite,
    Text,
    Binary,
    Json,
}

fn lob_base_type(ty: &str) -> &str {
    ty.split_once('(').map_or(ty, |(base, _)| base).trim()
}

impl BrowseLob {
    fn for_column(dialect: DbDialect, column: &DbColumn) -> Option<Self> {
        let ty = column.data_type.to_ascii_lowercase();
        // Do not mistake e.g. character varying(32)[] for a scalar string.
        if ty.ends_with(']') {
            return None;
        }
        Some(match (dialect, lob_base_type(&ty)) {
            (DbDialect::Sqlite, _) => match ty.as_str() {
                "text" | "clob" | "blob" => Self::Sqlite,
                _ => return None,
            },
            (DbDialect::Postgres, "text" | "character varying" | "character") => Self::Text,
            (DbDialect::Postgres, "bytea") => Self::Binary,
            (DbDialect::Postgres, "json" | "jsonb") | (DbDialect::Mysql, "json") => Self::Json,
            (DbDialect::Mysql, "char" | "varchar" | "tinytext" | "text" | "mediumtext" | "longtext") => {
                Self::Text
            }
            (DbDialect::Mysql, "binary" | "varbinary" | "tinyblob" | "blob" | "mediumblob" | "longblob") => {
                Self::Binary
            }
            _ => return None,
        })
    }

    fn transfer_value(self, dialect: DbDialect, raw: &str) -> String {
        if self == Self::Json {
            // An excerpt is not valid JSON. Send short/full JSON as text too and
            // decode only complete values, independent of CASE result metadata.
            Self::text_sql(dialect, raw)
        } else {
            raw.to_owned()
        }
    }

    fn text_sql(dialect: DbDialect, raw: &str) -> String {
        match dialect {
            DbDialect::Mysql => format!("CAST({raw} AS CHAR)"),
            _ => format!("CAST({raw} AS TEXT)"),
        }
    }

    fn length(self, dialect: DbDialect, raw: &str) -> String {
        match self {
            // Runtime types can differ from SQLite's declared column affinity.
            Self::Sqlite => format!("(CASE WHEN typeof({raw}) IN ('text', 'blob') THEN length(CAST({raw} AS BLOB)) END)"),
            Self::Json => format!("OCTET_LENGTH({})", Self::text_sql(dialect, raw)),
            Self::Text | Self::Binary => format!("OCTET_LENGTH({raw})"),
        }
    }

    fn has_excerpt(self) -> bool {
        matches!(self, Self::Text | Self::Json)
    }

    fn excerpt(self, dialect: DbDialect, raw: &str) -> Option<String> {
        self.has_excerpt().then(|| {
            format!("LEFT({}, {DB_PREVIEW_PREFIX})", Self::text_sql(dialect, raw))
        })
    }

    fn decode(self, value: Value) -> Result<Value> {
        if self != Self::Json || value.is_null() {
            return Ok(value);
        }
        serde_json::from_str(value.as_str().context("无效的 JSON 字段响应")?)
            .context("无法解码 JSON 字段")
    }
}

pub struct DbLargeCellQuery {
    pub sql: String,
    pub params: Vec<Value>,
    kind: BrowseLob,
    dialect: DbDialect,
}

impl DbLargeCellQuery {
    pub fn finish(&self, page: DbApiPage) -> Result<Value> {
        anyhow::ensure!(
            page.rows.len() == 1 && page.next_offset.is_none(),
            "记录已不存在或键不唯一，请重新查询"
        );
        let mut row = page.rows.into_iter().next().unwrap();
        anyhow::ensure!(row.len() == 2, "无效的大字段响应");
        let bytes = row
            .pop()
            .and_then(|n| n.as_u64())
            .context("字段值已变更，请重新查询")?;
        anyhow::ensure!(
            bytes <= DB_POINT_READ_BYTES as u64,
            "字段有 {bytes} 字节；此处最多可查看 {DB_POINT_READ_BYTES} 字节，请在 SQL 查询中按需读取"
        );
        let value = row.pop().unwrap();
        anyhow::ensure!(!value.is_null(), "无效的大字段响应");
        if self.dialect == DbDialect::Postgres && self.kind == BrowseLob::Json {
            return Ok(value);
        }
        self.kind.decode(value)
    }
}

fn point_key_arg(
    dialect: DbDialect,
    column: &DbColumn,
    value: &Value,
    n: usize,
) -> Option<(String, Value)> {
    let key = match dialect {
        DbDialect::Sqlite => BrowseKey::Integer(BrowseInteger::Signed),
        DbDialect::Postgres => BrowseKey::postgres(column)?,
        DbDialect::Mysql => match BrowseKey::mysql(column) {
            Some(BrowseKey::Integer(integer)) => {
                let cast = match integer {
                    BrowseInteger::Signed => "SIGNED",
                    BrowseInteger::Unsigned => "UNSIGNED",
                };
                return Some((format!("CAST(? AS {cast})"), integer.bind(value)?));
            }
            Some(key) => key,
            // Full equality also identifies a unique row when a MySQL PK uses
            // a string prefix, even though that index can't order the full value.
            None if matches!(
                lob_base_type(&column.data_type.to_ascii_lowercase()),
                "char" | "varchar"
            ) => BrowseKey::Text,
            None => return None,
        },
    };
    Some((key.placeholder(dialect, n), key.bind(value)?))
}

pub fn db_large_cell_query(tab: &DbTab, row: usize, column: usize) -> Option<DbLargeCellQuery> {
    let grid = &tab.grid;
    let meta = grid.browse_metadata.as_ref()?;
    if tab.target.is_none()
        || tab.busy
        || grid.needs_reload
        || grid.editing.is_some()
        || grid.write_snapshot_mismatch
        || !meta.is_table
        || !grid.lob_previews.contains_key(&(row, column))
    {
        return None;
    }
    let columns = &grid.columns;
    let dialect = meta.dialect;
    let column = columns.get(column)?;
    let kind = BrowseLob::for_column(dialect, column)?;
    let keys = if dialect == DbDialect::Sqlite {
        vec![grid.point_key?]
    } else {
        // An inherited PostgreSQL table may contain duplicate keys across children.
        if dialect == DbDialect::Postgres && !meta.postgres_primary_seek {
            return None;
        }
        let mut keys = Vec::new();
        for name in &meta.primary_key {
            let i = columns
                .iter()
                .position(|c| &c.name == name && c.primary_key && !c.nullable)?;
            if keys.contains(&i) {
                return None;
            }
            keys.push(i);
        }
        if keys.is_empty() || keys.len() != columns.iter().filter(|c| c.primary_key).count() {
            return None;
        }
        keys
    };
    let source = dialect.qualified_table(&tab.schema, &tab.table);
    let raw = format!("s.{}", dialect.quote_identifier(&column.name));
    let len = kind.length(dialect, &raw);
    let value = kind.transfer_value(dialect, &raw);
    let mut predicates = Vec::new();
    let mut params = Vec::new();
    let values = grid.rows.get(row)?;
    for (n, key) in keys.into_iter().enumerate() {
        if grid.lob_previews.contains_key(&(row, key)) {
            return None;
        }
        let column = columns.get(key)?;
        let (arg, param) = point_key_arg(dialect, column, values.get(key)?, n + 1)?;
        predicates.push(format!("s.{} = {arg}", dialect.quote_identifier(&column.name)));
        params.push(param);
    }
    let condition = predicates.join(" AND ");
    Some(DbLargeCellQuery {
        sql: format!("SELECT CASE WHEN {len} <= {DB_POINT_READ_BYTES} THEN {value} END, {len} FROM {source} AS s WHERE {condition} LIMIT 2"),
        params,
        kind,
        dialect,
    })
}

impl DbBrowseQuery {
    pub fn finish(self, mut page: DbApiPage) -> Result<DbBrowsePage> {
        let mut lob_previews = std::collections::BTreeMap::new();
        let point_key = if self.projection.is_empty() {
            None
        } else {
            self.point_key
        };
        let sidecars = self
            .projection
            .iter()
            .map(|(_, kind)| 1 + usize::from(kind.has_excerpt()))
            .sum::<usize>();
        if let Some(expected) = &self.expected_columns {
            let ordinary = page
                .columns
                .get(..expected.len())
                .context("查询返回的列不足")?;
            anyhow::ensure!(
                page.columns.len() == expected.len() + sidecars
                    && ordinary.iter().map(|c| &c.name).eq(expected.iter()),
                "表列已变更，请重新打开表"
            );
        }
        if !self.projection.is_empty() {
            let count = page.columns.len() - sidecars;
            let mut columns = page.columns[count..].iter();
            for &(i, kind) in &self.projection {
                anyhow::ensure!(
                    i < count
                        && columns.next().is_some_and(|c| c.name == format!("__qa_lob_{i}"))
                        && (!kind.has_excerpt()
                            || columns.next().is_some_and(|c| c.name == format!("__qa_lob_text_{i}"))),
                    "大字段预览列不匹配"
                );
            }
            page.columns.truncate(count);
            for (r, row) in page.rows.iter_mut().enumerate() {
                anyhow::ensure!(row.len() == count + sidecars, "无效的大字段预览行");
                let mut j = count;
                for &(i, kind) in &self.projection {
                    let size = std::mem::take(&mut row[j]);
                    let excerpt = if kind.has_excerpt() {
                        std::mem::take(&mut row[j + 1])
                    } else {
                        Value::Null
                    };
                    j += 1 + usize::from(kind.has_excerpt());
                    if size.is_null() {
                        anyhow::ensure!(excerpt.is_null(), "缺少大字段长度");
                        if !self.postgres_snapshot {
                            row[i] = kind.decode(std::mem::take(&mut row[i]))?;
                        }
                        continue;
                    }
                    let size = size
                        .as_u64()
                        .filter(|&n| n > DB_PREVIEW_BYTES as u64)
                        .context("无效的大字段长度")?;
                    // A placeholder must never act as an original database value.
                    let projected = std::mem::take(&mut row[i]);
                    let display = if kind == BrowseLob::Binary {
                        format!("[二进制预览 · {size} 字节]")
                    } else if kind == BrowseLob::Sqlite {
                        match projected.as_str() {
                            Some(text) => format!("{text}… [预览 · {size} 字节]"),
                            None => format!("[二进制预览 · {size} 字节]"),
                        }
                    } else {
                        let text = excerpt.as_str().context("缺少大字段预览文本")?;
                        format!("{text}… [预览 · {size} 字节]")
                    };
                    lob_previews.insert((r, i), Value::String(display));
                }
                row.truncate(count);
            }
        }
        let next_cursor = if page.next_offset.is_some() && !self.seek.is_empty() {
            let last = page.rows.last().context("分页未返回游标行")?;
            let row = page.rows.len() - 1;
            page.next_offset = Some(self.offset.saturating_add(page.rows.len()));
            // A value outside the available wire representation (or omitted
            // by LOB projection) can still continue by absolute offset.
            self.seek
                .iter()
                .map(|&(i, ty)| {
                    if lob_previews.contains_key(&(row, i)) {
                        return None;
                    }
                    ty.bind(last.get(i)?)
                })
                .collect::<Option<_>>()
        } else {
            None
        };
        Ok(DbBrowsePage {
            page,
            next_cursor,
            lob_previews,
            point_key,
        })
    }
}

fn sql_literal(dialect: DbDialect, value: &Value) -> String {
    match value {
        Value::Null => "NULL".into(),
        Value::Bool(b) => {
            if *b {
                "TRUE".into()
            } else {
                "FALSE".into()
            }
        }
        Value::Number(n) => n.to_string(),
        _ => {
            let text = value
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| value.to_string());
            if text.contains('\0') || (dialect == DbDialect::Mysql && text.contains('\\')) {
                let hex: String = text.bytes().map(|b| format!("{b:02x}")).collect();
                return match dialect {
                    DbDialect::Mysql => format!("CONVERT(X'{hex}' USING utf8mb4)"),
                    DbDialect::Sqlite => format!("CAST(X'{hex}' AS TEXT)"),
                    DbDialect::Postgres => format!("convert_from(decode('{hex}','hex'),'UTF8')"),
                };
            }
            let escaped = text.replace('\'', "''");
            if dialect == DbDialect::Postgres {
                format!("E'{}'", escaped.replace('\\', "\\\\"))
            } else {
                format!("'{escaped}'")
            }
        }
    }
}
pub fn build_order_by(dialect: DbDialect, column: &str, descending: bool) -> String {
    format!(
        "ORDER BY {} {}",
        dialect.quote_identifier(column),
        if descending { "DESC" } else { "ASC" }
    )
}
pub fn build_where(
    dialect: DbDialect,
    column: &str,
    operator: &str,
    value: Option<&Value>,
) -> Result<String> {
    let col = dialect.quote_identifier(column);
    match operator.to_ascii_uppercase().as_str() {
        "IS NULL" | "IS NOT NULL" => Ok(format!("{col} {}", operator.to_ascii_uppercase())),
        "=" | "!=" | ">" | "<" | ">=" | "<=" | "LIKE" => {
            let value = value.context("filter value is required")?;
            if value.is_null() && operator == "=" {
                return Ok(format!("{col} IS NULL"));
            }
            if value.is_null() && operator == "!=" {
                return Ok(format!("{col} IS NOT NULL"));
            }
            Ok(format!("{col} {operator} {}", sql_literal(dialect, value)))
        }
        _ => bail!("unsupported filter operator: {operator}"),
    }
}
pub fn build_update(
    dialect: DbDialect,
    schema: &str,
    table: &str,
    values: &[(String, Value)],
    keys: &[(String, Value)],
) -> Result<String> {
    if values.is_empty() || keys.is_empty() {
        bail!("UPDATE requires values and primary-key predicates");
    }
    let set = values
        .iter()
        .map(|(k, v)| {
            format!(
                "{} = {}",
                dialect.quote_identifier(k),
                sql_literal(dialect, v)
            )
        })
        .collect::<Vec<_>>()
        .join(", ");
    let where_sql = keys
        .iter()
        .map(|(k, v)| {
            format!(
                "{} = {}",
                dialect.quote_identifier(k),
                sql_literal(dialect, v)
            )
        })
        .collect::<Vec<_>>()
        .join(" AND ");
    Ok(format!(
        "UPDATE {} SET {set} WHERE {where_sql}",
        dialect.qualified_table(schema, table)
    ))
}
pub fn build_insert(
    dialect: DbDialect,
    schema: &str,
    table: &str,
    values: &[(String, Value)],
) -> Result<String> {
    if values.is_empty() {
        let table = dialect.qualified_table(schema, table);
        return Ok(match dialect {
            DbDialect::Mysql => format!("INSERT INTO {table} () VALUES ()"),
            _ => format!("INSERT INTO {table} DEFAULT VALUES"),
        });
    }
    let columns = values
        .iter()
        .map(|(k, _)| dialect.quote_identifier(k))
        .collect::<Vec<_>>()
        .join(", ");
    let vals = values
        .iter()
        .map(|(_, v)| sql_literal(dialect, v))
        .collect::<Vec<_>>()
        .join(", ");
    Ok(format!(
        "INSERT INTO {} ({columns}) VALUES ({vals})",
        dialect.qualified_table(schema, table)
    ))
}
pub fn build_delete(
    dialect: DbDialect,
    schema: &str,
    table: &str,
    keys: &[(String, Value)],
) -> Result<String> {
    if keys.is_empty() {
        bail!("DELETE requires primary-key predicates");
    }
    let where_sql = keys
        .iter()
        .map(|(k, v)| {
            format!(
                "{} = {}",
                dialect.quote_identifier(k),
                sql_literal(dialect, v)
            )
        })
        .collect::<Vec<_>>()
        .join(" AND ");
    Ok(format!(
        "DELETE FROM {} WHERE {where_sql}",
        dialect.qualified_table(schema, table)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn sqlite_items() -> (DbBrowseMetadata, DbStructure) {
        let meta = DbBrowseMetadata {
            postgres_primary_seek: false,
            dialect: DbDialect::Sqlite,
            is_table: true,
            primary_key: vec!["pk".into()],
        };
        let s = serde_json::from_value(json!({
            "ddl":"CREATE TABLE items (pk INTEGER PRIMARY KEY, body TEXT, image BLOB)",
            "columns":[
                {"name":"pk","type":"INTEGER","primary_key":true},
                {"name":"body","type":"TEXT","nullable":true},
                {"name":"image","type":"BLOB","nullable":true}
            ]
        }))
        .unwrap();
        (meta, s)
    }

    #[test]
    fn remote_browse_keeps_complete_values_and_separates_lob_excerpts() {
        use crate::state::{DbBrowseMove, DbCopy, DbGrid, DbSelection};

        for (dialect, text_type, blob_type, json_type) in [
            (DbDialect::Postgres, "character varying", "bytea", "jsonb"),
            (DbDialect::Mysql, "longtext", "longblob", "json"),
        ] {
            let structure: DbStructure = serde_json::from_value(json!({
                "columns": [
                    {"name": "body", "type": text_type},
                    {"name": "image", "type": blob_type},
                    {"name": "props", "type": json_type}
                ]
            }))
            .unwrap();
            // Projection applies even without stable keys for point reads.
            let query = build_db_browse_query(
                dialect,
                "s",
                "t",
                &structure,
                None,
                None,
                "",
                &DbBrowsePosition::default(),
            )
            .unwrap();
            let q = |name| dialect.quote_identifier(name);
            let alias = q("__qa_src");
            let binary = format!("{alias}.{}", q("image"));
            assert!(query.sql.contains(&format!(
                "OCTET_LENGTH({binary}) > {DB_PREVIEW_BYTES} THEN NULL ELSE {binary}"
            )));
            assert!(!query.sql.contains("__qa_lob_text_1"));
            assert!(query.sql.contains("LEFT(") && query.sql.contains("__qa_lob_text_2"));
            let json = format!("{alias}.{}", q("props"));
            let cast = match dialect {
                DbDialect::Mysql => format!("CAST({json} AS CHAR)"),
                _ => format!("CAST({json} AS TEXT)"),
            };
            assert!(query.sql.contains(&format!("OCTET_LENGTH({cast})")));
            let blob = json!({"encoding": "base64", "data": "AA=="});
            let page: DbApiPage = serde_json::from_value(json!({
                "columns": [
                    {"name":"body"},{"name":"image"},{"name":"props"},
                    {"name":"__qa_lob_0"},{"name":"__qa_lob_text_0"},
                    {"name":"__qa_lob_1"},
                    {"name":"__qa_lob_2"},{"name":"__qa_lob_text_2"}
                ],
                "rows": [
                    [null,null,null,2048,"excerpt",4096,3000,"{\"prefix\":"],
                    ["short",blob,"{\"k\":1}",null,null,null,null,null],
                    [null,null,null,null,null,null,null,null]
                ]
            }))
            .unwrap();
            let mut invalid = page.clone();
            invalid.rows[0][7] = Value::Null;
            let browse = || {
                build_db_browse_query(
                    dialect, "s", "t", &structure, None, None, "", &DbBrowsePosition::default(),
                )
                .unwrap()
            };
            assert!(browse().finish(invalid).is_err());
            let result = query.finish(page).unwrap();
            assert_eq!(result.page.columns.len(), 3);
            assert_eq!(result.page.rows[0], vec![Value::Null; 3]);
            let complete_json = if dialect == DbDialect::Postgres { json!(r#"{"k":1}"#) } else { json!({"k":1}) };
            assert_eq!(result.page.rows[1], vec![json!("short"), blob, complete_json]);
            assert_eq!(result.page.rows[2], vec![Value::Null; 3]);
            assert!(result.lob_previews[&(0, 0)].as_str().unwrap().starts_with("excerpt"));
            assert!(result.lob_previews[&(0, 1)].as_str().unwrap().contains("4096"));
            assert!(result.lob_previews[&(0, 2)].as_str().unwrap().starts_with("{\"prefix\":"));
            let mut grid = DbGrid::default();
            grid.load_browse(
                DbBrowseMove::Refresh,
                DbBrowsePosition::default(),
                result,
                Some(structure.columns),
            );
            grid.read_only_reason = None;
            assert!(!grid.cell_editable(0, 2));
            assert!(grid.cell_editable(1, 2));
            assert!(grid.copy_uses_preview(DbSelection::Cell(0, 0), DbCopy::Cell));
            assert!(grid.copy_uses_preview(DbSelection::Row(0), DbCopy::Tsv));
            assert!(!grid.copy_uses_preview(DbSelection::Row(1), DbCopy::Tsv));
        }
    }

    #[test]
    fn remote_lob_point_reads_bind_all_keys_and_enforce_size_and_uniqueness() {
        use crate::state::{DbStudioState, DbTabKind, DbTarget};

        for (dialect, number_type, payload_type, key, expected_value, expected_output) in [
            (
                DbDialect::Postgres,
                "bigint",
                "jsonb",
                json!(i64::MAX.to_string()),
                json!(i64::MAX),
                json!(r#"{"data":"AA==","encoding":"base64"}"#),
            ),
            (
                DbDialect::Mysql,
                "bigint unsigned",
                "longblob",
                json!(u64::MAX.to_string()),
                json!(u64::MAX),
                json!({"encoding":"base64","data":"AA=="}),
            ),
        ] {
            let mut state = DbStudioState::default();
            state.target = Some(DbTarget::Saved("connection".into()));
            state.open(DbTabKind::Table, "title".into(), "db".into(), "items".into());
            let tab = state.tab_mut().unwrap();
            tab.grid.browse_metadata = Some(DbBrowseMetadata {
                postgres_primary_seek: true,
                dialect,
                is_table: true,
                primary_key: vec!["id".into(), "tenant".into()],
            });
            tab.grid.columns = serde_json::from_value(json!([
                {"name":"tenant","type":"varchar(48)","primary_key":true},
                {"name":"payload","type":payload_type},
                {"name":"id","type":number_type,"primary_key":true}
            ]))
            .unwrap();
            if dialect == DbDialect::Postgres {
                tab.grid.columns[0].data_type = "character varying(48)".into();
            }
            let tenant = json!("a'quoted-tenant");
            tab.grid.rows = vec![vec![tenant.clone(), Value::Null, key]];
            tab.grid.lob_previews.insert((0, 1), json!("preview"));
            let query = db_large_cell_query(tab, 0, 1).unwrap();
            assert_eq!(query.params, vec![expected_value, tenant]);
            assert!(!query.sql.contains("quoted-tenant"));
            assert!(query.sql.contains("<= 65536") && query.sql.ends_with(" LIMIT 2"));
            if dialect == DbDialect::Postgres {
                assert!(query.sql.contains(
                    "s.\"id\" = $1::pg_catalog.int8 AND s.\"tenant\" = $2::pg_catalog.text"
                ));
            } else {
                assert!(query.sql.contains("s.`id` = CAST(? AS UNSIGNED) AND s.`tenant` = ?"));
            }
            let full = expected_output.clone();
            assert_eq!(query.finish(DbApiPage {
                rows: vec![vec![full, json!(DB_POINT_READ_BYTES)]],
                ..DbApiPage::default()
            }).unwrap(), expected_output);
            for page in [
                DbApiPage::default(),
                DbApiPage {
                    rows: vec![vec![Value::Null, json!(DB_POINT_READ_BYTES + 1)]],
                    ..DbApiPage::default()
                },
                DbApiPage {
                    rows: vec![vec![Value::Null, json!(1)]; 2],
                    ..DbApiPage::default()
                },
                DbApiPage {
                    rows: vec![vec![Value::Null, Value::Null]],
                    ..DbApiPage::default()
                },
                DbApiPage {
                    rows: vec![vec![Value::Null, json!(1)]],
                    next_offset: Some(1),
                    ..DbApiPage::default()
                },
            ] {
                assert!(query.finish(page).is_err());
            }
            assert!(tab.grid.rows[0][1].is_null());
            tab.grid.browse_metadata.as_mut().unwrap().primary_key.pop();
            assert!(db_large_cell_query(tab, 0, 1).is_none());
        }
    }

    #[test]
    fn sqlite_seek_rebases_byte_limited_continuation_and_separates_previews() {
        let (meta, structure) = sqlite_items();
        let pos = DbBrowsePosition {
            offset: 15,
            after: Some(vec![json!(9_007_199_254_740_992i64)]),
        };
        let query = build_db_browse_query(
            meta.dialect,
            "main",
            "items",
            &structure,
            Some(&meta),
            None,
            "",
            &pos,
        )
        .unwrap();
        assert_eq!(query.api_offset, 0);
        assert_eq!(query.params, vec![json!(9_007_199_254_740_992i64)]);
        assert!(
            query.sql.contains("WHERE (\"__qa_src\".\"pk\" > ?)") && query.sql.contains("substr(")
        );
        let page = serde_json::from_value(json!({
            "columns":[{"name":"pk"},{"name":"body"},{"name":"image"},{"name":"__qa_lob_1"},{"name":"__qa_lob_2"}],
            "rows":[["9007199254740993","prefix",null,2048,null],["9007199254740994","short",{"encoding":"base64","data":"AA=="},null,3000]],
            "next_offset":2
        })).unwrap();
        let result = query.finish(page).unwrap();
        assert_eq!(result.page.next_offset, Some(17));
        assert_eq!(
            result.next_cursor,
            Some(vec![json!(9_007_199_254_740_994i64)])
        );
        assert!(result.page.rows[0][1].is_null());
        assert!(result.page.rows[1][2].is_null());
        assert_eq!(result.page.rows[1][1], "short");
        assert_eq!(result.lob_previews.len(), 2);
        assert_eq!(result.point_key, Some(0));
        assert_eq!(result.page.columns.len(), 3);
    }

    #[test]
    fn sqlite_absolute_filtered_and_non_alias_pk_use_offset() {
        let (meta, mut structure) = sqlite_items();
        let pos = DbBrowsePosition {
            offset: 90,
            after: None,
        };
        let absolute = build_db_browse_query(
            meta.dialect,
            "main",
            "items",
            &structure,
            Some(&meta),
            None,
            "",
            &pos,
        )
        .unwrap();
        assert_eq!(absolute.api_offset, 90);
        assert!(absolute.seek.is_empty());
        let filter = " WHERE \"body\" LIKE 'prefix%'";
        let query = build_db_browse_query(
            meta.dialect,
            "main",
            "items",
            &structure,
            Some(&meta),
            Some((1, false)),
            filter,
            &DbBrowsePosition::default(),
        )
        .unwrap();
        assert!(query.seek.is_empty());
        assert!(
            query
                .sql
                .ends_with("ORDER BY \"__qa_src\".\"body\" ASC, \"__qa_src\".\"pk\" ASC")
        );
        structure
            .indexes
            .push(json!({"name":"sqlite_autoindex_items_1","columns":["pk"],"unique":true}));
        let query = build_db_browse_query(
            meta.dialect,
            "main",
            "items",
            &structure,
            Some(&meta),
            None,
            "",
            &DbBrowsePosition::default(),
        )
        .unwrap();
        assert!(query.seek.is_empty() && query.point_key.is_none());
        assert!(!query.sql.contains("substr("));
    }

    #[test]
    fn mysql_index_sort_seeks_with_stable_pk_tiebreaker_and_bound_unsigned_values() {
        let meta = DbBrowseMetadata {
            postgres_primary_seek: false,
            dialect: DbDialect::Mysql,
            is_table: true,
            primary_key: vec!["id".into()],
        };
        let mut structure: DbStructure = serde_json::from_value(json!({
            "columns":[{"name":"id","type":"bigint(20) unsigned","primary_key":true},{"name":"rank","type":"int(11)"}],
            "indexes":[{"name":"rank_idx","columns":["rank"]}]
        })).unwrap();
        let key = json!(u64::MAX);
        assert_eq!(
            mysql_integer(&structure.columns[0])
                .unwrap()
                .bind(&json!(u64::MAX.to_string())),
            Some(key.clone())
        );
        let pos = DbBrowsePosition {
            offset: 50,
            after: Some(vec![json!(-2), key.clone()]),
        };
        let query = build_db_browse_query(
            meta.dialect,
            "db",
            "items",
            &structure,
            Some(&meta),
            Some((1, true)),
            "",
            &pos,
        )
        .unwrap();
        assert_eq!(query.api_offset, 0);
        assert_eq!(query.params, vec![json!(-2), json!(-2), key]);
        assert!(query.sql.contains(
            "WHERE (`__qa_src`.`rank` < ?) OR (`__qa_src`.`rank` = ? AND `__qa_src`.`id` > ?)"
        ));
        structure.columns[1].nullable = true;
        assert!(
            build_db_browse_query(
                meta.dialect,
                "db",
                "items",
                &structure,
                Some(&meta),
                Some((1, true)),
                "",
                &pos
            )
            .is_err()
        );
    }

    #[test]
    fn sqlite_filtered_seek_uses_the_rowid_and_preserves_the_filter() {
        let (meta, structure) = sqlite_items();
        let filter = " WHERE \"body\" LIKE 'prefix%' OR \"body\" IS NULL";
        let query = build_db_browse_query(
            meta.dialect,
            "main",
            "items",
            &structure,
            Some(&meta),
            None,
            filter,
            &DbBrowsePosition {
                offset: 3,
                after: Some(vec![json!(22)]),
            },
        )
        .unwrap();
        assert_eq!(query.api_offset, 0);
        assert_eq!(query.params, vec![json!(22)]);
        assert!(query.sql.contains(
            "WHERE (\"body\" LIKE 'prefix%' OR \"body\" IS NULL) AND ((\"__qa_src\".\"pk\" > ?))"
        ));
    }

    fn postgres_seek_fixture() -> (DbBrowseMetadata, DbStructure) {
        let meta = DbBrowseMetadata {
            postgres_primary_seek: true,
            dialect: DbDialect::Postgres,
            is_table: true,
            primary_key: vec!["day".into(), "tenant".into(), "id".into()],
        };
        let structure = serde_json::from_value(json!({
            "columns": [
                {"name":"day", "type":"date", "primary_key":true},
                {"name":"tenant", "type":"character varying(64)", "primary_key":true},
                {"name":"id", "type":"uuid", "primary_key":true},
                {"name":"at", "type":"timestamp(6) with time zone"}
            ],
            "indexes": [
                {"seek_columns":["day", "tenant", "id"]},
                {"seek_columns":["at", "day", "tenant", "id"]}
            ]
        }))
        .unwrap();
        (meta, structure)
    }

    #[test]
    fn postgres_filtered_index_sort_reverses_the_full_tuple_and_casts_only_parameters() {
        let (meta, structure) = postgres_seek_fixture();
        let after = vec![
            json!("2025-01-03T09:01:02.123456Z"),
            json!("2025-01-01"),
            json!("résumé'"),
            json!("1ec76a3a-e5aa-4f79-8c56-fcf78be9f538"),
        ];
        let build = |position: &DbBrowsePosition| {
            build_db_browse_query(
                meta.dialect,
                "public",
                "items",
                &structure,
                Some(&meta),
                Some((3, true)),
                " WHERE \"tenant\" LIKE 'r%'",
                position,
            )
            .unwrap()
        };
        let order = "ORDER BY \"__qa_src\".\"at\" DESC, \"__qa_src\".\"day\" DESC, \"__qa_src\".\"tenant\" DESC, \"__qa_src\".\"id\" DESC";
        let seek = build(&DbBrowsePosition {
            offset: 40,
            after: Some(after.clone()),
        });
        assert_eq!(seek.api_offset, 0);
        assert_eq!(seek.params, after);
        assert!(seek.sql.contains(concat!(
            "WHERE (\"tenant\" LIKE 'r%') AND ((\"__qa_src\".\"at\", \"__qa_src\".\"day\", ",
            "\"__qa_src\".\"tenant\", \"__qa_src\".\"id\") OPERATOR(pg_catalog.<) ($1::pg_catalog.text::pg_catalog.timestamptz, ",
            "$2::pg_catalog.text::pg_catalog.date, $3::pg_catalog.text, $4::pg_catalog.text::pg_catalog.uuid))"
        )));
        assert!(seek.sql.ends_with(order));
        let offset = build(&DbBrowsePosition { offset: 40, after: None });
        assert_eq!(offset.api_offset, 40);
        assert!(offset.seek.is_empty() && offset.params.is_empty());
        assert!(offset.sql.ends_with(order));
    }

    #[test]
    fn postgres_uncertified_or_nullable_sort_and_unbindable_cursor_use_offset() {
        let (mut meta, mut structure) = postgres_seek_fixture();
        let build = |meta: &DbBrowseMetadata, structure: &DbStructure, sort| {
            build_db_browse_query(
                meta.dialect,
                "public",
                "items",
                structure,
                Some(meta),
                sort,
                "",
                &DbBrowsePosition::default(),
            )
            .unwrap()
        };
        let page = serde_json::from_value(json!({
            "columns":[{"name":"day"},{"name":"tenant"},{"name":"id"},{"name":"at"}],
            "rows":[["-0001-01-01", "tenant", "1ec76a3a-e5aa-4f79-8c56-fcf78be9f538", null]],
            "next_offset":1
        }))
        .unwrap();
        let query = build(&meta, &structure, None);
        assert_eq!(query.seek.len(), 3);
        let result = query.finish(page).unwrap();
        assert!(result.next_cursor.is_none());
        assert_eq!(result.page.next_offset, Some(1));
        structure.columns[3].nullable = true;
        assert!(build(&meta, &structure, Some((3, false))).seek.is_empty());
        structure.columns[3].nullable = false;
        structure.indexes[1] = json!({"seek_columns":["at", "day"]});
        assert!(build(&meta, &structure, Some((3, false))).seek.is_empty());
        meta.postgres_primary_seek = false;
        assert!(build(&meta, &structure, None).seek.is_empty());
    }

    #[test]
    fn mysql_text_cursor_requires_a_full_btree_key() {
        let meta = DbBrowseMetadata {
            postgres_primary_seek: false,
            dialect: DbDialect::Mysql,
            is_table: true,
            primary_key: vec!["id".into()],
        };
        let mut structure: DbStructure = serde_json::from_value(json!({
            "columns":[{"name":"id","type":"varchar(64)","primary_key":true}],
            "indexes":[{"name":"PRIMARY","columns":["id"],"full_btree_columns":["id"]}]
        })).unwrap();
        let cursor = DbBrowsePosition { offset: 3, after: Some(vec![json!("a-3")]) };
        let build = |structure: &DbStructure, position: &DbBrowsePosition| {
            build_db_browse_query(meta.dialect, "db", "items", structure, Some(&meta), None, "", position)
        };
        let next = build(&structure, &cursor).unwrap();
        assert_eq!(next.params, vec![json!("a-3")]);
        assert!(next.sql.contains("`id` > ?"));
        structure.indexes[0]["full_btree_columns"] = json!([null]);
        assert!(build(&structure, &DbBrowsePosition::default()).unwrap().seek.is_empty());
        assert!(build(&structure, &cursor).is_err());
    }

    #[test]
    fn mysql_filtered_temporal_seek_binds_exact_time_and_groups_range_branches() {
        let meta = DbBrowseMetadata {
            postgres_primary_seek: false,
            dialect: DbDialect::Mysql,
            is_table: true,
            primary_key: vec!["day".into(), "elapsed".into()],
        };
        let structure = serde_json::from_value(json!({"columns":[
            {"name":"day","type":"date","primary_key":true},
            {"name":"elapsed","type":"time(6)","primary_key":true}
        ]}))
        .unwrap();
        let query = build_db_browse_query(
            meta.dialect,
            "db",
            "items",
            &structure,
            Some(&meta),
            None,
            " WHERE `day` >= '2025-01-01'",
            &DbBrowsePosition {
                offset: 40,
                after: Some(vec![json!("2025-01-03"), json!("-123:02:03.012345")]),
            },
        )
        .unwrap();
        assert_eq!(query.params, vec![json!("2025-01-03"), json!("2025-01-03"), json!("-123:02:03.012345")]);
        assert!(query.sql.contains(concat!(
            "WHERE (`day` >= '2025-01-01') AND ((`__qa_src`.`day` > CAST(? AS DATE)) OR ",
            "(`__qa_src`.`day` = CAST(? AS DATE) AND `__qa_src`.`elapsed` > CAST(? AS TIME(6))))"
        )));
    }

    #[test]
    fn browse_catalog_preserves_metadata_and_accepts_name_only_fixtures() {
        let object = DbCatalogObject::parse(&json!({
            "name": "active_users", "kind": "view", "estimated_rows": "42"
        }))
        .unwrap();
        assert_eq!(object.name, "active_users");
        assert_eq!(object.kind.as_deref(), Some("view"));
        assert_eq!(object.estimated_rows, Some(42));
        let legacy = DbCatalogObject::parse(&json!("users")).unwrap();
        assert_eq!(legacy.name, "users");
        assert_eq!(legacy.kind, None);
        assert_eq!(legacy.estimated_rows, None);
        assert_eq!(db_row_count(&json!(0)), Some(0));
        assert_eq!(db_row_count(&json!(-1)), None);
    }

    #[test]
    fn quotes_identifiers_by_driver_and_escapes_literals() {
        assert_eq!(DbDialect::Sqlite.quote_identifier("a\"b"), "\"a\"\"b\"");
        assert_eq!(DbDialect::Mysql.quote_identifier("a`b"), "`a``b`");
        assert_eq!(DbDialect::Postgres.quote_identifier("x"), "\"x\"");
        assert_eq!(
            sql_literal(DbDialect::Sqlite, &json!("O'Reilly")),
            "'O''Reilly'"
        );
    }
    #[test]
    fn where_order_and_dml_require_primary_keys() {
        assert_eq!(
            build_order_by(DbDialect::Sqlite, "name", true),
            "ORDER BY \"name\" DESC"
        );
        assert_eq!(
            build_where(DbDialect::Postgres, "x", "=", Some(&Value::Null)).unwrap(),
            "\"x\" IS NULL"
        );
        assert_eq!(
            build_where(DbDialect::Mysql, "x", "LIKE", Some(&json!("a%"))).unwrap(),
            "`x` LIKE 'a%'"
        );
        assert!(build_update(DbDialect::Sqlite, "", "t", &[("v".into(), json!(1))], &[]).is_err());
        assert_eq!(
            build_update(
                DbDialect::Sqlite,
                "",
                "t",
                &[("v".into(), json!(1))],
                &[("id".into(), json!(2))]
            )
            .unwrap(),
            "UPDATE \"t\" SET \"v\" = 1 WHERE \"id\" = 2"
        );
        assert_eq!(
            build_insert(DbDialect::Sqlite, "", "t", &[("v".into(), Value::Null)]).unwrap(),
            "INSERT INTO \"t\" (\"v\") VALUES (NULL)"
        );
        assert_eq!(
            build_delete(DbDialect::Sqlite, "", "t", &[("id".into(), json!(2))]).unwrap(),
            "DELETE FROM \"t\" WHERE \"id\" = 2"
        );
    }
}
