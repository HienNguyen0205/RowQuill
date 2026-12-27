use rowquill::{
    catalog::{ObjectKind, ObjectRef},
    postgres::{
        connection::{ConnectCredentials, connect, profile_from_url},
        details::details,
    },
    sql_assist::load_catalog_columns,
    sql_ide::{inspect, relation_references},
};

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
