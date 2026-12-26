use rowquill::{
    catalog::{ObjectKind, ObjectRef},
    postgres::{
        connection::{connect, profile_from_url},
        details::details,
    },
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
    db.client
        .batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .await
        .unwrap();
}
