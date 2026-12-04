use crate::{
    config::Kind,
    drivers::{self, Command, DbDriver, Driver},
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub(crate) const MYSQL_UNSUPPORTED: &str =
    "MySQL grid writes require verified transactional storage; no changes committed";
const MAX_CHANGES: usize = 1000;
type Values = BTreeMap<String, Value>;

#[derive(Deserialize)]
pub(crate) struct Patch {
    pub column: String,
    pub keys: Values,
    pub previous: Value,
    pub value: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Update {
    column: String,
    keys: Values,
    previous: Value,
    value: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Delete {
    keys: Values,
    previous: Values,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct GridPatch {
    version: u32,
    updates: Vec<Update>,
    inserts: Vec<Values>,
    deletes: Vec<Delete>,
}

pub(crate) fn require_transactional_driver(kind: Kind) -> Result<()> {
    // A separate catalog lookup does not protect against ALTER TABLE ENGINE,
    // and beginning a MySQL transaction does not make MyISAM transactional.
    ensure!(kind != Kind::Mysql, "{MYSQL_UNSUPPORTED}");
    Ok(())
}

impl GridPatch {
    pub(crate) async fn commands(
        &self,
        d: &Driver,
        kind: Kind,
        schema: &str,
        table: &str,
    ) -> Result<(Vec<Command>, usize)> {
        ensure!(self.version == 1, "unsupported grid patch version");
        require_transactional_driver(kind)?;
        let count = self.updates.len() + self.inserts.len() + self.deletes.len();
        ensure!(
            (1..=MAX_CHANGES).contains(&count),
            "grid patch must contain 1..1000 changes"
        );
        let detail = d.describe_table(schema, table, false).await?;
        ensure!(
            detail["kind"] == "table",
            "grid patch requires a base table"
        );
        let keys: Vec<String> = serde_json::from_value(detail["primary_key"].clone())
            .context("invalid table key metadata")?;
        let columns: Vec<Column> =
            serde_json::from_value(detail["columns"].clone()).context("invalid column metadata")?;
        ensure!(
            !keys.is_empty() && keys.iter().collect::<BTreeSet<_>>().len() == keys.len(),
            "grid patch requires a primary key"
        );
        let columns: Columns = columns.into_iter().map(|c| (c.name.clone(), c)).collect();
        ensure!(
            keys.iter().all(|k| columns.contains_key(k)),
            "invalid table key metadata"
        );
        let source = drivers::qualified(kind, schema, table)?;
        // Do not inherit a SQLite table constraint's ON CONFLICT REPLACE/IGNORE.
        let action = if kind == Kind::Sqlite {
            " OR ABORT"
        } else {
            ""
        };
        let mut commands = Vec::new();

        // Use one UPDATE per row: its entire original snapshot is tested before
        // any assignments or row triggers can change the other edited columns.
        let mut updates = BTreeMap::<String, (&Values, BTreeMap<&str, &Update>)>::new();
        for u in &self.updates {
            ensure!(
                columns.get(&u.column).is_some_and(|c| !c.generated) && !keys.contains(&u.column),
                "column is not editable"
            );
            validate_keys(&keys, &u.keys)?;
            let (_, edits) = updates
                .entry(serde_json::to_string(&u.keys)?)
                .or_insert_with(|| (&u.keys, BTreeMap::new()));
            ensure!(
                edits.insert(&u.column, u).is_none(),
                "duplicate grid cell update"
            );
        }
        for (row, edits) in updates.values() {
            let mut sql = Params::new(kind);
            let assignments = edits
                .values()
                .map(|u| {
                    let col = drivers::quote(kind, &u.column)?;
                    Ok(format!(
                        "{col} = {}",
                        sql.typed_value(&u.value, &columns[&u.column].data_type)
                    ))
                })
                .collect::<Result<Vec<_>>>()?;
            let mut filters = sql.key_filters(&keys, row, &columns)?;
            for u in edits.values() {
                filters.push(sql.filter(&u.column, &columns[&u.column].data_type, &u.previous)?);
            }
            commands.push(sql.command(format!(
                "UPDATE{action} {source} SET {} WHERE {}",
                assignments.join(", "),
                filters.join(" AND ")
            )));
        }

        for values in &self.inserts {
            ensure!(
                values
                    .keys()
                    .all(|c| columns.get(c).is_some_and(|c| !c.generated)),
                "column is not insertable"
            );
            let mut sql = Params::new(kind);
            let text = if values.is_empty() {
                format!("INSERT{action} INTO {source} DEFAULT VALUES")
            } else {
                let cols = values
                    .keys()
                    .map(|c| drivers::quote(kind, c))
                    .collect::<Result<Vec<_>>>()?;
                let args = values
                    .iter()
                    .map(|(name, value)| sql.typed_value(value, &columns[name].data_type))
                    .collect::<Vec<_>>();
                format!(
                    "INSERT{action} INTO {source} ({}) VALUES ({})",
                    cols.join(", "),
                    args.join(", ")
                )
            };
            commands.push(sql.command(text));
        }

        let mut deleted = BTreeSet::new();
        for delete in &self.deletes {
            validate_keys(&keys, &delete.keys)?;
            let key = serde_json::to_string(&delete.keys)?;
            ensure!(
                !updates.contains_key(&key) && deleted.insert(key),
                "duplicate grid row change"
            );
            ensure!(
                delete.previous.len() + keys.len() == columns.len()
                    && delete
                        .previous
                        .keys()
                        .all(|c| columns.contains_key(c) && !keys.contains(c)),
                "delete requires all original non-key column values"
            );
            let mut sql = Params::new(kind);
            let mut filters = sql.key_filters(&keys, &delete.keys, &columns)?;
            for (col, value) in &delete.previous {
                filters.push(sql.filter(col, &columns[col].data_type, value)?);
            }
            commands.push(sql.command(format!(
                "DELETE FROM {source} WHERE {}",
                filters.join(" AND ")
            )));
        }
        Ok((commands, count))
    }
}

type Columns = BTreeMap<String, Column>;

#[derive(Deserialize)]
struct Column {
    name: String,
    generated: bool,
    #[serde(rename = "type")]
    data_type: String,
}

fn validate_keys(keys: &[String], row: &Values) -> Result<()> {
    ensure!(
        row.len() == keys.len()
            && keys
                .iter()
                .all(|k| row.get(k).is_some_and(|v| !v.is_null())),
        "all non-null primary key values are required"
    );
    Ok(())
}

fn pg_cast(data_type: &str) -> Option<&'static str> {
    Some(match data_type {
        "uuid" => "uuid",
        "date" => "date",
        "time without time zone" => "time",
        "timestamp without time zone" => "timestamp",
        "timestamp with time zone" => "timestamptz",
        "smallint" => "smallint",
        "integer" => "integer",
        "bigint" => "bigint",
        "numeric" => "numeric",
        "real" => "real",
        "double precision" => "double precision",
        t if t.starts_with("numeric(") => "numeric",
        t if t.starts_with("time(") && t.ends_with(" without time zone") => "time",
        t if t.starts_with("timestamp(") && t.ends_with(" without time zone") => "timestamp",
        t if t.starts_with("timestamp(") && t.ends_with(" with time zone") => "timestamptz",
        _ => return None,
    })
}

struct Params {
    kind: Kind,
    values: Vec<Value>,
}

impl Params {
    fn new(kind: Kind) -> Self {
        Self {
            kind,
            values: Vec::new(),
        }
    }

    fn value(&mut self, value: &Value) -> String {
        if value.is_null() {
            return "NULL".into();
        }
        self.values.push(value.clone());
        drivers::placeholder(self.kind, self.values.len())
    }

    fn typed_value(&mut self, value: &Value, data_type: &str) -> String {
        if self.kind != Kind::Postgres || value.is_null() {
            return self.value(value);
        }
        if matches!(data_type, "json" | "jsonb") {
            // Send JSON scalars as JSON too, and never let blob-like JSON objects
            // take the bytea binding path. SQL NULL is handled above.
            let arg = self.value(&Value::String(value.to_string()));
            return if data_type == "json" {
                format!("CAST({arg} AS json)")
            } else {
                format!("CAST({arg} AS jsonb)")
            };
        }
        // Bind the original scalar text and cast using a fixed type name;
        // catalog text is never interpolated into a cast.
        if let Some(cast) = pg_cast(data_type) {
            if value.is_string() {
                return format!("CAST({} AS {cast})", self.value(value));
            }
            if value.is_number() {
                let arg = self.value(&Value::String(value.to_string()));
                return format!("CAST({arg} AS {cast})");
            }
        }
        self.value(value)
    }

    fn filter(&mut self, col: &str, data_type: &str, value: &Value) -> Result<String> {
        let col = drivers::quote(self.kind, col)?;
        if value.is_null() {
            return Ok(format!("{col} IS NULL"));
        }
        if self.kind == Kind::Postgres {
            return self.pg_filter(&col, data_type, value);
        }
        let collation = if self.kind == Kind::Sqlite {
            " COLLATE BINARY"
        } else {
            ""
        };
        Ok(format!("{col}{collation} = {}", self.value(value)))
    }

    fn pg_filter(&mut self, col: &str, data_type: &str, value: &Value) -> Result<String> {
        // The service masks connection secrets in returned values. Never let a
        // masked preview match the literal replacement text in a different row version.
        ensure!(
            !value.as_str().is_some_and(|s| s.contains("[redacted]")),
            "cannot use a redacted PostgreSQL snapshot for {col}"
        );
        if let Some(wire) = value.get("$pg_binary_snapshot") {
            // The parameter is bytea, not a JSON or PostgreSQL array parameter.
            // Comparing the full one-field record also checks the column type OID.
            ensure!(
                wire.get("encoding").and_then(Value::as_str) == Some("base64")
                    && wire.get("data").is_some_and(Value::is_string),
                "invalid PostgreSQL binary snapshot"
            );
            return Ok(format!(
                "pg_catalog.record_send(ROW({col})) = {}",
                self.value(wire)
            ));
        }
        Ok(match data_type {
            // json has no equality operator. jsonb equality and numeric equality
            // ignore scale, and text equality can use a nondeterministic collation.
            "json" | "jsonb" | "numeric" => {
                ensure!(value.is_string(), "expected exact PostgreSQL text for {col}");
                format!(
                    "CAST({col} AS text) COLLATE pg_catalog.\"C\" = {}",
                    self.value(value)
                )
            }
            t if t.starts_with("numeric(") => self.pg_filter(col, "numeric", value)?,
            "text" | "character varying" | "name" => {
                ensure!(value.is_string(), "expected PostgreSQL text for {col}");
                format!("{col} COLLATE pg_catalog.\"C\" = {}", self.value(value))
            }
            t if t.starts_with("character varying(") => self.pg_filter(col, "character varying", value)?,
            "character" => {
                ensure!(value.is_string(), "expected PostgreSQL text for {col}");
                // A cast to text would remove the stored padding of bpchar.
                format!(
                    "pg_catalog.bpcharsend({col}) = pg_catalog.textsend({})",
                    self.value(value)
                )
            }
            t if t.starts_with("character(") => self.pg_filter(col, "character", value)?,
            "real" | "double precision" => {
                ensure!(value.is_string(), "expected exact PostgreSQL float text for {col}");
                let send = if data_type == "real" { "float4send" } else { "float8send" };
                // PostgreSQL float equality treats +0 and -0 as equal.
                format!(
                    "pg_catalog.{send}({col}) = pg_catalog.{send}({})",
                    self.typed_value(value, data_type)
                )
            }
            "boolean" | "bytea" => format!("{col} = {}", self.value(value)),
            t if pg_cast(t).is_some() => format!("{col} = {}", self.typed_value(value, t)),
            _ => anyhow::bail!("expected exact PostgreSQL snapshot for {col} ({data_type})"),
        })
    }

    fn key_filters(
        &mut self,
        keys: &[String],
        row: &Values,
        columns: &Columns,
    ) -> Result<Vec<String>> {
        keys.iter()
            .map(|key| self.filter(key, &columns[key].data_type, &row[key]))
            .collect()
    }

    fn command(self, sql: String) -> Command {
        Command {
            sql,
            params: self.values,
            expect_one: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn postgres_guards_compare_uuid_and_text_as_the_original_scalar_types() -> Result<()> {
        let mut params = Params::new(Kind::Postgres);
        assert_eq!(
            params.filter(
                "id",
                "uuid",
                &Value::String("2718e2d7-e7ea-4f3b-9e78-49a2f4ca7dfe".into())
            )?,
            "\"id\" = CAST($1 AS uuid)"
        );
        assert_eq!(
            params.filter(
                "body",
                "character varying(16)",
                &Value::String("old".into())
            )?,
            "\"body\" COLLATE pg_catalog.\"C\" = $2"
        );
        Ok(())
    }

    #[test]
    fn postgres_guards_keep_null_json_and_typed_snapshots_distinct() -> Result<()> {
        let mut params = Params::new(Kind::Postgres);
        assert_eq!(params.filter("doc", "json", &Value::Null)?, "\"doc\" IS NULL");
        assert_eq!(
            params.filter("doc", "json", &Value::String("null".into()))?,
            "CAST(\"doc\" AS text) COLLATE pg_catalog.\"C\" = $1"
        );
        assert_eq!(
            params.filter("id", "smallint", &serde_json::json!(7))?,
            "\"id\" = CAST($2 AS smallint)"
        );
        assert_eq!(
            params.filter("n", "real", &Value::String("-0".into()))?,
            "pg_catalog.float4send(\"n\") = pg_catalog.float4send(CAST($3 AS real))"
        );
        let binary = drivers::blob(vec![0, 0, 0, 1]);
        let snapshot = serde_json::json!({"$pg_binary_snapshot": binary, "value": [null]});
        assert_eq!(
            params.filter("a", "json[]", &snapshot)?,
            "pg_catalog.record_send(ROW(\"a\")) = $4"
        );
        assert_eq!(params.values, vec![serde_json::json!("null"), serde_json::json!("7"),
            serde_json::json!("-0"), binary]);
        assert!(params.filter("a", "json[]", &serde_json::json!([null])).is_err());
        assert!(params.filter("doc", "json", &serde_json::json!("\"[redacted]\"")).is_err());
        Ok(())
    }

    #[test]
    fn mysql_fails_closed_without_an_in_transaction_engine_check() {
        assert!(require_transactional_driver(Kind::Sqlite).is_ok());
        assert!(require_transactional_driver(Kind::Postgres).is_ok());
        let error = require_transactional_driver(Kind::Mysql).unwrap_err();
        assert_eq!(error.to_string(), MYSQL_UNSUPPORTED);
    }
}
