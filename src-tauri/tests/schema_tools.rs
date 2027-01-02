use std::{collections::BTreeMap, time::Duration};

use rowquill::{
    catalog::{ObjectKind, ObjectRef},
    data_tools::{
        CsvOptions, ImportMapping, apply_import, compare_data, cross_source::JoinCancellation,
        export_table, parse_import,
    },
    driver,
    postgres::{
        connection::{ConnectCredentials, connect, profile_from_url},
        table::{Filter, TableBrowseRequest},
    },
    profiles::{ConnectionProfile, Engine},
    query::{QueryEvent, RunStatus},
    schema_tools::{ColumnShape, RelationShape, SchemaSnapshot, compare, load},
    session::Sessions,
};
use serde_json::json;
use tokio::time::timeout;

fn relation(schema: &str, name: &str, columns: &[&str]) -> RelationShape {
    RelationShape {
        object: ObjectRef {
            connection_id: schema.into(),
            database: "shop".into(),
            schema: Some(schema.into()),
            kind: ObjectKind::Table,
            name: name.into(),
            relation: None,
            data_type: None,
        },
        columns: columns
            .iter()
            .map(|&name| ColumnShape {
                name: name.into(),
                data_type: "integer".into(),
                nullable: true,
                default_value: None,
                special: None,
                collation: None,
            })
            .collect(),
        primary_key: Vec::new(),
        foreign_keys: Vec::new(),
        definitions: BTreeMap::new(),
        plain_table: true,
    }
}

fn page_request(object: &ObjectRef) -> TableBrowseRequest {
    TableBrowseRequest {
        object: object.clone(),
        column_rules: vec![],
        filters: vec![],
        sort: vec![],
        cursor: None,
        page_size: 100,
    }
}

fn snapshot(schema: &str, relations: Vec<RelationShape>) -> SchemaSnapshot {
    SchemaSnapshot {
        scope: ObjectRef {
            connection_id: schema.into(),
            database: "shop".into(),
            schema: Some(schema.into()),
            kind: ObjectKind::Schema,
            name: schema.into(),
            relation: None,
            data_type: None,
        },
        engine: Engine::Postgres,
        relations,
    }
}

#[test]
fn schema_diff_is_stable_and_migration_qualifies_the_destination() {
    let source = snapshot(
        "source",
        vec![
            relation("source", "order\"item", &["id", "quantity"]),
            relation("source", "customer", &["id"]),
        ],
    );
    let target = snapshot(
        "target\"shop",
        vec![
            relation("target\"shop", "old", &["unused"]),
            relation("target\"shop", "order\"item", &["id"]),
        ],
    );
    let plan = compare(&source, &target).unwrap();
    assert_eq!(plan.changes.len(), 3);
    assert_eq!(
        plan.changes
            .iter()
            .filter(|change| change.sql.is_some())
            .count(),
        2
    );
    assert!(
        plan.changes.iter().any(
            |change| change.sql.as_deref().is_some_and(|sql| sql.contains(
                "ALTER TABLE \"target\"\"shop\".\"order\"\"item\" ADD COLUMN \"quantity\" integer"
            ))
        )
    );
    assert!(
        plan.changes
            .iter()
            .any(|change| change.object == "old" && change.sql.is_none())
    );
    let mut reversed = source.clone();
    reversed.relations.reverse();
    assert_eq!(
        serde_json::to_value(compare(&reversed, &target).unwrap()).unwrap(),
        serde_json::to_value(plan).unwrap()
    );
}

fn object(profile: &ConnectionProfile, schema: &str, name: &str, kind: ObjectKind) -> ObjectRef {
    ObjectRef {
        connection_id: profile.id.clone(),
        database: profile.database.clone(),
        schema: Some(schema.into()),
        kind,
        name: name.into(),
        relation: None,
        data_type: None,
    }
}

fn mapping() -> Vec<ImportMapping> {
    ["id", "note"]
        .map(|name| ImportMapping {
            source: name.into(),
            target: name.into(),
        })
        .into()
}

async fn transfer(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    source: &ObjectRef,
    target: &ObjectRef,
) {
    let bad = parse_import(b"id,note\r\n1,ok\r\n1,duplicate\r\n", "csv").unwrap();
    let error = apply_import(profile, credentials, source, bad, mapping())
        .await
        .unwrap_err();
    assert!(error.message.contains("Input row 3"), "{error:?}");
    let empty = compare_data(
        (profile, credentials, source),
        (profile, credentials, target),
    )
    .await
    .unwrap();
    assert_eq!(empty.added + empty.removed + empty.changed + empty.equal, 0);

    let rows = parse_import(br#"[{"id":9007199254740993,"note":"first\nline"},{"id":2,"note":null},{"id":3,"note":""}]"#, "json").unwrap();
    assert_eq!(
        rows.preview().sample[0][0].as_deref(),
        Some("9007199254740993")
    );
    assert_eq!(
        apply_import(profile, credentials, source, rows, mapping())
            .await
            .unwrap()
            .inserted,
        3
    );
    let target_rows = parse_import(b"id,note\r\n2,\r\n3,\r\n4,target only\r\n", "csv").unwrap();
    assert_eq!(
        apply_import(profile, credentials, target, target_rows, mapping())
            .await
            .unwrap()
            .inserted,
        3
    );
    let diff = compare_data(
        (profile, credentials, source),
        (profile, credentials, target),
    )
    .await
    .unwrap();
    assert_eq!(
        (diff.added, diff.changed, diff.removed, diff.equal),
        (1, 1, 1, 1)
    );
    assert_eq!(
        diff.changes
            .iter()
            .find(|change| change.kind == "changed")
            .unwrap()
            .after
            .as_ref()
            .unwrap()[1]
            .value,
        None
    );

    let directory = tempfile::tempdir().unwrap();
    let csv = directory.path().join("data.csv");
    assert_eq!(
        export_table(
            profile,
            credentials,
            source,
            &csv,
            Default::default(),
            &Default::default()
        )
        .await
        .unwrap()
        .rows,
        3
    );
    let exported = std::fs::read_to_string(csv).unwrap();
    assert!(exported.contains("2,\\N\r\n"));
    assert!(exported.contains("9007199254740993,\"first\nline\""));
}

#[test]
fn import_preview_reports_row_width_and_nested_json_without_losing_decimal_precision() {
    let csv = parse_import(
        b"id,note\r\n1,\"first\nline\"\r\n2,extra,field\r\n3,\\N\r\n4,\\\\N\r\n",
        "csv",
    )
    .unwrap()
    .preview();
    assert_eq!(csv.sample[0][1].as_deref(), Some("first\nline"));
    assert_eq!(csv.issues[0].line, 4);
    assert_eq!(csv.sample[1][1], None);
    assert_eq!(csv.sample[2][1].as_deref(), Some("\\N"));
    let json = parse_import(
        br#"[{"note":12345678901234567890.0010},{"note":{"nested":true}},{"note":1,"note":2}]"#,
        "json",
    )
    .unwrap()
    .preview();
    assert_eq!(
        json.sample[0][0].as_deref(),
        Some("12345678901234567890.0010")
    );
    assert_eq!(
        json.issues
            .iter()
            .map(|entry| entry.line)
            .collect::<Vec<_>>(),
        [2, 3]
    );
}

#[tokio::test]
async fn sqlite_schema_and_transfers_keep_composite_keys_and_stream_past_the_grid_limit() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("fixture.csv");
    let profile: ConnectionProfile = serde_json::from_value(json!({
        "id": uuid::Uuid::new_v4().to_string(), "label": "SQLite fixture", "engine": "sqlite", "database": "fixture.sqlite",
        "sqlitePath": path, "environment": "local", "saveHistory": false
    })).unwrap();
    let fixture = rusqlite::Connection::open(&path).unwrap();
    fixture.execute_batch("CREATE TABLE parent(a INTEGER,b INTEGER, PRIMARY KEY(b,a));
        CREATE TABLE child(x INTEGER,y INTEGER, FOREIGN KEY(x,y) REFERENCES parent ON DELETE CASCADE);
        INSERT INTO parent VALUES (2,7), (3,7);
        INSERT INTO child VALUES (7,3);
        CREATE INDEX child_key ON child(x,y); CREATE VIEW child_view AS SELECT * FROM child;
        CREATE TABLE left_data(id BIGINT PRIMARY KEY,note TEXT);
        CREATE TABLE right_data(id BIGINT PRIMARY KEY,note TEXT);
        CREATE TABLE bulk(id INTEGER PRIMARY KEY,note TEXT);
        WITH RECURSIVE rows(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM rows WHERE n<10005)
        INSERT INTO bulk SELECT n,'=fixture' FROM rows;").unwrap();
    let scope = object(&profile, "main", "main", ObjectKind::Schema);
    let snapshot = load(&profile, Default::default(), &scope).await.unwrap();
    let child = snapshot
        .relations
        .iter()
        .find(|relation| relation.object.name == "child")
        .unwrap();
    assert_eq!(child.foreign_keys[0].columns, ["x", "y"]);
    assert_eq!(child.foreign_keys[0].target_columns, ["b", "a"]);
    assert!(child.foreign_keys[0].rules.contains("CASCADE"));
    let page = driver::browse(&profile, Default::default(), &page_request(&child.object))
        .await
        .unwrap();
    assert_eq!(page.foreign_keys, child.foreign_keys);
    let key = &page.foreign_keys[0];
    let mut request = page_request(&key.target);
    request.filters = key
        .target_columns
        .iter()
        .zip(&page.rows[0].cells)
        .map(|(column, value)| Filter {
            column: column.clone(),
            value: value.clone(),
        })
        .collect();
    let parent = driver::browse_page(&profile, Default::default(), &request, true)
        .await
        .unwrap();
    assert_eq!(parent.rows.len(), 1);
    assert_eq!(parent.rows[0].cells, [Some("3".into()), Some("7".into())]);
    assert!(child.definitions.contains_key("Index · child_key"));
    assert!(compare(&snapshot, &snapshot).unwrap().changes.is_empty());
    transfer(
        &profile,
        Default::default(),
        &object(&profile, "main", "left_data", ObjectKind::Table),
        &object(&profile, "main", "right_data", ObjectKind::Table),
    )
    .await;
    let csv = directory.path().join("bulk.csv");
    let bulk = object(&profile, "main", "bulk", ObjectKind::Table);
    let extra = (0..200)
        .map(|index| format!("CREATE TABLE extra_{index}(id INTEGER);"))
        .collect::<String>();
    fixture.execute_batch(&extra).unwrap();
    assert_eq!(
        load(&profile, Default::default(), &scope)
            .await
            .unwrap_err()
            .code,
        "schema_size"
    );
    assert_eq!(
        export_table(
            &profile,
            Default::default(),
            &bulk,
            &path,
            Default::default(),
            &Default::default()
        )
        .await
        .unwrap_err()
        .code,
        "data_file"
    );
    assert_eq!(
        export_table(
            &profile,
            Default::default(),
            &bulk,
            &csv,
            CsvOptions {
                neutralize: true,
                utf8_bom: true
            },
            &Default::default()
        )
        .await
        .unwrap()
        .rows,
        10005
    );
    assert!(
        std::fs::read_to_string(csv)
            .unwrap()
            .strip_prefix('\u{feff}')
            .expect("the file starts with a byte order mark")
            .contains("10005,'=fixture")
    );
    assert_eq!(
        compare_data(
            (&profile, Default::default(), &bulk),
            (&profile, Default::default(), &bulk)
        )
        .await
        .unwrap_err()
        .code,
        "data_size"
    );
}

#[tokio::test]
async fn cancelled_export_keeps_the_previous_file() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("fixture.sqlite");
    let profile: ConnectionProfile = serde_json::from_value(json!({
        "id": uuid::Uuid::new_v4().to_string(), "label": "SQLite fixture", "engine": "sqlite", "database": "fixture.sqlite",
        "sqlitePath": path, "environment": "local", "saveHistory": false
    })).unwrap();
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE bulk(id INTEGER PRIMARY KEY);
             WITH RECURSIVE rows(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM rows WHERE n<10005)
             INSERT INTO bulk SELECT n FROM rows;",
        )
        .unwrap();
    let bulk = object(&profile, "main", "bulk", ObjectKind::Table);
    let csv = directory.path().join("bulk.csv");
    std::fs::write(&csv, "previous").unwrap();
    let cancel = JoinCancellation::default();
    cancel.cancel();
    let error = export_table(
        &profile,
        Default::default(),
        &bulk,
        &csv,
        Default::default(),
        &cancel,
    )
    .await
    .err()
    .unwrap();
    assert_eq!(error.code, "export_cancelled");
    assert_eq!(std::fs::read_to_string(&csv).unwrap(), "previous");
    timeout(Duration::from_secs(2), async {
        while std::fs::read_dir(directory.path()).unwrap().count() != 2 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("only the CSV and the database remain");
}

#[tokio::test]
async fn sqlite_export_cancelled_mid_read_leaves_no_file() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("fixture.sqlite");
    let profile: ConnectionProfile = serde_json::from_value(json!({
        "id": uuid::Uuid::new_v4().to_string(), "label": "SQLite fixture", "engine": "sqlite", "database": "fixture.sqlite",
        "sqlitePath": path, "environment": "local", "saveHistory": false
    })).unwrap();
    // The virtual column costs milliseconds per row, so the read cannot finish before the cancel.
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE slow(id INTEGER PRIMARY KEY, size INTEGER AS (length(replace(hex(zeroblob(500000)), '0', '1'))) VIRTUAL);
             WITH RECURSIVE rows(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM rows WHERE n<10000)
             INSERT INTO slow(id) SELECT n FROM rows;",
        )
        .unwrap();
    let slow = object(&profile, "main", "slow", ObjectKind::Table);
    let csv = directory.path().join("slow.csv");
    std::fs::write(&csv, "previous").unwrap();
    let files = || std::fs::read_dir(directory.path()).unwrap().count();
    let cancel = JoinCancellation::default();
    let (result, ()) = tokio::join!(
        export_table(
            &profile,
            Default::default(),
            &slow,
            &csv,
            Default::default(),
            &cancel
        ),
        async {
            timeout(Duration::from_secs(10), async {
                while files() != 3 {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .expect("the temporary file appears");
            cancel.cancel();
        }
    );
    assert_eq!(result.unwrap_err().code, "export_cancelled");
    assert_eq!(std::fs::read_to_string(&csv).unwrap(), "previous");
    timeout(Duration::from_secs(2), async {
        while files() != 2 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("only the CSV and the database remain");
}

async fn mysql_admin(profile: &ConnectionProfile, password: &str) -> mysql_async::Conn {
    use mysql_async::{Conn, OptsBuilder, SslOpts};
    let ca = std::fs::read(std::env::var_os("ROWQUILL_TEST_MYSQL_CA").unwrap()).unwrap();
    Conn::new(
        OptsBuilder::default()
            .ip_or_hostname("localhost")
            .tcp_port(profile.port)
            .user(Some("rowquill"))
            .pass(Some(password))
            .db_name(Some("rowquill"))
            .prefer_socket(false)
            .ssl_opts(SslOpts::default().with_root_certs(vec![ca.into()])),
    )
    .await
    .unwrap()
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_cancelled_export_stops_the_server_query() {
    use mysql_async::prelude::Queryable;
    let profile = mysql_profile();
    let password = std::env::var("ROWQUILL_TEST_MYSQL_PASSWORD").unwrap();
    let mut admin = mysql_admin(&profile, &password).await;
    let name = format!("rq_cancel_{}", uuid::Uuid::new_v4().simple());
    // Each row costs the server milliseconds, so reading them all takes far longer than the check.
    // The column is added after the rows, so creating them does not pay that cost.
    for sql in [
        format!("CREATE TABLE {name}(id INT PRIMARY KEY)"),
        "SET SESSION cte_max_recursion_depth = 5000".into(),
        format!(
            "INSERT INTO {name}(id) WITH RECURSIVE r(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM r WHERE n<5000) SELECT n FROM r"
        ),
        format!(
            "ALTER TABLE {name} ADD note CHAR(128) AS (SHA2(REPEAT(CHAR(65 + id % 26), 4000000), 512)) VIRTUAL"
        ),
    ] {
        admin.query_drop(sql).await.unwrap();
    }
    let table = object(&profile, "rowquill", &name, ObjectKind::Table);
    let directory = tempfile::tempdir().unwrap();
    let csv = directory.path().join("slow.csv");
    std::fs::write(&csv, "previous").unwrap();
    let running = format!(
        "SELECT ID FROM information_schema.PROCESSLIST WHERE COMMAND IN ('Query','Execute') AND INFO LIKE '%{name}%' AND ID<>CONNECTION_ID()"
    );
    let cancel = JoinCancellation::default();
    let credentials = ConnectCredentials {
        database: Some(&password),
        ..Default::default()
    };
    let export = timeout(
        Duration::from_secs(30),
        export_table(
            &profile,
            credentials,
            &table,
            &csv,
            Default::default(),
            &cancel,
        ),
    );
    let stop = async {
        // Rows in the temporary file show the result is streaming; only then is there a rest to drain.
        let started = timeout(Duration::from_secs(20), async {
            while !std::fs::read_dir(directory.path()).unwrap().any(|entry| {
                let path = entry.unwrap().path();
                path != csv && std::fs::metadata(path).is_ok_and(|file| file.len() > 0)
            }) {
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
        .await;
        let seen = admin.query::<u64, _>(&running).await.unwrap().len();
        cancel.cancel();
        (started, seen)
    };
    let (result, (started, seen)) = tokio::join!(export, stop);
    let stopped = timeout(Duration::from_secs(10), async {
        while !admin.query::<u64, _>(&running).await.unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    for id in admin.query::<u64, _>(&running).await.unwrap() {
        admin.query_drop(format!("KILL QUERY {id}")).await.unwrap();
    }
    admin
        .query_drop(format!("DROP TABLE {name}"))
        .await
        .unwrap();
    started.expect("no row arrived");
    assert_eq!(seen, 1, "the export query was not running");
    let error = result.expect("cancel must end the export").unwrap_err();
    assert_eq!(error.code, "export_cancelled");
    stopped.expect("the server query must stop");
    assert_eq!(std::fs::read_to_string(&csv).unwrap(), "previous");
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL server"]
async fn postgres_cancelled_export_stops_the_server_query() {
    let (profile, password) =
        profile_from_url(&std::env::var("ROWQUILL_TEST_PG_URL").expect("disposable PostgreSQL"))
            .unwrap();
    let password = password.as_deref().map(String::as_str);
    let db = connect(&profile, password).await.unwrap();
    let name = format!("rq_cancel_{}", uuid::Uuid::new_v4().simple());
    // Export accepts only tables, so a row policy that the reader cannot bypass makes one slow.
    db.client
        .batch_execute(&format!(
            "CREATE ROLE {name} LOGIN PASSWORD '{name}';
             CREATE SCHEMA {name}; GRANT USAGE ON SCHEMA {name} TO {name};
             CREATE TABLE {name}.{name} AS SELECT g AS id FROM generate_series(1, 2000) g;
             GRANT SELECT ON {name}.{name} TO {name};
             ALTER TABLE {name}.{name} ENABLE ROW LEVEL SECURITY;
             CREATE POLICY slow ON {name}.{name} USING (pg_sleep(0.05)::text = '')"
        ))
        .await
        .unwrap();
    let reader = ConnectionProfile {
        user: name.clone(),
        ..profile.clone()
    };
    let table = object(&reader, &name, &name, ObjectKind::Table);
    let directory = tempfile::tempdir().unwrap();
    let csv = directory.path().join("slow.csv");
    std::fs::write(&csv, "previous").unwrap();
    let active = format!(
        "SELECT count(*) FROM pg_stat_activity WHERE state='active' AND query LIKE '%{name}%' AND pid<>pg_backend_pid()"
    );
    let count = async || {
        db.client
            .query_one(&active, &[])
            .await
            .unwrap()
            .get::<_, i64>(0)
    };
    let cancel = JoinCancellation::default();
    let credentials = ConnectCredentials {
        database: Some(&name),
        ..Default::default()
    };
    let export = timeout(
        Duration::from_secs(3),
        export_table(
            &reader,
            credentials,
            &table,
            &csv,
            Default::default(),
            &cancel,
        ),
    );
    let stop = async {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let running = count().await;
        cancel.cancel();
        running
    };
    let (result, running) = tokio::join!(export, stop);
    let stopped = timeout(Duration::from_secs(5), async {
        while count().await != 0 {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await;
    db.client
        .batch_execute(&format!("DROP SCHEMA {name} CASCADE; DROP ROLE {name}"))
        .await
        .unwrap();
    assert_eq!(running, 1, "the export query was not running: {result:?}");
    let error = result.expect("cancel must end the export").unwrap_err();
    assert_eq!(error.code, "export_cancelled");
    stopped.expect("the server query must stop");
    assert_eq!(std::fs::read_to_string(&csv).unwrap(), "previous");
    assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL server"]
async fn postgres_comparison_ignores_role_time_zones() {
    let (profile, password) =
        profile_from_url(&std::env::var("ROWQUILL_TEST_PG_URL").expect("disposable PostgreSQL"))
            .unwrap();
    let password = password.as_deref().map(String::as_str);
    let db = connect(&profile, password).await.unwrap();
    let name = format!("rq_zone_{}", uuid::Uuid::new_v4().simple());
    db.client
        .batch_execute(&format!(
            "CREATE ROLE {name} LOGIN PASSWORD '{name}';
             ALTER ROLE {name} SET TimeZone = 'Asia/Tokyo';
             CREATE SCHEMA {name}; GRANT USAGE ON SCHEMA {name} TO {name};
             CREATE TABLE {name}.left_data (id integer PRIMARY KEY, at timestamptz);
             CREATE TABLE {name}.right_data (id integer PRIMARY KEY, at timestamptz);
             INSERT INTO {name}.left_data VALUES (1, '2026-01-02 03:04:05+00');
             INSERT INTO {name}.right_data VALUES (1, '2026-01-02 03:04:05+00');
             GRANT SELECT ON {name}.left_data, {name}.right_data TO {name}"
        ))
        .await
        .unwrap();
    let reader = ConnectionProfile {
        user: name.clone(),
        ..profile.clone()
    };
    let diff = compare_data(
        (
            &profile,
            ConnectCredentials {
                database: password,
                ..Default::default()
            },
            &object(&profile, &name, "left_data", ObjectKind::Table),
        ),
        (
            &reader,
            ConnectCredentials {
                database: Some(&name),
                ..Default::default()
            },
            &object(&reader, &name, "right_data", ObjectKind::Table),
        ),
    )
    .await;
    // Unwrap only after cleanup, so a failure leaves no role behind.
    db.client
        .batch_execute(&format!("DROP SCHEMA {name} CASCADE; DROP ROLE {name}"))
        .await
        .unwrap();
    let diff = diff.unwrap();
    assert_eq!((diff.changed, diff.equal), (0, 1));
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL server"]
async fn postgres_schema_metadata_migration_and_transfers() {
    let (profile, password) =
        profile_from_url(&std::env::var("ROWQUILL_TEST_PG_URL").expect("disposable PostgreSQL"))
            .unwrap();
    let password = password.as_deref().map(String::as_str);
    let credentials = ConnectCredentials {
        database: password,
        ..Default::default()
    };
    let db = connect(&profile, password).await.unwrap();
    let id = uuid::Uuid::new_v4().simple();
    let source = format!("rq_m3_source_{id}");
    let target = format!("rq_m3_target_{id}");
    db.client.batch_execute(&format!("CREATE SCHEMA {source}; CREATE SCHEMA {target};
        CREATE TABLE {source}.orders(id BIGINT PRIMARY KEY,note TEXT);
        CREATE TABLE {target}.orders(id BIGINT PRIMARY KEY);
        CREATE TABLE {source}.parent(a integer,b integer,PRIMARY KEY(b,a));
        CREATE TABLE {source}.manual_pk(id integer PRIMARY KEY DEFERRABLE);
        CREATE TABLE {source}.child(id integer PRIMARY KEY,x integer,y integer, FOREIGN KEY(x,y) REFERENCES {source}.parent(b,a) ON DELETE CASCADE);
        CREATE INDEX child_position ON {source}.child(y DESC) WHERE x > 0;
        CREATE VIEW {source}.child_view AS SELECT x FROM {source}.child;
        CREATE TABLE {source}.left_data(id BIGINT PRIMARY KEY,note TEXT);
        CREATE TABLE {target}.right_data(id BIGINT PRIMARY KEY,note TEXT);")).await.unwrap();
    let from = load(
        &profile,
        credentials,
        &object(&profile, &source, &source, ObjectKind::Schema),
    )
    .await
    .unwrap();
    let to = load(
        &profile,
        credentials,
        &object(&profile, &target, &target, ObjectKind::Schema),
    )
    .await
    .unwrap();
    let child = from
        .relations
        .iter()
        .find(|relation| relation.object.name == "child")
        .unwrap();
    assert_eq!(child.foreign_keys[0].target_columns, ["b", "a"]);
    assert!(child.definitions["Index · child_position"].contains("WHERE"));
    let page = driver::browse(&profile, credentials, &page_request(&child.object))
        .await
        .unwrap();
    assert_eq!(page.foreign_keys[0].columns, ["x", "y"]);
    assert_eq!(page.foreign_keys[0].target_columns, ["b", "a"]);
    assert_eq!(page.foreign_keys[0].target, child.foreign_keys[0].target);
    let diff = compare(&from, &to).unwrap();
    assert!(
        diff.changes
            .iter()
            .any(|entry| entry.object == "manual_pk" && entry.sql.is_none())
    );
    assert!(
        diff.changes
            .iter()
            .any(|entry| entry.object == "child" && entry.sql.is_none())
    );
    assert!(
        diff.changes
            .iter()
            .any(|entry| entry.object == "orders" && entry.sql.is_some())
    );
    let exists = db.client.query_one("SELECT EXISTS(SELECT 1 FROM information_schema.columns WHERE table_schema=$1 AND table_name='orders' AND column_name='note')", &[&target]).await.unwrap().get::<_, bool>(0);
    assert!(!exists, "Preview unexpectedly applied a change.");
    for change in diff.changes.iter().filter_map(|entry| entry.sql.as_deref()) {
        db.client.batch_execute(change).await.unwrap();
    }
    transfer(
        &profile,
        credentials,
        &object(&profile, &source, "left_data", ObjectKind::Table),
        &object(&profile, &target, "right_data", ObjectKind::Table),
    )
    .await;
    db.client
        .batch_execute(&format!(
            "DROP SCHEMA {source} CASCADE; DROP SCHEMA {target} CASCADE"
        ))
        .await
        .unwrap();
}

fn mysql_profile() -> ConnectionProfile {
    serde_json::from_value(json!({
        "id": uuid::Uuid::new_v4().to_string(), "label": "MySQL fixture", "engine": "mysql", "host": "localhost",
        "port": std::env::var("ROWQUILL_TEST_MYSQL_PORT").unwrap().parse::<u16>().unwrap(),
        "database": "rowquill", "user": "rowquill", "environment": "local", "saveHistory": false,
        "tls": { "mode": "verifyFull", "caPem": std::fs::read_to_string(std::env::var_os("ROWQUILL_TEST_MYSQL_CA").unwrap()).unwrap() }
    }))
    .unwrap()
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_schema_metadata_migration_and_transfers() {
    let profile = mysql_profile();
    let password = std::env::var("ROWQUILL_TEST_MYSQL_PASSWORD").unwrap();
    let credentials = ConnectCredentials {
        database: Some(&password),
        ..Default::default()
    };
    let sessions = std::sync::Arc::new(Sessions::default());
    let session = sessions
        .open("m3", &profile, Some(&password))
        .await
        .unwrap();
    let id = uuid::Uuid::new_v4().simple();
    let from = format!("m3_src_{id}");
    let to = format!("m3_dst_{id}");
    let child = format!("m3_child_{id}");
    let ddl = [
        format!("CREATE TABLE {from}(id BIGINT PRIMARY KEY,note VARCHAR(80)) ENGINE=InnoDB"),
        format!("CREATE TABLE {to}(id BIGINT PRIMARY KEY,note VARCHAR(80)) ENGINE=InnoDB"),
        format!(
            "CREATE TABLE {child}(id BIGINT PRIMARY KEY,parent BIGINT, INDEX by_parent (parent), FOREIGN KEY(parent) REFERENCES {from}(id), CHECK (id > 0)) ENGINE=InnoDB"
        ),
    ];
    for sql in ddl {
        mysql_statement(&sessions, &session, sql).await;
    }
    let schema = object(&profile, "rowquill", "rowquill", ObjectKind::Schema);
    let snapshot = load(&profile, credentials, &schema).await.unwrap();
    let relation = snapshot
        .relations
        .iter()
        .find(|relation| relation.object.name == child)
        .unwrap();
    assert_eq!(relation.foreign_keys[0].target.name, from);
    let page = driver::browse(&profile, credentials, &page_request(&relation.object))
        .await
        .unwrap();
    assert_eq!(page.foreign_keys, relation.foreign_keys);
    assert!(relation.definitions.contains_key("Index · by_parent"));
    let mut before = snapshot.clone();
    before
        .relations
        .retain(|relation| relation.object.name != from);
    let diff = compare(&snapshot, &before).unwrap();
    let sql = diff.changes[0].sql.as_deref().unwrap();
    assert!(sql.contains("ENGINE=InnoDB DEFAULT CHARACTER SET"));
    let copy = format!("m3_copy_{id}");
    mysql_statement(
        &sessions,
        &session,
        sql.replace(
            &format!("`rowquill`.`{from}`"),
            &format!("`rowquill`.`{copy}`"),
        ),
    )
    .await;
    transfer(
        &profile,
        credentials,
        &object(&profile, "rowquill", &from, ObjectKind::Table),
        &object(&profile, "rowquill", &to, ObjectKind::Table),
    )
    .await;
    for table in [child, from, to, copy] {
        mysql_statement(&sessions, &session, format!("DROP TABLE {table}")).await;
    }
}

async fn mysql_statement(sessions: &std::sync::Arc<Sessions>, session: &str, sql: String) {
    let (send, mut receive) = tokio::sync::mpsc::unbounded_channel();
    sessions
        .start(
            "m3",
            session,
            uuid::Uuid::new_v4().to_string(),
            sql,
            Box::new(move |event| send.send(event).is_ok()),
        )
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(15), async {
        while let Some(event) = receive.recv().await {
            if let QueryEvent::Finished { status, .. } = &event {
                assert!(matches!(status, RunStatus::Succeeded), "{event:?}");
                return;
            }
        }
        panic!("missing query outcome")
    })
    .await
    .unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL server"]
async fn postgres_import_stops_waiting_for_a_lock() {
    let (profile, password) =
        profile_from_url(&std::env::var("ROWQUILL_TEST_PG_URL").expect("disposable PostgreSQL"))
            .unwrap();
    let password = password.as_deref().map(String::as_str);
    let credentials = ConnectCredentials {
        database: password,
        ..Default::default()
    };
    let db = connect(&profile, password).await.unwrap();
    // A default makes the catalog read wait for the lock before the import does.
    for note in ["TEXT", "TEXT DEFAULT 'x'"] {
        let schema = format!("rq_lock_{}", uuid::Uuid::new_v4().simple());
        db.client
            .batch_execute(&format!(
                "CREATE SCHEMA {schema}; CREATE TABLE {schema}.orders(id BIGINT PRIMARY KEY,note {note})"
            ))
            .await
            .unwrap();
        db.client
            .batch_execute(&format!(
                "BEGIN; LOCK TABLE {schema}.orders IN ACCESS EXCLUSIVE MODE"
            ))
            .await
            .unwrap();
        let table = object(&profile, &schema, "orders", ObjectKind::Table);
        let file = parse_import(b"id,note\r\n1,ok\r\n", "csv").unwrap();
        let result = timeout(
            Duration::from_secs(20),
            apply_import(&profile, credentials, &table, file, mapping()),
        )
        .await;
        db.client
            .batch_execute(&format!("ROLLBACK; DROP SCHEMA {schema} CASCADE"))
            .await
            .unwrap();
        let error = result.expect("import must not wait forever").unwrap_err();
        assert_eq!(error.details.as_deref(), Some("55P03"), "{note}: {error:?}");
    }
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_import_stops_waiting_for_a_lock() {
    use mysql_async::prelude::Queryable;
    let profile = mysql_profile();
    let password = std::env::var("ROWQUILL_TEST_MYSQL_PASSWORD").unwrap();
    let credentials = ConnectCredentials {
        database: Some(&password),
        ..Default::default()
    };
    let mut blocker = mysql_admin(&profile, &password).await;
    let name = format!("rq_lock_{}", uuid::Uuid::new_v4().simple());
    blocker
        .query_drop(format!(
            "CREATE TABLE {name}(id BIGINT PRIMARY KEY,note VARCHAR(80)) ENGINE=InnoDB"
        ))
        .await
        .unwrap();
    blocker
        .query_drop(format!("LOCK TABLES {name} WRITE"))
        .await
        .unwrap();
    let table = object(&profile, "rowquill", &name, ObjectKind::Table);
    let file = parse_import(b"id,note\r\n1,ok\r\n", "csv").unwrap();
    let result = timeout(
        Duration::from_secs(20),
        apply_import(&profile, credentials, &table, file, mapping()),
    )
    .await;
    blocker.query_drop("UNLOCK TABLES").await.unwrap();
    blocker
        .query_drop(format!("DROP TABLE {name}"))
        .await
        .unwrap();
    let error = result.expect("import must not wait forever").unwrap_err();
    assert!(
        error
            .details
            .as_deref()
            .is_some_and(|details| details.starts_with("MySQL 1205 ")),
        "{error:?}"
    );
}

#[tokio::test]
async fn sqlite_real_values_export_and_compare_as_real_numbers() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("reals.sqlite");
    let profile: ConnectionProfile = serde_json::from_value(json!({
        "id": uuid::Uuid::new_v4().to_string(), "label": "SQLite fixture", "engine": "sqlite", "database": "reals.sqlite",
        "sqlitePath": path, "environment": "local", "saveHistory": false
    })).unwrap();
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "CREATE TABLE reals_left(id INTEGER PRIMARY KEY, score REAL);
            INSERT INTO reals_left VALUES (1, 1.0), (2, 1e300), (3, 0.1);
            CREATE TABLE reals_right(id INTEGER PRIMARY KEY, score REAL);
            INSERT INTO reals_right VALUES (1, 1.0), (2, 0.1), (3, 0.1);",
        )
        .unwrap();
    let left = object(&profile, "main", "reals_left", ObjectKind::Table);
    let right = object(&profile, "main", "reals_right", ObjectKind::Table);
    let csv = directory.path().join("reals.csv");
    assert_eq!(
        export_table(
            &profile,
            Default::default(),
            &left,
            &csv,
            Default::default(),
            &Default::default()
        )
        .await
        .unwrap()
        .rows,
        3
    );
    let exported = std::fs::read_to_string(csv).unwrap();
    assert!(exported.contains("1,1.0\r\n"), "{exported}");
    assert!(exported.contains("2,1e300\r\n"), "{exported}");
    assert!(exported.contains("3,0.1\r\n"), "{exported}");

    let diff = compare_data(
        (&profile, Default::default(), &left),
        (&profile, Default::default(), &right),
    )
    .await
    .unwrap();
    assert_eq!((diff.changed, diff.equal), (1, 2));
    let change = diff
        .changes
        .iter()
        .find(|change| change.kind == "changed")
        .unwrap();
    let texts = |cells: &Option<Vec<rowquill::data_tools::Cell>>| {
        cells
            .as_ref()
            .unwrap()
            .iter()
            .map(|cell| cell.value.clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        texts(&change.after),
        [Some("2".into()), Some("1e300".into())]
    );
    assert_eq!(
        texts(&change.before),
        [Some("2".into()), Some("0.1".into())]
    );
}

async fn binary_round_trip(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    source: &ObjectRef,
    target: &ObjectRef,
    columns: &[&str],
) {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("binary.csv");
    export_table(
        profile,
        credentials,
        source,
        &destination,
        Default::default(),
        &Default::default(),
    )
    .await
    .unwrap();
    let file = parse_import(&std::fs::read(destination).unwrap(), "csv").unwrap();
    let mappings = columns
        .iter()
        .map(|name| ImportMapping {
            source: (*name).into(),
            target: (*name).into(),
        })
        .collect();
    assert_eq!(
        apply_import(profile, credentials, target, file, mappings)
            .await
            .unwrap()
            .inserted,
        3
    );
    let diff = compare_data(
        (profile, credentials, source),
        (profile, credentials, target),
    )
    .await
    .unwrap();
    assert_eq!(
        (diff.added, diff.removed, diff.changed, diff.equal),
        (0, 0, 0, 3)
    );
}

#[tokio::test]
async fn sqlite_binary_and_boolean_values_survive_export_and_import() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("binary.sqlite");
    let db = rusqlite::Connection::open(&path).unwrap();
    db.execute_batch(
        "CREATE TABLE source(id INTEGER PRIMARY KEY, payload BLOB, active BOOLEAN);
        CREATE TABLE target(id INTEGER PRIMARY KEY, payload BLOB, active BOOLEAN);
        INSERT INTO source VALUES(1, X'6869', 1), (2, X'', 0), (3, NULL, NULL);",
    )
    .unwrap();
    let profile: ConnectionProfile = serde_json::from_value(json!({
        "id": uuid::Uuid::new_v4().to_string(), "label": "SQLite fixture", "engine": "sqlite", "database": "main",
        "sqlitePath": path, "environment": "local", "saveHistory": false
    }))
    .unwrap();
    let source = object(&profile, "main", "source", ObjectKind::Table);
    let target = object(&profile, "main", "target", ObjectKind::Table);
    let credentials = ConnectCredentials::default();
    binary_round_trip(
        &profile,
        credentials,
        &source,
        &target,
        &["id", "payload", "active"],
    )
    .await;
    let blobs: i64 = db
        .query_row(
            "SELECT count(*) FROM target WHERE typeof(payload) = 'blob'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(blobs, 2);
    let file = parse_import(br#"[{"id":9,"active":true}]"#, "json").unwrap();
    let mappings = ["id", "active"]
        .iter()
        .map(|name| ImportMapping {
            source: (*name).into(),
            target: (*name).into(),
        })
        .collect();
    apply_import(&profile, credentials, &target, file, mappings)
        .await
        .unwrap();
    assert!(
        db.query_row(
            "SELECT active FROM target WHERE id=9 AND active",
            [],
            |row| row.get::<_, bool>(0)
        )
        .unwrap()
    );

    let invalid = parse_import(b"id,payload\r\n10,0x11\r\n11,0xxy\r\n", "csv").unwrap();
    let mappings = ["id", "payload"]
        .into_iter()
        .map(|name| ImportMapping {
            source: name.into(),
            target: name.into(),
        })
        .collect();
    let error = apply_import(&profile, credentials, &target, invalid, mappings)
        .await
        .unwrap_err();
    assert!(error.message.contains("Input row 3"), "{error:?}");
    assert_eq!(
        db.query_row("SELECT count(*) FROM target WHERE id >= 10", [], |row| row
            .get::<_, i32>(
            0
        ))
        .unwrap(),
        0
    );
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_binary_boolean_and_timestamps_survive_export_and_import() {
    use mysql_async::prelude::Queryable;
    let profile = mysql_profile();
    let password = std::env::var("ROWQUILL_TEST_MYSQL_PASSWORD").unwrap();
    let credentials = ConnectCredentials {
        database: Some(&password),
        ..Default::default()
    };
    let mut db = mysql_admin(&profile, &password).await;
    let suffix = uuid::Uuid::new_v4().simple();
    let from = format!("rq_b_src_{suffix}");
    let to = format!("rq_b_dst_{suffix}");
    db.query_drop(format!("CREATE TABLE {from} (id int PRIMARY KEY, payload varbinary(8), active boolean,
        updated_at timestamp NOT NULL DEFAULT CURRENT_TIMESTAMP ON UPDATE CURRENT_TIMESTAMP) ENGINE=InnoDB")).await.unwrap();
    db.query_drop(format!("CREATE TABLE {to} LIKE {from}"))
        .await
        .unwrap();
    db.query_drop(format!("INSERT INTO {from} VALUES (1,X'6869',true,'2020-01-02 03:04:05'), (2,X'',false,'2020-01-02 03:04:05'), (3,NULL,NULL,'2020-01-02 03:04:05')")).await.unwrap();
    binary_round_trip(
        &profile,
        credentials,
        &object(&profile, "rowquill", &from, ObjectKind::Table),
        &object(&profile, "rowquill", &to, ObjectKind::Table),
        &["id", "payload", "active", "updated_at"],
    )
    .await;
    db.query_drop(format!("DROP TABLE {from}, {to}"))
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL server"]
async fn postgres_comparison_reports_index_and_trigger_options() {
    let (profile, password) =
        profile_from_url(&std::env::var("ROWQUILL_TEST_PG_URL").unwrap()).unwrap();
    let password = password.as_deref().map(String::as_str);
    let credentials = ConnectCredentials {
        database: password,
        ..Default::default()
    };
    let db = connect(&profile, password).await.unwrap();
    let suffix = uuid::Uuid::new_v4().simple();
    let source = format!("rq_idx_source_{suffix}");
    let target = format!("rq_idx_target_{suffix}");
    for schema in [&source, &target] {
        db.client.batch_execute(&format!(r#"CREATE SCHEMA {schema};
            CREATE TABLE {schema}."items USING literal"(id integer, note text);
            CREATE FUNCTION {schema}.audit_fn() RETURNS trigger LANGUAGE plpgsql AS 'BEGIN RETURN NEW; END';
            CREATE TRIGGER audit BEFORE INSERT ON {schema}."items USING literal" FOR EACH ROW EXECUTE FUNCTION {schema}.audit_fn();"#)).await.unwrap();
    }
    db.client
        .batch_execute(&format!(
            r#"
        CREATE INDEX by_id ON {source}."items USING literal"(id DESC NULLS LAST);
        CREATE INDEX by_note ON {source}."items USING literal"(note text_pattern_ops);
        CREATE UNIQUE INDEX one_id ON {source}."items USING literal"(id) NULLS NOT DISTINCT;
        ALTER TABLE {source}."items USING literal" DISABLE TRIGGER audit;
        CREATE INDEX by_id ON {target}."items USING literal"(id);
        CREATE INDEX by_note ON {target}."items USING literal"(note);
        CREATE UNIQUE INDEX one_id ON {target}."items USING literal"(id);"#
        ))
        .await
        .unwrap();
    let from = load(
        &profile,
        credentials,
        &object(&profile, &source, &source, ObjectKind::Schema),
    )
    .await
    .unwrap();
    let to = load(
        &profile,
        credentials,
        &object(&profile, &target, &target, ObjectKind::Schema),
    )
    .await
    .unwrap();
    let defs = &from.relations[0].definitions;
    let other = &to.relations[0].definitions;
    for (name, expected) in [
        ("Index · by_id", "DESC NULLS LAST"),
        ("Index · by_note", "text_pattern_ops"),
        ("Index · one_id", "NULLS NOT DISTINCT"),
        ("Trigger · audit", " · disabled"),
    ] {
        assert!(defs[name].contains(expected), "{}", defs[name]);
        assert_ne!(defs[name], other[name]);
    }
    assert!(defs["Index · by_id"].starts_with("btree"));
    assert_eq!(
        compare(&from, &to).unwrap().changes[0].object,
        "items USING literal"
    );
    let from_again = load(
        &profile,
        credentials,
        &object(&profile, &source, &source, ObjectKind::Schema),
    )
    .await
    .unwrap();
    assert!(compare(&from, &from_again).unwrap().changes.is_empty());
    db.client
        .batch_execute(&format!(
            "DROP SCHEMA {source} CASCADE; DROP SCHEMA {target} CASCADE"
        ))
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn mysql_comparison_reports_unenforced_checks() {
    use mysql_async::prelude::Queryable;
    let profile = mysql_profile();
    let password = std::env::var("ROWQUILL_TEST_MYSQL_PASSWORD").unwrap();
    let credentials = ConnectCredentials {
        database: Some(&password),
        ..Default::default()
    };
    let mut db = mysql_admin(&profile, &password).await;
    let suffix = uuid::Uuid::new_v4().simple();
    let table = format!("rq_check_{suffix}");
    let positive = format!("positive_{suffix}");
    let bounded = format!("bounded_{suffix}");
    db.query_drop(format!("CREATE TABLE {table}(id INT, CONSTRAINT {positive} CHECK(id > 0) NOT ENFORCED, CONSTRAINT {bounded} CHECK(id < 100))")).await.unwrap();
    let snapshot = load(
        &profile,
        credentials,
        &object(&profile, "rowquill", "rowquill", ObjectKind::Schema),
    )
    .await
    .unwrap();
    let defs = &snapshot
        .relations
        .iter()
        .find(|relation| relation.object.name == table)
        .unwrap()
        .definitions;
    assert!(defs[&format!("Constraint · {positive}")].ends_with(" · NOT ENFORCED"));
    assert!(!defs[&format!("Constraint · {bounded}")].ends_with(" · NOT ENFORCED"));
    db.query_drop(format!("DROP TABLE {table}")).await.unwrap();
}
