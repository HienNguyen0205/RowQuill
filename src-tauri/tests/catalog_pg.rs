use rowquill::{
    catalog::{Catalog, ObjectKind, ObjectRef, quote_identifier},
    postgres::{
        catalog,
        connection::{connect, profile_from_url},
    },
};
use uuid::Uuid;

#[tokio::test]
async fn catalog_uses_qualified_identifiers_and_only_searches_loaded_children() {
    let (profile, password) =
        profile_from_url(&std::env::var("ROWQUILL_TEST_PG_URL").expect("disposable PostgreSQL"))
            .unwrap();
    let password = password.as_deref().map(String::as_str);
    let server = connect(&profile, password).await.unwrap();
    let schema = format!("Sales.QA{}", Uuid::new_v4().simple());
    let qualified = format!("{}.\"Test\"\"Orders\"", quote_identifier(&schema));
    server.client.batch_execute(&format!("CREATE SCHEMA {}; CREATE TABLE {qualified} (\"item.id\" bigint); CREATE VIEW {}.\"Read only\" AS SELECT * FROM {qualified}", quote_identifier(&schema), quote_identifier(&schema))).await.unwrap();
    let explorer = Catalog::default();
    let root = ObjectRef::database(&profile);
    let schemas = explorer
        .list_children(&profile, password, root.clone(), false)
        .await
        .unwrap();
    let node = schemas
        .objects
        .into_iter()
        .find(|item| item.name == schema)
        .unwrap();
    assert!(
        explorer
            .search(std::slice::from_ref(&profile.id), "test\"orders")
            .is_empty()
    );
    let tables = explorer
        .list_children(&profile, password, node.clone(), false)
        .await
        .unwrap();
    let table = tables
        .objects
        .iter()
        .find(|item| item.name == "Test\"Orders")
        .unwrap()
        .clone();
    assert!(
        tables
            .objects
            .iter()
            .any(|item| item.kind == ObjectKind::View)
    );
    let cols = explorer
        .list_children(&profile, password, table.clone(), false)
        .await
        .unwrap();
    assert_eq!(cols.objects[0].name, "item.id");
    assert_eq!(cols.objects[0].data_type.as_deref(), Some("bigint"));
    let sql = explorer.preview_sql(&profile, &table).unwrap();
    assert_eq!(sql, format!("SELECT *\nFROM {qualified}\nLIMIT 200;"));
    assert_eq!(server.client.simple_query(&sql).await.unwrap().len(), 2);
    let refreshed = explorer
        .list_children(&profile, password, node, true)
        .await
        .unwrap();
    assert!(refreshed.generation > cols.generation);
    assert!(
        explorer
            .search(std::slice::from_ref(&profile.id), "item.id")
            .is_empty()
    );
    server
        .client
        .batch_execute(&format!(
            "DROP SCHEMA {} CASCADE",
            quote_identifier(&schema)
        ))
        .await
        .unwrap();
}

#[tokio::test]
async fn catalog_keeps_other_nodes_available_after_permission_error() {
    let (profile, password) =
        profile_from_url(&std::env::var("ROWQUILL_TEST_PG_URL").expect("disposable PostgreSQL"))
            .unwrap();
    let server = connect(&profile, password.as_deref().map(String::as_str))
        .await
        .unwrap();
    let schema = format!("rq_private_{}", Uuid::new_v4().simple());
    let reader = format!("rq_reader_{}", Uuid::new_v4().simple());
    server
        .client
        .batch_execute(&format!(
            "CREATE ROLE {reader}; CREATE SCHEMA {schema}; SET ROLE {reader}"
        ))
        .await
        .unwrap();
    let root = ObjectRef::database(&profile);
    let children = catalog::children(&server.client, &root).await.unwrap();
    let private = children.iter().find(|node| node.name == schema).unwrap();
    assert_eq!(
        catalog::children(&server.client, private)
            .await
            .unwrap_err()
            .code,
        "catalog_permission"
    );
    let public = children.iter().find(|node| node.name == "public").unwrap();
    assert!(catalog::children(&server.client, public).await.is_ok());
    server
        .client
        .batch_execute(&format!(
            "RESET ROLE; DROP SCHEMA {schema}; DROP ROLE {reader}"
        ))
        .await
        .unwrap();
}
