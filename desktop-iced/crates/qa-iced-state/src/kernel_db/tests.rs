use super::*;
use qa_iced_kernel::{DbCatalogObject, db_row_count};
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

    let commit = crate::state::DbCommit {
        tab: 1,
        patches: vec![crate::state::DbCellPatch {
            column: "total_pages".into(),
            keys: std::collections::BTreeMap::from([("id".into(), json!(2))]),
            previous: json!(12),
            value: json!(0),
        }],
        inserts: Vec::new(),
        deletes: Vec::new(),
        prod: true,
        confirmed: false,
    };
    let rollback = build_commit_rollback_sql(DbDialect::Mysql, "gva", "sys_ppt_drafts", &commit);
    assert_eq!(
        rollback,
        "UPDATE `gva`.`sys_ppt_drafts` SET `total_pages` = 12 WHERE `id` = 2;"
    );
}
