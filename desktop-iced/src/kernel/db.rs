use super::KernelClient;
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
        url.query_pairs_mut().append_pair("include_ddl", "true");
        let response = self.http.get(url).send()?;
        let status = response.status();
        let text = response.text()?;
        if !status.is_success() {
            bail!("DB schema HTTP {status}: {text}");
        }
        serde_json::from_str(&text).context("invalid DB schema response")
    }
    pub fn db_tables(&self, target: &Value, schema: &str) -> Result<Vec<String>> {
        let mut tables = Vec::new();
        let mut offset = 0u64;
        for _ in 0..20 {
            let mut args = target.clone();
            args["offset"] = Value::String(offset.to_string());
            args["limit"] = Value::String("500".into());
            let page = self.db_schema(&args, Some(schema), None)?;
            if let Some(items) = page["tables"].as_array() {
                tables.extend(
                    items
                        .iter()
                        .filter_map(|t| t.as_str().or_else(|| t["name"].as_str()))
                        .map(str::to_owned),
                );
            }
            match page["next_offset"].as_u64() {
                Some(next) if next > offset => offset = next,
                _ => break,
            }
        }
        Ok(tables)
    }
    pub fn db_query(&self, payload: &Value) -> Result<Value> {
        self.send_json(Method::POST, &format!("{DB_API}query"), payload, false)
    }
    pub fn db_execute(&self, payload: &Value) -> Result<Value> {
        self.send_json(Method::POST, &format!("{DB_API}execute"), payload, false)
    }
    pub fn db_explain(&self, payload: &Value) -> Result<Value> {
        self.send_json(Method::POST, &format!("{DB_API}explain"), payload, false)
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
        let response = self.http.get(url).send()?;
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
