//! Runs the database management features against real servers.
use super::{MYSQL_SCHEMA, OWNER, Production, drop_database, mysql_profile, own_database};
use crate::{
    backup::{self, ServerJob},
    catalog::{ObjectKind, ObjectRef},
    data_tools::{
        self,
        cross_source::JoinCancellation,
        generate::{self, ColumnRule, GeneratorPlan, Rule, TableRequest},
        search::{self, SearchMatch, SearchRequest, SearchResult, SearchTable},
        transfer::{self, ColumnMap, Endpoint, TransferControl, TransferReport},
    },
    driver::{self, identifier, mysql},
    postgres::connection::{ConnectCredentials, connect_with_credentials},
    profiles::{ConnectionProfile, Engine, TlsOptions},
    query_builder, roles, schema_tools, sql_parameters, table_designer,
};
use mysql_async::prelude::Queryable;
use serde_json::json;
use std::{collections::BTreeMap, path::PathBuf, sync::atomic::AtomicBool};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use uuid::Uuid;

type Rows = Vec<Vec<Option<String>>>;

/// One disposable database. Statements run on a connection of their own.
struct Db {
    profile: ConnectionProfile,
    password: Option<String>,
}

impl Db {
    fn credentials(&self) -> ConnectCredentials<'_> {
        ConnectCredentials {
            database: self.password.as_deref(),
            ..Default::default()
        }
    }

    fn schema(&self) -> &str {
        match self.profile.engine {
            Engine::Postgres => "public",
            Engine::Mysql => &self.profile.database,
            Engine::Sqlite => "main",
        }
    }

    fn scope(&self) -> ObjectRef {
        ObjectRef {
            schema: Some(self.schema().into()),
            name: self.schema().into(),
            kind: ObjectKind::Schema,
            ..ObjectRef::database(&self.profile)
        }
    }

    fn table(&self, name: &str) -> ObjectRef {
        ObjectRef {
            name: name.into(),
            kind: ObjectKind::Table,
            ..self.scope()
        }
    }

    async fn rows(&self, sql: &str) -> Rows {
        match self.profile.engine {
            Engine::Postgres => {
                let connection = connect_with_credentials(&self.profile, self.credentials())
                    .await
                    .unwrap();
                let messages = connection.client.simple_query(sql).await.unwrap();
                messages
                    .into_iter()
                    .filter_map(|message| match message {
                        tokio_postgres::SimpleQueryMessage::Row(row) => Some(
                            (0..row.len())
                                .map(|index| row.get(index).map(str::to_owned))
                                .collect(),
                        ),
                        _ => None,
                    })
                    .collect()
            }
            Engine::Mysql => {
                let mut connection =
                    mysql::connect_profile(&self.profile, self.password.as_deref())
                        .await
                        .unwrap();
                let mut last = Vec::new();
                for statement in sql.split(";\n").filter(|text| !text.trim().is_empty()) {
                    let rows: Vec<mysql_async::Row> = connection.query(statement).await.unwrap();
                    last = rows.into_iter().map(mysql::decode_full).collect();
                }
                last
            }
            Engine::Sqlite => {
                let connection =
                    rusqlite::Connection::open(self.profile.sqlite_path.as_deref().unwrap())
                        .unwrap();
                if !sql.starts_with("SELECT") {
                    connection.execute_batch(sql).unwrap();
                    return Vec::new();
                }
                let mut statement = connection.prepare(sql).unwrap();
                let width = statement.column_count();
                let rows = statement
                    .query_map([], |row| {
                        (0..width)
                            .map(|index| {
                                Ok(match row.get_ref(index)? {
                                    rusqlite::types::ValueRef::Null => None,
                                    rusqlite::types::ValueRef::Integer(value) => {
                                        Some(value.to_string())
                                    }
                                    rusqlite::types::ValueRef::Real(value) => {
                                        Some(value.to_string())
                                    }
                                    rusqlite::types::ValueRef::Text(value)
                                    | rusqlite::types::ValueRef::Blob(value) => {
                                        Some(String::from_utf8_lossy(value).into())
                                    }
                                })
                            })
                            .collect()
                    })
                    .unwrap();
                rows.collect::<Result<_, _>>().unwrap()
            }
        }
    }

    async fn count(&self, table: &str) -> String {
        self.rows(&format!(
            "SELECT COUNT(*) FROM {}",
            identifier(self.profile.engine, table)
        ))
        .await[0][0]
            .clone()
            .unwrap()
    }
}

fn sqlite_db(directory: &tempfile::TempDir) -> Db {
    let mut profile = super::sqlite_profile(&directory.path().join("shop.sqlite"));
    profile.environment = crate::profiles::Environment::Local;
    Db {
        profile,
        password: None,
    }
}

async fn postgres_db() -> (crate::postgres::connection::PgConnection, Db) {
    let (admin, mut profile, password) = own_database().await;
    profile.environment = crate::profiles::Environment::Local;
    (admin, Db { profile, password })
}

/// The fixture account may create databases whose names start with `rq_`.
async fn mysql_db() -> Db {
    let (mut profile, password) = mysql_profile();
    profile.environment = crate::profiles::Environment::Local;
    let mut admin = mysql::connect_profile(&profile, Some(&password))
        .await
        .unwrap();
    profile.database = format!("rq_{}", Uuid::new_v4().simple());
    admin
        .query_drop(format!("CREATE DATABASE {}", profile.database))
        .await
        .unwrap();
    Db {
        profile,
        password: Some(password),
    }
}

async fn drop_mysql(db: &Db) {
    db.rows(&format!("DROP DATABASE {}", db.profile.database))
        .await;
}

async fn transfer(
    source: &Db,
    target: &Db,
    names: (&str, &str),
    columns: &[&str],
) -> TransferReport {
    transfer_with(source, target, names, columns, TransferControl::default()).await
}

async fn transfer_with(
    source: &Db,
    target: &Db,
    names: (&str, &str),
    columns: &[&str],
    control: TransferControl,
) -> TransferReport {
    let from = data_tools::table(
        &source.profile,
        source.credentials(),
        &source.table(names.0),
    )
    .await
    .unwrap();
    let to = data_tools::table(
        &target.profile,
        target.credentials(),
        &target.table(names.1),
    )
    .await
    .unwrap();
    let identities = (
        driver::identify(&source.profile, source.credentials())
            .await
            .unwrap(),
        driver::identify(&target.profile, target.credentials())
            .await
            .unwrap(),
    );
    let left = Endpoint {
        profile: &source.profile,
        credentials: source.credentials(),
        relation: &from,
        identity: &identities.0,
    };
    let right = Endpoint {
        profile: &target.profile,
        credentials: target.credentials(),
        relation: &to,
        identity: &identities.1,
    };
    transfer::validate_endpoints(left, right).unwrap();
    let mapping: Vec<_> = columns
        .iter()
        .map(|name| ColumnMap {
            source: (*name).into(),
            target: (*name).into(),
        })
        .collect();
    let plan = transfer::validate_mapping(
        (source.profile.engine, &from),
        (target.profile.engine, &to),
        &mapping,
    )
    .unwrap();
    transfer::run(left, right, &plan, control, None).await
}

fn cargo_table(engine: Engine, name: &str) -> String {
    match engine {
        Engine::Postgres => format!("CREATE TABLE {name}(n BIGINT PRIMARY KEY, s TEXT, b BYTEA)"),
        Engine::Mysql => format!(
            "CREATE TABLE {name}(n BIGINT PRIMARY KEY, s LONGTEXT CHARACTER SET utf8mb4, b LONGBLOB)"
        ),
        Engine::Sqlite => format!("CREATE TABLE {name}(n INTEGER PRIMARY KEY, s TEXT, b BLOB)"),
    }
}

fn exact_cells(engine: Engine, name: &str) -> String {
    let hex = match engine {
        Engine::Postgres => "upper(encode(b, 'hex'))",
        _ => "HEX(b)",
    };
    let null = if engine == Engine::Sqlite {
        "CASE WHEN b IS NULL THEN NULL ELSE hex(b) END"
    } else {
        hex
    };
    format!("SELECT n, s, {null} FROM {name} ORDER BY n")
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL and MySQL servers"]
async fn m07_both_servers_transfer_every_engine_pair_exactly() {
    let _schema = MYSQL_SCHEMA.read().await;
    let directory = tempfile::tempdir().unwrap();
    let (admin, pg) = postgres_db().await;
    let databases = [pg, mysql_db().await, sqlite_db(&directory)];
    for db in &databases {
        let engine = db.profile.engine;
        let bytes = |hex: &str| match engine {
            Engine::Postgres => format!("'\\x{hex}'"),
            _ => format!("X'{hex}'"),
        };
        let values = (1..=700)
            .map(|n| format!("({n}, NULL, NULL)"))
            .collect::<Vec<_>>()
            .join(",");
        let mut setup = vec![
            cargo_table(engine, "goods"),
            format!(
                "INSERT INTO goods VALUES (9223372036854775807, 'it''s 💾', {}), (-9223372036854775808, NULL, NULL), (0, '', {})",
                bytes("00ff5c27"),
                bytes("")
            ),
            cargo_table(engine, "many"),
            format!("INSERT INTO many VALUES {values}"),
        ];
        for index in 0..3 {
            setup.push(cargo_table(engine, &format!("copy_{index}")));
            setup.push(cargo_table(engine, &format!("taken_{index}")));
            setup.push(format!(
                "INSERT INTO taken_{index} VALUES (650, 'taken', NULL)"
            ));
        }
        db.rows(&setup.join(";\n")).await;
    }
    let expected: Rows = [
        ["-9223372036854775808", "-", "-"],
        ["0", "", ""],
        ["9223372036854775807", "it's 💾", "00FF5C27"],
    ]
    .map(|row| {
        row.map(|cell| (cell != "-").then(|| cell.to_owned()))
            .to_vec()
    })
    .to_vec();
    for (index, source) in databases.iter().enumerate() {
        for target in &databases {
            let engine = target.profile.engine;
            let pair = format!("{:?} to {engine:?}", source.profile.engine);
            let copy = format!("copy_{index}");
            let report = transfer(source, target, ("goods", &copy), &["n", "s", "b"]).await;
            assert_eq!(
                (report.status, report.read, report.written),
                ("committed", 3, 3),
                "{pair}: {:?}",
                report.error
            );
            assert_eq!(
                target.rows(&exact_cells(engine, &copy)).await,
                expected,
                "{pair}"
            );

            // Row 650 breaks the key in the middle of the second batch.
            let taken = format!("taken_{index}");
            let report = transfer(source, target, ("many", &taken), &["n", "s", "b"]).await;
            let error = report.error.unwrap();
            assert_eq!(
                (report.status, report.written, error.code),
                ("rolledBack", 0, "transfer_row"),
                "{pair}"
            );
            assert!(error.message.contains("650"), "{pair}: {}", error.message);
            assert_eq!(target.count(&taken).await, "1", "{pair}");
        }
    }
    drop_mysql(&databases[1]).await;
    drop_database(&admin, &databases[0].profile.database).await;
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL and MySQL servers"]
async fn m07_both_servers_transfer_up_to_the_row_limit() {
    let _schema = MYSQL_SCHEMA.read().await;
    let (admin, pg) = postgres_db().await;
    let my = mysql_db().await;
    pg.rows("CREATE TABLE rows_100k(n BIGINT PRIMARY KEY, s TEXT); INSERT INTO rows_100k SELECT i, 'row ' || i FROM generate_series(1, 100000) i")
        .await;
    pg.rows("CREATE TABLE back(n BIGINT PRIMARY KEY, s TEXT)")
        .await;
    my.rows("CREATE TABLE rows_100k(n BIGINT PRIMARY KEY, s LONGTEXT CHARACTER SET utf8mb4)")
        .await;
    let started = std::time::Instant::now();
    let report = transfer(&pg, &my, ("rows_100k", "rows_100k"), &["n", "s"]).await;
    println!("100,000 rows PostgreSQL to MySQL: {:?}", started.elapsed());
    assert_eq!(
        (report.status, report.written),
        ("committed", 100_000),
        "{:?}",
        report.error
    );
    let started = std::time::Instant::now();
    let report = transfer(&my, &pg, ("rows_100k", "back"), &["n", "s"]).await;
    println!("100,000 rows MySQL to PostgreSQL: {:?}", started.elapsed());
    assert_eq!(
        (report.status, report.written),
        ("committed", 100_000),
        "{:?}",
        report.error
    );
    assert_eq!(
        pg.rows("SELECT count(*), sum(n) FROM back").await,
        [[Some("100000".into()), Some("5000050000".into())]]
    );

    pg.rows("TRUNCATE back; INSERT INTO rows_100k VALUES (100001, NULL)")
        .await;
    my.rows("DELETE FROM rows_100k").await;
    let report = transfer(&pg, &my, ("rows_100k", "rows_100k"), &["n", "s"]).await;
    assert_eq!(
        (report.status, report.error.unwrap().code),
        ("rolledBack", "transfer_limit")
    );
    assert_eq!(my.count("rows_100k").await, "0");
    drop_mysql(&my).await;
    drop_database(&admin, &pg.profile.database).await;
}

#[tokio::test]
async fn m07_sqlite_transfer_stops_above_the_byte_limit() {
    let directories = [tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap()];
    let [source, target] = directories.each_ref().map(sqlite_db);
    source
        .rows("CREATE TABLE goods(b BLOB NOT NULL); WITH RECURSIVE i(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM i WHERE n < 128) INSERT INTO goods SELECT zeroblob(1048576) FROM i")
        .await;
    target.rows("CREATE TABLE goods(b BLOB NOT NULL)").await;
    let report = transfer(&source, &target, ("goods", "goods"), &["b"]).await;
    assert_eq!((report.status, report.written), ("committed", 128));
    target.rows("DELETE FROM goods").await;
    source.rows("INSERT INTO goods VALUES (X'00')").await;
    let report = transfer(&source, &target, ("goods", "goods"), &["b"]).await;
    assert_eq!(
        (report.status, report.error.unwrap().code),
        ("rolledBack", "transfer_limit")
    );
    assert_eq!(target.count("goods").await, "0");
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL server"]
async fn m07_postgres_transfer_stops_when_cancelled() {
    let (admin, db) = postgres_db().await;
    db.rows("CREATE TABLE source(n BIGINT PRIMARY KEY); INSERT INTO source SELECT generate_series(1, 100000); CREATE TABLE target(n BIGINT PRIMARY KEY)")
        .await;
    let control = TransferControl::default();
    let (report, ()) = tokio::join!(
        transfer_with(&db, &db, ("source", "target"), &["n"], control.clone()),
        async {
            while control.progress.snapshot().written == 0 {
                tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            }
            control.cancel.cancel();
        }
    );
    assert_eq!(
        (report.status, report.error.unwrap().code),
        ("cancelled", "transfer_cancelled")
    );
    assert_eq!(db.count("target").await, "0");
    drop_database(&admin, &db.profile.database).await;
}

/// Forwards to the server and drops both connections once the client has sent COMMIT.
async fn cut_at_commit(server: String) -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((client, _)) = listener.accept().await {
            let server = tokio::net::TcpStream::connect(&server).await.unwrap();
            tokio::spawn(async move {
                let (mut from_client, mut to_client) = client.into_split();
                let (mut from_server, mut to_server) = server.into_split();
                let answers = tokio::spawn(async move {
                    let _ = tokio::io::copy(&mut from_server, &mut to_client).await;
                });
                let mut buffer = vec![0; 64 * 1024];
                while let Ok(count @ 1..) = from_client.read(&mut buffer).await {
                    let cut = buffer[..count].windows(6).any(|part| part == b"COMMIT");
                    if cut {
                        answers.abort();
                    }
                    if to_server.write_all(&buffer[..count]).await.is_err() || cut {
                        break;
                    }
                }
            });
        }
    });
    port
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL server"]
async fn m07_postgres_transfer_reports_an_unknown_commit() {
    let directory = tempfile::tempdir().unwrap();
    let source = sqlite_db(&directory);
    source
        .rows("CREATE TABLE goods(n INTEGER PRIMARY KEY); INSERT INTO goods VALUES (1), (2)")
        .await;
    let (admin, direct) = postgres_db().await;
    direct
        .rows("CREATE TABLE goods(n BIGINT PRIMARY KEY)")
        .await;
    let mut profile = direct.profile.clone();
    profile.port = cut_at_commit(format!("{}:{}", profile.host, profile.port)).await;
    profile.tls = TlsOptions::Disabled;
    let target = Db {
        profile,
        password: direct.password.clone(),
    };
    let report = transfer(&source, &target, ("goods", "goods"), &["n"]).await;
    assert_eq!(
        (report.status, report.error.unwrap().code),
        ("unknown", "transfer_unknown")
    );
    // The server may or may not have committed, and nothing was written twice.
    let count = direct.count("goods").await;
    assert!(["0", "2"].contains(&count.as_str()), "{count}");
    drop_database(&admin, &direct.profile.database).await;
}

fn client_tool(variable: &str, name: &str) -> PathBuf {
    PathBuf::from(std::env::var_os(variable).unwrap())
        .join(format!("{name}{}", std::env::consts::EXE_SUFFIX))
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS and matching client tools"]
async fn m08_mysql_backup_restore_round_trip() {
    let _schema = MYSQL_SCHEMA.read().await;
    let source = mysql_db().await;
    let target = mysql_db().await;
    source
        .rows(
            "CREATE TABLE orders(id BIGINT PRIMARY KEY, title VARCHAR(40), raw BLOB);\n
            INSERT INTO orders VALUES (9223372036854775807, 'đã trả; ''xong''', X'00FF27'), (2, NULL, NULL);\n
            CREATE VIEW paid AS SELECT id FROM orders WHERE title IS NOT NULL;\n
            CREATE PROCEDURE tidy() SELECT COUNT(*) FROM orders",
        )
        .await;
    let version = source.rows("SELECT VERSION()").await[0][0].clone().unwrap();
    let cancelled = AtomicBool::new(false);
    let dump = client_tool("ROWQUILL_TEST_MYSQL_BIN", "mysqldump");
    let restore = client_tool("ROWQUILL_TEST_MYSQL_BIN", "mysql");
    backup::verify_tool(&dump, Engine::Mysql, false, &version).unwrap();
    backup::verify_tool(&restore, Engine::Mysql, true, &version).unwrap();
    assert!(backup::verify_tool(&restore, Engine::Mysql, false, &version).is_err());
    assert!(backup::verify_tool(&dump, Engine::Mysql, false, "9.1.0").is_err());
    let file = tempfile::NamedTempFile::new().unwrap();
    let job = |db, tool, restore| ServerJob {
        tool,
        profile: db,
        password: source.password.as_deref(),
        restore,
        input: restore.then_some(&file),
        output: (!restore).then_some(&file),
    };
    backup::run_server(job(&source.profile, &dump, false), &cancelled).unwrap();
    let text = std::fs::read_to_string(file.path()).unwrap();
    assert!(!text.contains(source.password.as_deref().unwrap()));
    backup::run_server(job(&target.profile, &restore, true), &cancelled).unwrap();
    assert_eq!(
        target
            .rows("SELECT id, title, HEX(raw) FROM orders ORDER BY id")
            .await,
        source
            .rows("SELECT id, title, HEX(raw) FROM orders ORDER BY id")
            .await
    );
    assert_eq!(target.count("paid").await, "1");
    assert_eq!(target.rows("CALL tidy()").await[0][0].as_deref(), Some("2"));

    // The tables exist now, so a second restore stops and says why.
    let error = backup::run_server(job(&target.profile, &restore, true), &cancelled).unwrap_err();
    assert_eq!(error.code, "backup_process");
    let log = error.details.unwrap();
    assert!(log.contains("already exists"), "{log}");
    assert!(!log.contains(source.password.as_deref().unwrap()), "{log}");
    drop_mysql(&source).await;
    drop_mysql(&target).await;
}

async fn notes_step(db: &Db, filter: &SearchMatch) -> search::SearchStep {
    let scope = db.scope();
    let schema = schema_tools::load(&db.profile, db.credentials(), &scope)
        .await
        .unwrap();
    let request = SearchRequest {
        scope,
        tables: vec![SearchTable {
            name: "notes".into(),
            columns: vec!["body".into()],
        }],
        filter: filter.clone(),
    };
    search::search_plan(&request, &schema).unwrap().remove(0)
}

async fn find(db: &Db, filter: SearchMatch) -> SearchResult {
    let step = notes_step(db, &filter).await;
    let identity = driver::identify(&db.profile, db.credentials())
        .await
        .unwrap();
    search::run_step(
        &db.profile,
        db.credentials(),
        &identity,
        step,
        &filter,
        100,
        &JoinCancellation::default(),
    )
    .await
    .unwrap()
}

async fn search_is_literal(db: &Db) {
    let engine = db.profile.engine;
    let long = "x".repeat(600);
    db.rows("CREATE TABLE notes(id INTEGER PRIMARY KEY, body TEXT)")
        .await;
    db.rows(&format!("INSERT INTO notes VALUES (1, '100%'), (2, '1000'), (3, 'a_b'), (4, 'aXb'), (5, NULL), (6, 'needle {long}'), (7, 'NEEDLE')"))
        .await;
    let contains = |value: &str| SearchMatch::Contains {
        value: value.into(),
    };
    for (filter, id) in [
        (contains("100%"), "1"),
        (contains("a_b"), "3"),
        (
            SearchMatch::Exact {
                value: "1000".into(),
            },
            "2",
        ),
        (SearchMatch::Null, "5"),
        (contains("needle"), "6"),
    ] {
        let found = find(db, filter).await;
        assert_eq!((found.count, found.rows.len()), (1, 1), "{engine:?} {id}");
        assert_eq!(found.rows[0][1].as_deref(), Some(id), "{engine:?}");
        // A long value is shortened. It must not look like NULL.
        assert_eq!(found.rows[0][0].is_none(), id == "5", "{engine:?} {id}");
        if id == "6" {
            let shown = found.rows[0][0].as_deref().unwrap();
            assert_eq!(shown.chars().count(), 513, "{engine:?}");
        }
    }
}

async fn designs_match_the_catalog(db: &Db) {
    let engine = db.profile.engine;
    let scope = db.scope();
    let snapshot = || schema_tools::load(&db.profile, db.credentials(), &scope);
    let text = if engine == Engine::Mysql {
        "varchar(40)"
    } else {
        "character varying(40)"
    };
    let request = |value| serde_json::from_value::<table_designer::DesignRequest>(value).unwrap();
    let create = request(
        json!({ "scope": scope, "table": "order lines", "design": { "mode": "create",
        "columns": [
            { "name": "tenant", "dataType": "bigint", "nullable": false, "defaultValue": null },
            { "name": "line", "dataType": "bigint", "nullable": false, "defaultValue": null },
            { "name": "parent", "dataType": "bigint", "nullable": true, "defaultValue": null },
            { "name": "note", "dataType": text, "nullable": true, "defaultValue": "'it''s'" } ],
        "keys": [
            { "kind": "primary", "name": "lines_pk", "columns": ["tenant", "line"] },
            { "kind": "foreign", "name": "lines_parent", "columns": ["tenant", "parent"], "targetTable": "order lines", "targetColumns": ["tenant", "line"] },
            { "kind": "index", "name": "by_note", "columns": ["note"] } ] } }),
    );
    let preview = table_designer::preview(&create, &snapshot().await.unwrap(), &[]).unwrap();
    db.rows(&preview.sql.unwrap().replace(";\n\n", ";\n")).await;
    db.rows(&format!(
        "INSERT INTO {} (tenant, line, parent) VALUES (1, 1, NULL), (1, 2, 1)",
        identifier(engine, "order lines")
    ))
    .await;

    let current = snapshot().await.unwrap();
    let indexes = schema_tools::read_indexes(&db.profile, db.credentials(), &scope, "order lines")
        .await
        .unwrap();
    let alter = request(
        json!({ "scope": scope, "table": "order lines", "design": { "mode": "alter", "edits": [
        { "kind": "renameColumn", "from": "line", "to": "line_no" },
        { "kind": "addColumn", "column": { "name": "quantity", "dataType": "bigint", "nullable": false, "defaultValue": "1" } },
        { "kind": "addKey", "key": { "kind": "unique", "name": "one_line", "columns": ["tenant", "line_no", "quantity"] } },
        { "kind": "dropKey", "keyKind": "index", "name": "by_note" } ] } }),
    );
    let preview = table_designer::preview(&alter, &current, &indexes).unwrap();
    assert!(preview.manual.is_empty(), "{engine:?} {:?}", preview.manual);
    let sql = preview.sql.unwrap();
    assert!(sql.contains("RENAME COLUMN") && !sql.contains("DROP COLUMN"));
    db.rows(&sql.replace(";\n\n", ";\n")).await;
    let changed = snapshot().await.unwrap();
    let relation = &changed.relations[0];
    assert_eq!(
        relation
            .columns
            .iter()
            .map(|column| column.name.as_str())
            .collect::<Vec<_>>(),
        ["tenant", "line_no", "parent", "note", "quantity"]
    );
    assert_eq!(relation.primary_key, ["tenant", "line_no"]);
    assert_eq!(
        relation.foreign_keys[0].target_columns,
        ["tenant", "line_no"]
    );
    let names: Vec<_> =
        schema_tools::read_indexes(&db.profile, db.credentials(), &scope, "order lines")
            .await
            .unwrap()
            .into_iter()
            .map(|index| index.name)
            .collect();
    assert!(names.iter().any(|name| name == "one_line"), "{names:?}");
    assert!(!names.iter().any(|name| name == "by_note"), "{names:?}");
    assert_eq!(db.count("order lines").await, "2");
    let stale = table_designer::preview(&alter, &changed, &indexes).unwrap_err();
    assert_eq!(stale.code, "table_design");

    // A self join over the composite key, with the searched text sent as a parameter.
    let table = db.table("order lines");
    let column = |source: u16, name: &str| json!({ "source": source, "name": name });
    let plain = |source, name| json!({ "column": column(source, name), "aggregate": null });
    let model = serde_json::from_value(json!({
        "sources": [
            { "id": 1, "object": table, "alias": "child", "join": null },
            { "id": 2, "object": table, "alias": "it's \"up\"", "join": { "kind": "inner", "pairs": [
                { "left": column(1, "tenant"), "right": column(2, "tenant") },
                { "left": column(1, "parent"), "right": column(2, "line_no") } ] } } ],
        "projections": [ { "expression": plain(1, "line_no"), "alias": "child line" }, { "expression": plain(2, "line_no"), "alias": null } ],
        "predicates": [ { "id": 7, "expression": plain(1, "note"), "operator": "eq", "valueKind": "text" } ],
        "groupBy": [], "having": [], "orderBy": [ { "expression": plain(1, "line_no"), "descending": true } ], "limit": 5 })).unwrap();
    let draft = query_builder::compile(
        engine,
        &model,
        &changed,
        &BTreeMap::from([(7, "it's".to_owned())]),
    )
    .unwrap();
    assert!(!draft.sql.contains("'it"));
    let (sql, _) = sql_parameters::bind(engine, draft.sql, Some(draft.bindings)).unwrap();
    assert_eq!(
        db.rows(&sql).await,
        [[Some("2".into()), Some("1".into())]],
        "{engine:?}"
    );
}

/// Generated rows enter through the reviewed import, which is one transaction for each table.
async fn generated_rows_commit_or_roll_back(db: &Db) {
    let engine = db.profile.engine;
    let (money, moment) = match engine {
        Engine::Postgres => ("numeric(8,2)", "timestamp with time zone"),
        Engine::Mysql => ("decimal(8,2)", "datetime"),
        Engine::Sqlite => ("REAL", "TEXT"),
    };
    db.rows(&format!(
        "CREATE TABLE buyers(id INTEGER PRIMARY KEY, credit {money} NOT NULL, joined {moment} NOT NULL)"
    ))
    .await;
    db.rows("CREATE TABLE sales(id INTEGER PRIMARY KEY, buyer INTEGER NOT NULL, FOREIGN KEY(buyer) REFERENCES buyers(id))")
        .await;
    let schema = schema_tools::load(&db.profile, db.credentials(), &db.scope())
        .await
        .unwrap();
    let plan = GeneratorPlan {
        engine,
        tables: [
            (
                "sales",
                vec![("id", number("1", "500")), ("buyer", Rule::ForeignKey)],
            ),
            (
                "buyers",
                vec![
                    ("id", number("1", "500")),
                    ("credit", number("0", "999999")),
                    (
                        "joined",
                        Rule::Date {
                            first: "2026-01-01".into(),
                            days: 30,
                        },
                    ),
                ],
            ),
        ]
        .map(|(name, columns)| {
            let relation = schema
                .relations
                .iter()
                .find(|relation| relation.object.name == name)
                .unwrap()
                .clone();
            let request = TableRequest {
                object: relation.object.clone(),
                rows: 20,
                columns: columns
                    .into_iter()
                    .map(|(column, rule)| ColumnRule {
                        column: column.into(),
                        rule,
                        unique: false,
                        null_percent: 0,
                    })
                    .collect(),
            };
            (relation, request)
        })
        .into(),
    };
    let tables = generate::generate_rows(&plan, 42).unwrap();
    assert_eq!(tables[0].object.name, "buyers");
    let taken = tables[1].rows[19].0[0].clone().unwrap();
    let harness = Production::open(db.profile.clone(), db.password.as_deref()).await;
    let workspace = &harness.safety.workspace;
    let identity = driver::identify(&db.profile, db.credentials())
        .await
        .unwrap();
    let mask = workspace.masking_lease(&db.profile.id).unwrap();
    workspace
        .db()
        .unwrap()
        .execute(
            "UPDATE profiles SET profile_json = ?1",
            [serde_json::to_string(&db.profile).unwrap()],
        )
        .unwrap();
    let permit = || {
        harness
            .safety
            .write_permit(
                harness.profiles.clone(),
                OWNER,
                &db.profile,
                Some(&identity),
            )
            .unwrap()
    };
    let mut tables = tables.into_iter();
    let report = data_tools::apply_generated_import(
        &db.profile,
        db.credentials(),
        tables.next().unwrap(),
        &permit(),
        &identity,
        &mask,
    )
    .await
    .unwrap();
    assert_eq!(report.inserted, 20);
    db.rows(&format!(
        "INSERT INTO sales SELECT {taken}, MIN(id) FROM buyers"
    ))
    .await;
    let refused = data_tools::apply_generated_import(
        &db.profile,
        db.credentials(),
        tables.next().unwrap(),
        &permit(),
        &identity,
        &mask,
    )
    .await;
    assert!(refused.is_err(), "{engine:?}");
    assert_eq!(db.count("sales").await, "1", "{engine:?}");
    assert_eq!(db.count("buyers").await, "20", "{engine:?}");
}

fn number(minimum: &str, maximum: &str) -> Rule {
    Rule::Integer {
        minimum: minimum.into(),
        maximum: maximum.into(),
    }
}

#[tokio::test]
async fn m05_sqlite_search_is_literal_and_shows_long_values() {
    let directory = tempfile::tempdir().unwrap();
    search_is_literal(&sqlite_db(&directory)).await;
}

#[tokio::test]
async fn m06_sqlite_generated_rows_commit_or_roll_back() {
    let directory = tempfile::tempdir().unwrap();
    generated_rows_commit_or_roll_back(&sqlite_db(&directory)).await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL server"]
async fn m05_postgres_search_is_literal_and_shows_long_values() {
    let (admin, db) = postgres_db().await;
    search_is_literal(&db).await;
    drop_database(&admin, &db.profile.database).await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL server"]
async fn m05_postgres_search_stops_on_the_server_when_cancelled() {
    let (admin, db) = postgres_db().await;
    db.rows("CREATE TABLE notes(id INTEGER PRIMARY KEY, body TEXT)")
        .await;
    let filter = SearchMatch::Null;
    let step = notes_step(&db, &filter).await;
    let identity = driver::identify(&db.profile, db.credentials())
        .await
        .unwrap();
    // The search waits for this lock until it is cancelled.
    let holder = connect_with_credentials(&db.profile, db.credentials())
        .await
        .unwrap();
    holder
        .client
        .batch_execute("BEGIN; LOCK TABLE notes IN ACCESS EXCLUSIVE MODE")
        .await
        .unwrap();
    let waiting = async || {
        let sql =
            "SELECT count(*) FROM pg_locks WHERE relation = 'notes'::regclass AND NOT granted";
        let row = holder.client.query_one(sql, &[]).await.unwrap();
        row.get::<_, i64>(0)
    };
    let cancel = JoinCancellation::default();
    let (found, ()) = tokio::join!(
        search::run_step(
            &db.profile,
            db.credentials(),
            &identity,
            step,
            &filter,
            100,
            &cancel
        ),
        async {
            while waiting().await == 0 {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
            cancel.cancel();
        }
    );
    assert_eq!(
        found.err().unwrap().code,
        data_tools::cross_source::cancelled().code
    );
    for _ in 0..200 {
        if waiting().await == 0 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert_eq!(waiting().await, 0);
    drop(holder);
    drop_database(&admin, &db.profile.database).await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL server"]
async fn m03_postgres_designs_and_built_queries_match_the_catalog() {
    let (admin, db) = postgres_db().await;
    designs_match_the_catalog(&db).await;
    drop_database(&admin, &db.profile.database).await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL server"]
async fn m06_postgres_generated_rows_commit_or_roll_back() {
    let (admin, db) = postgres_db().await;
    generated_rows_commit_or_roll_back(&db).await;
    drop_database(&admin, &db.profile.database).await;
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn m05_mysql_search_is_literal_and_shows_long_values() {
    let _schema = MYSQL_SCHEMA.read().await;
    let db = mysql_db().await;
    search_is_literal(&db).await;
    drop_mysql(&db).await;
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn m03_mysql_designs_and_built_queries_match_the_catalog() {
    let _schema = MYSQL_SCHEMA.read().await;
    let db = mysql_db().await;
    designs_match_the_catalog(&db).await;
    drop_mysql(&db).await;
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn m06_mysql_generated_rows_commit_or_roll_back() {
    let _schema = MYSQL_SCHEMA.read().await;
    let db = mysql_db().await;
    generated_rows_commit_or_roll_back(&db).await;
    drop_mysql(&db).await;
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL server"]
async fn m09_postgres_grant_drafts_change_only_the_reviewed_permission() {
    let (admin, db) = postgres_db().await;
    db.rows("CREATE TABLE \"odd \"\"name\"(id INTEGER)").await;
    let suffix = Uuid::new_v4().simple().to_string();
    let read = || roles::read(&db.profile, db.credentials());
    let principal = |name: &str| json!({ "name": format!("rq_{name}_{suffix}"), "host": null });
    let draft = async |edit: serde_json::Value, confirmation: Option<&str>| {
        let (snapshot, _) = read().await.unwrap();
        let edit = serde_json::from_value(edit).unwrap();
        roles::grant_preview(Engine::Postgres, &edit, &snapshot, confirmation)
    };
    for name in ["team", "member"] {
        let sql = draft(
            json!({ "kind": "create", "principal": principal(name), "account": false }),
            None,
        )
        .await
        .unwrap();
        assert!(sql.contains("NOLOGIN"));
        db.rows(&sql).await;
    }
    let grant = |revoke| json!({ "kind": "table", "principal": principal("team"), "schema": "public", "table": "odd \"name", "privilege": "select", "revoke": revoke });
    db.rows(&draft(grant(false), None).await.unwrap()).await;
    let join = json!({ "kind": "membership", "principal": principal("member"), "role": principal("team"), "revoke": false });
    assert_eq!(
        draft(join.clone(), None).await.unwrap_err().code,
        "role_confirmation"
    );
    let member = format!("rq_member_{suffix}");
    db.rows(&draft(join, Some(&member)).await.unwrap()).await;
    let (snapshot, _) = read().await.unwrap();
    let team = format!("rq_team_{suffix}");
    assert!(
        snapshot
            .memberships
            .iter()
            .any(|edge| edge.member.name == member && edge.role.name == team)
    );
    let granted = |snapshot: &roles::RoleSnapshot| {
        snapshot
            .grants
            .iter()
            .filter(|grant| grant.principal.name == team)
            .map(|grant| (grant.table.clone(), grant.privilege.clone()))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        granted(&snapshot),
        [("odd \"name".to_owned(), "SELECT".to_owned())]
    );
    db.rows(&draft(grant(true), None).await.unwrap()).await;
    assert!(granted(&read().await.unwrap().0).is_empty());
    for name in [&member, &team] {
        let drop = json!({ "kind": "drop", "principal": { "name": name, "host": null }, "account": false });
        db.rows(&draft(drop, Some(name)).await.unwrap()).await;
    }
    drop_database(&admin, &db.profile.database).await;
}

#[tokio::test]
#[ignore = "requires a disposable MySQL server with TLS on loopback"]
async fn m09_mysql_limited_account_sees_only_its_own_permissions() {
    let (profile, password) = mysql_profile();
    let credentials = ConnectCredentials {
        database: Some(&password),
        ..Default::default()
    };
    let (snapshot, _) = roles::read(&profile, credentials).await.unwrap();
    assert!(snapshot.partial);
    assert_eq!(snapshot.principals, std::slice::from_ref(&snapshot.current));
    assert_eq!(snapshot.current.name, "rowquill");
    assert!(snapshot.current.host.is_some());
}
