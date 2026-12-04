//! Run on demand with `cargo test -p db-studio-engine --test large_table -- --ignored --nocapture`.
use db_studio_engine::service::{Output, Service};
use serde_json::json;
use std::time::Instant;

#[tokio::test]
#[ignore = "builds a local synthetic database with five million rows"]
async fn five_million_rows() -> anyhow::Result<()> {
    let workspace = tempfile::tempdir()?;
    let root = workspace.path().to_str().unwrap();
    let file = workspace.path().join("synthetic.db");
    {
        use sqlx::{
            Connection,
            sqlite::{SqliteConnectOptions, SqliteConnection},
        };
        let mut connection = SqliteConnection::connect_with(
            &SqliteConnectOptions::new()
                .filename(file)
                .create_if_missing(true),
        )
        .await?;
        sqlx::query("CREATE TABLE items (id INTEGER PRIMARY KEY, label TEXT NOT NULL)")
            .execute(&mut connection)
            .await?;
        sqlx::query("WITH RECURSIVE n(i) AS (VALUES(1) UNION ALL SELECT i+1 FROM n WHERE i<5000000) INSERT INTO items SELECT i, 'synthetic' FROM n").execute(&mut connection).await?;
        connection.close().await?;
    }
    let service = Service::new()?;
    for (name, sql, offset, expected, params) in [
        ("first_page", "SELECT * FROM items ORDER BY id", 0, 1, json!([])),
        (
            "middle_offset_page",
            "SELECT * FROM items ORDER BY id",
            2_500_000,
            2_500_001,
            json!([]),
        ),
        ("middle_keyset_page", "SELECT * FROM items WHERE id > ? ORDER BY id", 0, 2_500_001, json!([2_500_000])), 
        ("explicit_count", "SELECT COUNT(*) FROM items", 0, 5_000_000, json!([])),
    ] {
        let mut timings = Vec::new();
        for _ in 0..5 {
            let start = Instant::now();
            let result = service
                .call(
                    "query",
                    Some(root),
                    json!({"sqlite_path":"synthetic.db", "sql":sql, "limit":50, "offset":offset, "params":params}),
                    false,
                )
                .await?;
            timings.push(start.elapsed().as_secs_f64() * 1000.);
            let Output::Json(result) = result else {
                anyhow::bail!("expected rows")
            };
            assert_eq!(result["rows"][0][0], expected);
            if name != "explicit_count" {
                assert_eq!(result["rows"].as_array().unwrap().len(), 50);
                assert_eq!(result["next_offset"], offset + 50);
            }
        }
        timings.sort_by(f64::total_cmp);
        println!(
            "{name} samples=5 min_ms={:.2} median_ms={:.2} max_ms={:.2}",
            timings[0], timings[2], timings[4]
        );
    }
    Ok(())
}
