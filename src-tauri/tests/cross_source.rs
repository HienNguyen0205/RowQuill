use rowquill::{
    catalog::{ObjectKind, ObjectRef},
    data_tools::cross_source::{
        ConfirmedColumns, Input, JoinCancellation, Source, execute, preview,
    },
    postgres::connection::{ConnectCredentials, connect, profile_from_url},
    profiles::ConnectionProfile,
};
use rusqlite::Connection;
use serde_json::json;

fn sqlite(path: &std::path::Path, label: &str, sql: &str) -> (ConnectionProfile, Input) {
    Connection::open(path).unwrap().execute_batch(sql).unwrap();
    let profile: ConnectionProfile = serde_json::from_value(serde_json::json!({
        "id": uuid::Uuid::new_v4().to_string(), "engine": "sqlite", "label": label,
        "database": "main", "environment": "local", "saveHistory": false,
        "sqlitePath": path, "sqliteReadOnly": true,
    }))
    .unwrap();
    let input = Input {
        object: ObjectRef {
            kind: ObjectKind::Table,
            schema: Some("main".into()),
            name: "items".into(),
            ..ObjectRef::database(&profile)
        },
        key: "key".into(),
    };
    (profile, input)
}

fn source<'a>((profile, input): &'a (ConnectionProfile, Input)) -> Source<'a> {
    Source {
        profile,
        input,
        credentials: Default::default(),
    }
}

fn relation(profile: &ConnectionProfile, schema: &str, name: &str) -> Input {
    Input {
        object: ObjectRef {
            name: name.into(),
            schema: Some(schema.into()),
            kind: ObjectKind::Table,
            ..ObjectRef::database(profile)
        },
        key: "key_id".into(),
    }
}

#[tokio::test]
async fn preserves_duplicate_pairs_and_exact_large_integer_keys() {
    let dir = tempfile::tempdir().unwrap();
    let left = sqlite(
        &dir.path().join("left.sqlite"),
        "Left",
        "
        CREATE TABLE items(key INTEGER, note TEXT);
        INSERT INTO items VALUES (9007199254740993,'L1'),(9007199254740993,'L2'),(NULL,'NL');",
    );
    let right = sqlite(
        &dir.path().join("right.sqlite"),
        "Right",
        "
        CREATE TABLE items(key INTEGER, note TEXT);
        INSERT INTO items VALUES (9007199254740993,'R1'),(9007199254740993,'R2'),
          (9007199254740992,'near'),(NULL,'NR');",
    );
    let cancel = JoinCancellation::default();
    let plan = preview(source(&left), source(&right), &cancel)
        .await
        .unwrap();
    assert_eq!((plan.left.rows, plan.right.rows), (3, 4));
    let joined = execute(source(&left), source(&right), &cancel, None)
        .await
        .unwrap();
    assert_eq!(
        joined.data.columns,
        ["Left · key", "Left · note", "Right · key", "Right · note"]
    );
    assert_eq!(joined.data.rows.len(), 4);
    assert!(
        joined
            .data
            .rows
            .iter()
            .all(|row| row[0].as_deref() == Some("9007199254740993")
                && matches!(row[3].as_deref(), Some("R1" | "R2")))
    );
    assert!(!joined.output_limited);
}

#[tokio::test]
async fn compares_unicode_text_exactly_independent_of_server_collation() {
    let dir = tempfile::tempdir().unwrap();
    let left = sqlite(
        &dir.path().join("left.sqlite"),
        "Left",
        "
        CREATE TABLE items(key TEXT COLLATE NOCASE);
        INSERT INTO items VALUES ('é'),('A'),('0x41'),('');",
    );
    let right = sqlite(
        &dir.path().join("right.sqlite"),
        "Right",
        "
        CREATE TABLE items(key TEXT COLLATE NOCASE);
        INSERT INTO items VALUES ('é'),('é'),('a'),(''),('0x41 ');",
    );
    let joined = execute(
        source(&left),
        source(&right),
        &JoinCancellation::default(),
        None,
    )
    .await
    .unwrap();
    let mut keys: Vec<_> = joined
        .data
        .rows
        .iter()
        .map(|row| row[0].as_deref().unwrap())
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["", "é"]);
}

#[tokio::test]
async fn reports_the_source_with_a_changed_type_or_missing_file() {
    let dir = tempfile::tempdir().unwrap();
    let left = sqlite(
        &dir.path().join("left.sqlite"),
        "Left",
        "
        CREATE TABLE items(key INTEGER);
        INSERT INTO items VALUES (1);",
    );
    let path = dir.path().join("right.sqlite");
    let right = sqlite(
        &path,
        "Right",
        "
        CREATE TABLE items(key INTEGER);
        INSERT INTO items VALUES ('not an integer');",
    );
    let cancel = JoinCancellation::default();
    preview(source(&left), source(&right), &cancel)
        .await
        .unwrap();
    let error = execute(source(&left), source(&right), &cancel, None)
        .await
        .err()
        .unwrap();
    assert_eq!(error.code, "join_key_value");
    assert!(error.message.contains("Right side"));
    std::fs::remove_file(path).unwrap();
    let error = execute(source(&left), source(&right), &cancel, None)
        .await
        .err()
        .unwrap();
    assert!(error.message.contains("Right side"));
}

#[tokio::test]
async fn bounds_both_input_and_output_and_honors_cancellation() {
    let dir = tempfile::tempdir().unwrap();
    let left = sqlite(
        &dir.path().join("left.sqlite"),
        "Left",
        "
        CREATE TABLE items(key INTEGER);
        WITH RECURSIVE nums(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM nums WHERE n < 2100)
        INSERT INTO items SELECT 1 FROM nums;",
    );
    let right = sqlite(
        &dir.path().join("right.sqlite"),
        "Right",
        "
        CREATE TABLE items(key INTEGER);
        INSERT INTO items VALUES (1),(1),(1);",
    );
    let cancel = JoinCancellation::default();
    let plan = preview(source(&left), source(&right), &cancel)
        .await
        .unwrap();
    assert_eq!(plan.left.rows, plan.input_row_limit);
    assert!(plan.left.row_limited);
    let joined = execute(source(&left), source(&right), &cancel, None)
        .await
        .unwrap();
    assert_eq!(joined.data.rows.len(), plan.output_row_limit);
    assert!(joined.left.row_limited && joined.output_limited);
    cancel.cancel();
    let error = execute(source(&left), source(&right), &cancel, None)
        .await
        .err()
        .unwrap();
    assert_eq!(error.code, "join_cancelled");
}

#[tokio::test]
async fn marks_an_oversized_value_without_turning_it_into_null() {
    let dir = tempfile::tempdir().unwrap();
    let left = sqlite(
        &dir.path().join("left.sqlite"),
        "Left",
        "
        CREATE TABLE items(key INTEGER, payload BLOB);
        INSERT INTO items VALUES (1,zeroblob(40000));",
    );
    let right = sqlite(
        &dir.path().join("right.sqlite"),
        "Right",
        "
        CREATE TABLE items(key INTEGER);
        INSERT INTO items VALUES (1);",
    );
    let joined = execute(
        source(&left),
        source(&right),
        &JoinCancellation::default(),
        None,
    )
    .await
    .unwrap();
    assert!(joined.left.byte_limited);
    assert!(joined.data.rows.is_empty());
}

#[tokio::test]
async fn asks_for_a_fresh_preview_if_a_column_appears_after_confirmation() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("left.sqlite");
    let left = sqlite(&path, "Left", "CREATE TABLE items(key INTEGER);");
    let right = sqlite(
        &dir.path().join("right.sqlite"),
        "Right",
        "CREATE TABLE items(key INTEGER);",
    );
    let cancel = JoinCancellation::default();
    let plan = preview(source(&left), source(&right), &cancel)
        .await
        .unwrap();
    Connection::open(&path)
        .unwrap()
        .execute_batch("ALTER TABLE items ADD COLUMN unconfirmed TEXT;")
        .unwrap();
    let columns = ConfirmedColumns {
        left: plan.left.columns,
        right: plan.right.columns,
    };
    let error = execute(source(&left), source(&right), &cancel, Some(columns))
        .await
        .err()
        .unwrap();
    assert_eq!(error.code, "join_schema_changed");
    assert!(error.message.contains("Left side"));
}

#[tokio::test]
#[ignore = "uses a disposable PostgreSQL server"]
async fn postgres_and_sqlite_join_and_postgres_denies_a_column_on_either_side() {
    let (profile, password) =
        profile_from_url(&std::env::var("ROWQUILL_TEST_PG_URL").unwrap()).unwrap();
    let password = password.as_deref().map(String::as_str);
    let credentials = ConnectCredentials {
        database: password,
        ..Default::default()
    };
    let db = connect(&profile, password).await.unwrap();
    let schema = format!("rq_join_{}", uuid::Uuid::new_v4().simple());
    let limited = format!("{schema}_limited");
    db.client.batch_execute(&format!(r#"
        CREATE SCHEMA {schema};
        CREATE TABLE {schema}.items(key_id BIGINT, note TEXT);
        INSERT INTO {schema}.items VALUES (9007199254740993, 'one'), (9007199254740993, 'two'), (NULL, 'null');
        CREATE ROLE {limited} LOGIN;
        GRANT USAGE ON SCHEMA {schema} TO {limited};
        GRANT SELECT(key_id) ON {schema}.items TO {limited};
    "#)).await.unwrap();
    let pg = relation(&profile, &schema, "items");
    let full = Source {
        profile: &profile,
        input: &pg,
        credentials,
    };
    let dir = tempfile::tempdir().unwrap();
    let sqlite = sqlite(
        &dir.path().join("local.sqlite"),
        "SQLite",
        "
        CREATE TABLE items(key INTEGER);
        INSERT INTO items VALUES (9007199254740993), (9007199254740992), (NULL);",
    );
    let cancel = JoinCancellation::default();
    let previewed = preview(full, source(&sqlite), &cancel).await.unwrap();
    let joined = execute(
        full,
        source(&sqlite),
        &cancel,
        Some(ConfirmedColumns {
            left: previewed.left.columns,
            right: previewed.right.columns,
        }),
    )
    .await
    .unwrap();
    assert_eq!(joined.data.rows.len(), 2);
    let restricted = ConnectionProfile {
        user: limited.clone(),
        ..profile.clone()
    };
    let restricted = Source {
        profile: &restricted,
        input: &pg,
        credentials,
    };
    for (left, right, side) in [
        (restricted, source(&sqlite), "Left"),
        (source(&sqlite), restricted, "Right"),
    ] {
        let error = preview(left, right, &cancel).await.err().unwrap();
        assert!(error.message.starts_with(side), "{error:?}");
        assert!(error.message.contains("permission denied"), "{error:?}");
    }
    let observer = connect(&profile, password).await.unwrap();
    let relation_name = format!("\"{schema}\".\"items\"");
    let lock_waiter = || async {
        observer
            .client
            .query_one(
                r#"
            SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE wait_event_type = 'Lock'
                AND pid <> pg_backend_pid() AND strpos(query, $1) > 0)
        "#,
                &[&relation_name],
            )
            .await
            .unwrap()
            .get::<_, bool>(0)
    };
    db.client
        .batch_execute(&format!(
            "BEGIN; LOCK TABLE {schema}.items IN ACCESS EXCLUSIVE MODE;"
        ))
        .await
        .unwrap();
    let interrupt = JoinCancellation::default();
    let (stopped, observed) =
        tokio::join!(execute(full, source(&sqlite), &interrupt, None), async {
            let observed = tokio::time::timeout(std::time::Duration::from_secs(5), async {
                while !lock_waiter().await {
                    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
                }
            })
            .await;
            interrupt.cancel();
            observed
        });
    assert_eq!(stopped.err().unwrap().code, "join_cancelled");
    observed.expect("join reader must reach a real server-side lock wait");
    let released = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while lock_waiter().await {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        }
    })
    .await;
    db.client.batch_execute("ROLLBACK;").await.unwrap();
    db.client
        .batch_execute(&format!(
            "DROP SCHEMA {schema} CASCADE; DROP ROLE {limited};"
        ))
        .await
        .unwrap();
    released.expect("cancel must clear the server reader while the lock remains held");
}

#[tokio::test]
#[ignore = "uses disposable PostgreSQL and MySQL servers"]
async fn postgres_and_mysql_preserve_integer_and_text_semantics() {
    use mysql_async::{Conn, OptsBuilder, SslOpts, prelude::Queryable};
    let (pg, pg_password) =
        profile_from_url(&std::env::var("ROWQUILL_TEST_PG_URL").unwrap()).unwrap();
    let pg_password = pg_password.as_deref().map(String::as_str);
    let db = connect(&pg, pg_password).await.unwrap();
    let item = format!("rq_join_{}", uuid::Uuid::new_v4().simple());
    let schema = "public";
    db.client
        .batch_execute(&format!(
            "CREATE TABLE {schema}.{item}(key_id BIGINT, label TEXT);
        INSERT INTO {schema}.{item} VALUES (9007199254740993,'é'), (9007199254740993,'É'),
        (9007199254740992,'outside'), (NULL,NULL);"
        ))
        .await
        .unwrap();

    let port: u16 = std::env::var("ROWQUILL_TEST_MYSQL_PORT")
        .unwrap()
        .parse()
        .unwrap();
    let password = std::env::var("ROWQUILL_TEST_MYSQL_PASSWORD").unwrap();
    let ca = std::fs::read_to_string(std::env::var_os("ROWQUILL_TEST_MYSQL_CA").unwrap()).unwrap();
    let mysql: ConnectionProfile = serde_json::from_value(json!({
        "id": uuid::Uuid::new_v4().to_string(), "engine": "mysql", "label": "MySQL fixture",
        "host": "localhost", "port": port, "database": "rowquill", "user": "rowquill",
        "tls": { "mode": "verifyFull", "caPem": ca }, "environment": "local", "saveHistory": false
    }))
    .unwrap();
    let opts = OptsBuilder::default()
        .ip_or_hostname("localhost")
        .tcp_port(port)
        .user(Some("rowquill"))
        .pass(Some(&password))
        .db_name(Some("rowquill"))
        .prefer_socket(false)
        .ssl_opts(SslOpts::default().with_root_certs(vec![ca.into_bytes().into()]))
        .init(vec!["SET NAMES utf8mb4"]);
    let mut mysql_db = Conn::new(opts).await.unwrap();
    mysql_db.query_drop(format!("CREATE TABLE {item}(key_id BIGINT UNSIGNED, label VARCHAR(32)) CHARACTER SET utf8mb4 COLLATE utf8mb4_0900_ai_ci")).await.unwrap();
    mysql_db
        .query_drop(format!(
            "INSERT INTO {item} VALUES (9007199254740993,'é'),(9007199254740993,'é'),
        (18446744073709551615,'é'), (NULL,NULL)"
        ))
        .await
        .unwrap();
    let mut left = relation(&pg, schema, &item);
    let mut right = relation(&mysql, "rowquill", &item);
    let left_credentials = ConnectCredentials {
        database: pg_password,
        ..Default::default()
    };
    let right_credentials = ConnectCredentials {
        database: Some(&password),
        ..Default::default()
    };
    for (key, expected) in [("key_id", 4), ("label", 2)] {
        left.key = key.into();
        right.key = key.into();
        let left_source = Source {
            profile: &pg,
            input: &left,
            credentials: left_credentials,
        };
        let right_source = Source {
            profile: &mysql,
            input: &right,
            credentials: right_credentials,
        };
        let cancel = JoinCancellation::default();
        let plan = preview(left_source, right_source, &cancel).await.unwrap();
        let joined = execute(
            left_source,
            right_source,
            &cancel,
            Some(ConfirmedColumns {
                left: plan.left.columns,
                right: plan.right.columns,
            }),
        )
        .await
        .unwrap();
        assert_eq!(joined.data.rows.len(), expected);
        assert!(
            joined
                .data
                .rows
                .iter()
                .all(|row| row[0].as_deref() == Some("9007199254740993"))
        );
    }
    if let Ok(restricted_password) = std::env::var("ROWQUILL_TEST_MYSQL_RESTRICTED_PASSWORD") {
        let restricted_profile = ConnectionProfile {
            user: "rq_join_read".into(),
            ..mysql.clone()
        };
        let restricted = Source {
            profile: &restricted_profile,
            input: &right,
            credentials: ConnectCredentials {
                database: Some(&restricted_password),
                ..Default::default()
            },
        };
        let full = Source {
            profile: &pg,
            input: &left,
            credentials: left_credentials,
        };
        let cancel = JoinCancellation::default();
        for (left, right, side) in [(restricted, full, "Left"), (full, restricted, "Right")] {
            let error = preview(left, right, &cancel).await.err().unwrap();
            assert_eq!(error.code, "data_table", "{error:?}");
            assert!(error.message.starts_with(side), "{error:?}");
        }
    }
    mysql_db
        .query_drop(format!("DROP TABLE {item}"))
        .await
        .unwrap();
    db.client
        .batch_execute(&format!("DROP TABLE {schema}.{item}"))
        .await
        .unwrap();
}
