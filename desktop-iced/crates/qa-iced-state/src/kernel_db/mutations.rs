//! Large-cell/LOB point-read queries and SQL DML/clause builders (`ORDER BY`, `WHERE`, `INSERT`, `UPDATE`, `DELETE`).

use super::{
    BrowseInteger, BrowseKey, DB_POINT_READ_BYTES, DB_PREVIEW_BYTES, DB_PREVIEW_PREFIX, DbApiPage,
    DbBrowseQuery, DbDialect,
};
use crate::state::{DbBrowsePage, DbColumn, DbTab};
use anyhow::{Context, Result, bail};
use serde_json::Value;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BrowseLob {
    Sqlite,
    Text,
    Binary,
    Json,
}

fn lob_base_type(ty: &str) -> &str {
    ty.split_once('(').map_or(ty, |(base, _)| base).trim()
}

impl BrowseLob {
    pub(super) fn for_column(dialect: DbDialect, column: &DbColumn) -> Option<Self> {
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

    pub(super) fn transfer_value(self, dialect: DbDialect, raw: &str) -> String {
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

    pub(super) fn length(self, dialect: DbDialect, raw: &str) -> String {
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

    pub(super) fn excerpt(self, dialect: DbDialect, raw: &str) -> Option<String> {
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

pub(super) fn sql_literal(dialect: DbDialect, value: &Value) -> String {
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

/// Builds a best-effort inverse Rollback SQL script for a staged `DbCommit` plan
/// (exact `UPDATE ... SET col = <previous> WHERE <pk>` for every cell patch, plus
/// safe rollback guidance for inserts and deletes).
pub fn build_commit_rollback_sql(
    dialect: DbDialect,
    schema: &str,
    table: &str,
    commit: &crate::state::DbCommit,
) -> String {
    let mut parts = Vec::new();
    for patch in commit.patches.iter().rev() {
        let keys: Vec<(String, Value)> = patch
            .keys
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        let prev = crate::state::db_display_value(&patch.previous).clone();
        match build_update(dialect, schema, table, &[(patch.column.clone(), prev)], &keys) {
            Ok(sql) => parts.push(format!("{sql};")),
            Err(err) => parts.push(format!("-- 无法生成字段 {} 回滚语句: {err}", patch.column)),
        }
    }
    for row in commit.inserts.iter().rev() {
        let pairs: Vec<(String, Value)> = row
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        if !pairs.is_empty() {
            if let Ok(sql) = build_delete(dialect, schema, table, &pairs) {
                parts.push(format!("-- 回滚新增行\n{sql};"));
            }
        }
    }
    for del in commit.deletes.iter().rev() {
        parts.push(format!(
            "-- 删除行回滚提示（主键 {}）：建议从事务前快照恢复整行",
            serde_json::json!(del.keys)
        ));
    }
    if parts.is_empty() {
        "-- 无可回滚变更".to_owned()
    } else {
        parts.join("\n")
    }
}

