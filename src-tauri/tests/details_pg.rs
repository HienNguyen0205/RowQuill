use rowquill::{
    catalog::{Catalog, ObjectKind, ObjectRef},
    driver,
    postgres::{
        connection::{ConnectCredentials, connect, profile_from_url},
        details::details,
        table::TableBrowseRequest,
    },
    sql_assist::load_catalog_columns,
    sql_ide::{inspect, relation_references},
};
use std::time::Duration;
use tokio::time::{sleep, timeout};

#[tokio::test]
async fn ddl_details_follow_foreign_key() {
    let (profile, password) =
        profile_from_url(&std::env::var("ROWQUILL_TEST_PG_URL").expect("disposable PostgreSQL"))
            .unwrap();
    let db = connect(&profile, password.as_deref().map(String::as_str))
        .await
        .unwrap();
    let schema = format!("rq_details_{}", uuid::Uuid::new_v4().simple());
    db.client.batch_execute(&format!("CREATE SCHEMA {schema}; CREATE TABLE {schema}.parent (id bigint PRIMARY KEY); CREATE TABLE {schema}.child (id bigint PRIMARY KEY, parent_id bigint REFERENCES {schema}.parent); CREATE INDEX child_parent ON {schema}.child(parent_id)")).await.unwrap();
    let node = ObjectRef {
        connection_id: profile.id.clone(),
        database: profile.database.clone(),
        schema: Some(schema.clone()),
        kind: ObjectKind::Table,
        name: "child".into(),
        relation: None,
        data_type: None,
    };
    let result = details(&db.client, &profile, &node).await.unwrap();
    assert!(result.reconstructed);
    assert!(result.ddl.contains("FOREIGN KEY (parent_id)"));
    assert!(result.ddl.contains("CREATE INDEX child_parent"));
    assert_eq!(result.foreign_keys[0].target.name, "parent");
    assert_eq!(
        result.foreign_keys[0].target.schema.as_deref(),
        Some(schema.as_str())
    );
    let sql = format!("SELECT c.parent_di, a.parent_di FROM {schema}.child c CROSS JOIN child a");
    let references = relation_references(&sql, 10, profile.engine).unwrap();
    let credentials = ConnectCredentials {
        database: password.as_deref().map(String::as_str),
        ..Default::default()
    };
    let resolved = load_catalog_columns(&profile, credentials, references).await;
    assert!(
        resolved
            .iter()
            .any(|item| item.requested_schema.as_deref() == Some(schema.as_str()))
    );
    let report = inspect(&sql, 10, profile.engine, &resolved).unwrap();
    assert!(
        report
            .issues
            .iter()
            .any(|issue| issue.message.starts_with("c has no column"))
    );
    assert!(
        !report
            .issues
            .iter()
            .any(|issue| issue.message.starts_with("a has no column"))
    );
    db.client
        .batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .await
        .unwrap();
}

#[tokio::test]
async fn browse_stops_on_the_server() {
    let (profile, password) =
        profile_from_url(&std::env::var("ROWQUILL_TEST_PG_URL").expect("disposable PostgreSQL"))
            .unwrap();
    let password = password.as_deref().map(String::as_str);
    let db = connect(&profile, password).await.unwrap();
    let schema = format!("rq_slow_{}", uuid::Uuid::new_v4().simple());
    db.client
        .batch_execute(&format!(
            "CREATE SCHEMA {schema}; CREATE VIEW {schema}.slow AS SELECT 1 AS id, pg_sleep(60)::text AS wait"
        ))
        .await
        .unwrap();
    let request = TableBrowseRequest {
        object: ObjectRef {
            connection_id: profile.id.clone(),
            database: profile.database.clone(),
            schema: Some(schema.clone()),
            kind: ObjectKind::View,
            name: "slow".into(),
            relation: None,
            data_type: None,
        },
        cursor: None,
        page_size: 1,
        column_rules: vec![],
        filters: Vec::new(),
        sort: Vec::new(),
    };
    let credentials = ConnectCredentials {
        database: password,
        ..Default::default()
    };
    let result = timeout(
        Duration::from_secs(18),
        driver::browse(&profile, credentials, &request),
    )
    .await;

    let running = format!(
        "FROM pg_catalog.pg_stat_activity WHERE pid <> pg_backend_pid() AND state = 'active' AND query LIKE '%{schema}%'"
    );
    let count = format!("SELECT count(*) {running}");
    let mut active: i64 = db.client.query_one(&count, &[]).await.unwrap().get(0);
    for _ in 0..20 {
        if active == 0 {
            break;
        }
        sleep(Duration::from_millis(100)).await;
        active = db.client.query_one(&count, &[]).await.unwrap().get(0);
    }
    // Clean up before asserting; a leftover query would hold the view's lock.
    db.client
        .batch_execute(&format!(
            "SELECT pg_terminate_backend(pid) {running}; DROP SCHEMA {schema} CASCADE"
        ))
        .await
        .unwrap();

    let error = result.expect("server timeout").err().unwrap();
    assert_eq!(error.code, "query_timeout");
    assert_eq!(active, 0);
}

#[tokio::test]
async fn finished_reads_commit_before_they_disconnect() {
    let (mut profile, password) =
        profile_from_url(&std::env::var("ROWQUILL_TEST_PG_URL").expect("disposable PostgreSQL"))
            .unwrap();
    let password = password.as_deref().map(String::as_str);
    let server = connect(&profile, password).await.unwrap();
    // The server counts rollbacks per database, so other tests must not share this one.
    let database = format!("rq_read_{}", uuid::Uuid::new_v4().simple());
    server
        .client
        .batch_execute(&format!("CREATE DATABASE {database}"))
        .await
        .unwrap();
    profile.database = database.clone();
    let credentials = ConnectCredentials {
        database: password,
        ..Default::default()
    };
    let root = ObjectRef::database(&profile);
    let object = ObjectRef {
        schema: Some("information_schema".into()),
        kind: ObjectKind::Table,
        name: "sql_features".into(),
        ..root.clone()
    };
    let request = TableBrowseRequest {
        object: object.clone(),
        cursor: None,
        page_size: 1,
        column_rules: vec![],
        filters: Vec::new(),
        sort: Vec::new(),
    };
    let children = Catalog::default()
        .list_children(&profile, password, root, false)
        .await
        .map(|_| ());
    let details = driver::details(&profile, credentials, &object)
        .await
        .map(|_| ());
    let page = driver::browse(&profile, credentials, &request)
        .await
        .map(|_| ());

    let mut rollbacks = None;
    for _ in 0..50 {
        let row = server
            .client
            .query_one(
                "SELECT numbackends, xact_rollback FROM pg_catalog.pg_stat_database WHERE datname = $1",
                &[&database],
            )
            .await
            .unwrap();
        if row.get::<_, i32>(0) == 0 {
            rollbacks = Some(row.get::<_, i64>(1));
            break;
        }
        sleep(Duration::from_millis(100)).await;
    }
    server
        .client
        .batch_execute(&format!("DROP DATABASE {database} WITH (FORCE)"))
        .await
        .unwrap();

    for result in [children, details, page] {
        result.unwrap();
    }
    assert_eq!(rollbacks, Some(0));
}

#[tokio::test]
async fn view_details_show_the_definition() {
    let (profile, password) =
        profile_from_url(&std::env::var("ROWQUILL_TEST_PG_URL").expect("disposable PostgreSQL"))
            .unwrap();
    let db = connect(&profile, password.as_deref().map(String::as_str))
        .await
        .unwrap();
    let schema = format!("rq_view_{}", uuid::Uuid::new_v4().simple());
    db.client
        .batch_execute(&format!(
            "CREATE SCHEMA {schema}; CREATE VIEW {schema}.plain AS SELECT 41 AS answer; CREATE MATERIALIZED VIEW {schema}.stored AS SELECT 42 AS answer"
        ))
        .await
        .unwrap();
    let mut found = Vec::new();
    for name in ["plain", "stored"] {
        let node = ObjectRef {
            connection_id: profile.id.clone(),
            database: profile.database.clone(),
            schema: Some(schema.clone()),
            kind: ObjectKind::View,
            name: name.into(),
            relation: None,
            data_type: None,
        };
        found.push(details(&db.client, &profile, &node).await);
    }
    db.client
        .batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .await
        .unwrap();
    let ddl = found
        .into_iter()
        .map(|result| result.unwrap().ddl)
        .collect::<Vec<_>>();
    assert!(
        ddl[0].starts_with("CREATE VIEW ") && ddl[0].contains("41 AS answer"),
        "{}",
        ddl[0]
    );
    assert!(
        ddl[1].starts_with("CREATE MATERIALIZED VIEW ") && ddl[1].contains("42 AS answer"),
        "{}",
        ddl[1]
    );
}
