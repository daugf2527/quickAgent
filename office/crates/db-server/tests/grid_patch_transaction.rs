use db_studio_engine::service::{Output, Service};
use serde_json::{Value, json};

#[tokio::test]
async fn stale_second_patch_rolls_back_first_patch() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().to_str().unwrap();
    let service = Service::new()?;
    for sql in [
        "CREATE TABLE notes (tenant INTEGER, id INTEGER, body TEXT, PRIMARY KEY (tenant, id))",
        "INSERT INTO notes VALUES (1, 1, NULL), (1, 2, 'original')",
        "UPDATE notes SET body = 'external' WHERE tenant = 1 AND id = 2",
    ] {
        service
            .call("execute", Some(root), json!({"sqlite_path":"grid.db", "sql":sql}), false)
            .await?;
    }

    let mut batch = json!({
        "sqlite_path":"grid.db", "schema":"main", "table":"notes",
        "patch":[
            {"column":"body", "keys":{"tenant":1,"id":1}, "previous":null, "value":"first"},
            {"column":"body", "keys":{"tenant":1,"id":2}, "previous":"original", "value":null}
        ]
    });
    let result = service.call("execute", Some(root), batch.clone(), false).await;
    assert!(matches!(result, Err(e) if e.to_string() == "row changed since preview; no changes committed"));
    assert_eq!(rows(&service, root).await?, json!([[1, null], [2, "external"]]));

    batch["patch"][1]["previous"] = json!("external");
    let result = service.call("execute", Some(root), batch, false).await?;
    assert!(matches!(result, Output::Json(v) if v["rows_affected"] == 2));
    assert_eq!(rows(&service, root).await?, json!([[1, "first"], [2, null]]));
    Ok(())
}

async fn rows(service: &Service, root: &str) -> anyhow::Result<Value> {
    match service.call(
        "query", Some(root),
        json!({"sqlite_path":"grid.db", "sql":"SELECT id, body FROM notes ORDER BY id"}),
        false,
    ).await? {
        Output::Json(mut value) => Ok(value["rows"].take()),
        Output::Xlsx(_) => anyhow::bail!("expected JSON rows"),
    }
}

#[tokio::test]
async fn mixed_grid_patch_rolls_back_update_and_insert_when_delete_is_stale() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().to_str().unwrap();
    let service = Service::new()?;
    // Apply fixture DDL directly so the test covers SQLite constraints, independently
    // of which DDL syntax the raw SQL endpoint's parser accepts.
    use sqlx::{ConnectOptions, sqlite::SqliteConnectOptions};
    let mut seed = SqliteConnectOptions::new()
        .filename(dir.path().join("grid.db"))
        .create_if_missing(true)
        .connect()
        .await?;
    sqlx::query("CREATE TABLE notes (tenant INTEGER, id INTEGER, body TEXT COLLATE NOCASE DEFAULT 'default', flag INTEGER DEFAULT 0, PRIMARY KEY (tenant, id) ON CONFLICT REPLACE)")
        .execute(&mut seed)
        .await?;
    sqlx::query("INSERT INTO notes VALUES (1, 1, NULL, 0), (1, 2, 'BEFORE', 1)")
        .execute(&mut seed)
        .await?;
    drop(seed);

    let mut batch = json!({
        "sqlite_path":"grid.db", "table":"notes",
        "grid_patch":{
            "version":1,
            "updates":[
                {"column":"body","keys":{"tenant":1,"id":1},"previous":null,"value":"updated"},
                {"column":"flag","keys":{"tenant":1,"id":1},"previous":0,"value":10}
            ],
            "inserts":[{"tenant":1,"id":3}],
            "deletes":[{"keys":{"tenant":1,"id":2},"previous":{"body":"before","flag":1}}]
        }
    });
    let result = execute(&service, root, batch.clone()).await;
    // The table's NOCASE collation must not hide the change in the snapshot.
    assert!(matches!(result, Err(e) if e.to_string() == "row changed since preview; no changes committed"));
    assert_eq!(rows(&service, root).await?, json!([[1, null], [2, "BEFORE"]]));

    batch["grid_patch"]["deletes"][0]["previous"]["body"] = json!("BEFORE");
    // The table's ON CONFLICT REPLACE clause must not silently overwrite another row.
    let mut duplicate = batch.clone();
    duplicate["grid_patch"]["inserts"][0]["id"] = json!(1);
    assert!(execute(&service, root, duplicate).await.is_err());
    assert_eq!(rows(&service, root).await?, json!([[1, null], [2, "BEFORE"]]));

    let result = execute(&service, root, batch).await?;
    assert!(matches!(result, Output::Json(v) if v["grid_patch_version"] == 1
        && v["operations_applied"] == 4 && v["rows_affected"] == 3));
    assert_eq!(rows(&service, root).await?, json!([[1, "updated"], [3, "default"]]));
    Ok(())
}

#[tokio::test]
async fn grid_patch_rejects_malformed_snapshots_and_cannot_fall_back_to_legacy_writes() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().to_str().unwrap();
    let service = Service::new()?;
    for sql in [
        "CREATE TABLE notes (tenant INTEGER, id INTEGER, body TEXT, PRIMARY KEY (tenant, id))",
        "INSERT INTO notes VALUES (1, 1, 'original')",
    ] {
        execute(&service, root, json!({"sqlite_path":"grid.db", "sql":sql})).await?;
    }
    let batch = json!({
        "sqlite_path":"grid.db", "table":"notes",
        "grid_patch":{
            "version":1,
            "updates":[], "inserts":[{"tenant":1,"id":2}],
            "deletes":[{"keys":{"tenant":1,"id":1},"previous":{"body":"original"}}]
        }
    });
    let mut missing_key = batch.clone();
    missing_key["grid_patch"]["deletes"][0]["keys"] = json!({"tenant":1});
    let mut missing_previous = batch.clone();
    missing_previous["grid_patch"]["deletes"][0]["previous"] = json!({});
    let mut with_sql = batch.clone();
    with_sql["sql"] = json!("DELETE FROM notes");
    let mut with_legacy_patch = batch.clone();
    with_legacy_patch["patch"] = json!([
        {"column":"body","keys":{"tenant":1,"id":1},"previous":"original","value":"changed"}
    ]);
    let mut old_server_view = batch;
    old_server_view.as_object_mut().unwrap().remove("grid_patch");
    for invalid in [missing_key, missing_previous, with_sql, with_legacy_patch, old_server_view] {
        assert!(execute(&service, root, invalid).await.is_err());
        assert_eq!(rows(&service, root).await?, json!([[1, "original"]]));
    }
    Ok(())
}

async fn execute(service: &Service, root: &str, payload: Value) -> anyhow::Result<Output> {
    service.call("execute", Some(root), payload, false).await
}

// Opt in with DB_STUDIO_TEST_POSTGRES=<database> and the usual PGHOST,
// PGPORT, PGUSER, PGPASSWORD variables. The role needs CREATE on this database.
#[tokio::test]
async fn postgres_grid_delete_requires_the_exact_row_snapshot() -> anyhow::Result<()> {
    use sqlx::{ConnectOptions, postgres::PgConnectOptions};

    let Ok(database) = std::env::var("DB_STUDIO_TEST_POSTGRES") else {
        return Ok(());
    };
    let host = std::env::var("PGHOST").unwrap_or_else(|_| "127.0.0.1".into());
    let port = std::env::var("PGPORT").unwrap_or_else(|_| "5432".into()).parse()?;
    let user = std::env::var("PGUSER").unwrap_or_else(|_| "postgres".into());
    let password = std::env::var("PGPASSWORD").ok();
    let mut options = PgConnectOptions::new()
        .host(&host).port(port).username(&user).database(&database);
    if let Some(password) = &password {
        options = options.password(password);
    }
    let mut seed = options.connect().await?;
    let dir = tempfile::tempdir()?;
    let root = dir.path().to_str().unwrap();
    let service = Service::new()?;
    let schema = format!("grid_patch_{}", uuid::Uuid::new_v4().simple());
    let source = format!("{schema}.notes");
    sqlx::query(&format!("CREATE SCHEMA {schema}")).execute(&mut seed).await?;
    let result = async {
        service.call("save_connection", Some(root), json!({
            "id":schema, "name":schema, "driver":"postgres", "host":host,
            "port":port, "database":database, "username":user, "password":password,
        }), false).await?;
        postgres_delete_fixture(&service, root, &schema, &source, &mut seed).await
    }.await;
    let cleanup = sqlx::query(&format!("DROP SCHEMA {schema} CASCADE")).execute(&mut seed).await;
    let remove = service.delete(Some(root), &schema);
    result?;
    cleanup?;
    remove?;
    Ok(())
}

async fn postgres_delete_fixture(
    service: &Service, root: &str, schema: &str, source: &str, seed: &mut sqlx::PgConnection,
) -> anyhow::Result<()> {
    use sqlx::Row;

    sqlx::query(&format!("CREATE TABLE {source} (
        id uuid PRIMARY KEY, body char(4), n smallint, wide bigint, amount numeric,
        doc json, docb jsonb, sql_null json, arr json[], f real, d double precision,
        special double precision, stamp timestamp(3))"))
        .execute(&mut *seed).await?;
    let first = "2718e2d7-e7ea-4f3b-9e78-49a2f4ca7dfe";
    let target = "3418e2d7-e7ea-4f3b-9e78-49a2f4ca7dfe";
    let added = "4518e2d7-e7ea-4f3b-9e78-49a2f4ca7dfe";
    let amount = "123456789012345678901234567890.123456789012345678901234567890";
    sqlx::query(&format!(r#"INSERT INTO {source} VALUES
        ('{first}', 'old', NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL, NULL),
        ('{target}', 'keep', 7, 9223372036854775807, {amount}, 'null',
         '[1.00, "scalar", null]', NULL, '[0:1]={{"null",NULL}}', '-0',
         '1.0000000000000002', 'NaN', '2025-03-12 10:15:20.123')"#))
        .execute(&mut *seed).await?;
    let output = service.call("query", Some(root), json!({
        "connection_id":schema, "sql":format!("SELECT * FROM {source} ORDER BY id"), "grid_snapshot":true,
    }), false).await?;
    let Output::Json(page) = output else {
        anyhow::bail!("expected JSON rows")
    };
    assert_eq!(page["editable_table"]["table"], "notes");
    let column_names = page["columns"].as_array().unwrap();
    let row = page["rows"][1].as_array().unwrap();
    let previous = column_names.iter().zip(row)
        .map(|(c, v)| (c["name"].as_str().unwrap(), v.clone()))
        .filter(|(c, _)| *c != "id")
        .collect::<std::collections::BTreeMap<_, _>>();
    assert_eq!(previous["doc"], json!("null"));
    assert_eq!(previous["sql_null"], Value::Null);
    assert_eq!(previous["amount"], json!(amount));
    assert_eq!(previous["f"], json!("-0"));
    let batch = json!({
        "connection_id":schema, "schema":schema, "table":"notes",
        "grid_patch":{
            "version":1,
            "updates":[{"column":"body", "keys":{"id":first},
                "previous":page["rows"][0][1], "value":"new"}],
            "inserts":[{"id":added}],
            "deletes":[{"keys":{"id":target}, "previous":previous}],
        },
    });
    // Exercise the real JSON transport, including the exact float string.
    let batch: Value = serde_json::from_str(&serde_json::to_string(&batch)?)?;
    let restore_amount = format!("amount = {amount}");
    for (edit, restore) in [
        ("amount = (amount::text || '0')::numeric", restore_amount.as_str()),
        (r#"doc = '"null"'"#, "doc = 'null'"),
        ("doc = NULL", "doc = 'null'"),
        ("sql_null = 'null'", "sql_null = NULL"),
        ("doc = ' null '", "doc = 'null'"),
        (r#"docb = '[1.0, "scalar", null]'"#, r#"docb = '[1.00, "scalar", null]'"#),
        (r#"arr = '{"null",NULL}'"#, r#"arr = '[0:1]={"null",NULL}'"#),
        ("arr = '[0:1]={NULL,NULL}'", r#"arr = '[0:1]={"null",NULL}'"#),
        ("f = '0'", "f = '-0'"),
        ("d = '1'", "d = '1.0000000000000002'"),
        ("special = 'Infinity'", "special = 'NaN'"),
    ] {
        sqlx::query(&format!("UPDATE {source} SET {edit} WHERE id = '{target}'"))
            .execute(&mut *seed).await?;
        let result = execute(service, root, batch.clone()).await;
        assert!(matches!(result, Err(ref e) if e.to_string() == "row changed since preview; no changes committed"),
            "expected a stale conflict after {edit}: {:?}", result.err());
        let rows = sqlx::query(&format!("SELECT id::text, body::text FROM {source} ORDER BY id"))
            .fetch_all(&mut *seed).await?;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].get::<String, _>(1), "old");
        assert_eq!(rows[1].get::<String, _>(0), target);
        sqlx::query(&format!("UPDATE {source} SET {restore} WHERE id = '{target}'"))
            .execute(&mut *seed).await?;
    }
    let result = execute(service, root, batch).await?;
    assert!(matches!(result, Output::Json(v) if v["rows_affected"] == 3));
    let rows = sqlx::query(&format!("SELECT id::text, body::text FROM {source} ORDER BY id"))
        .fetch_all(seed).await?;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].get::<String, _>(1), "new");
    assert_eq!(rows[1].get::<String, _>(0), added);
    Ok(())
}
