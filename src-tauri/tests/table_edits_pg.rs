use rowquill::{
    catalog::{ObjectKind, ObjectRef},
    postgres::{
        connection::{connect, profile_from_url},
        edits::{EditBatch, EditOperation, EditStatus, apply},
        table::{Filter, Sort, TableBrowseRequest, browse},
    },
};

#[tokio::test]
async fn rolls_back_batch_when_composite_pk_row_changes() {
    let (mut profile, password) =
        profile_from_url(&std::env::var("ROWQUILL_TEST_PG_URL").expect("disposable PostgreSQL"))
            .unwrap();
    let password = password.as_deref().map(String::as_str);
    let mut server = connect(&profile, password).await.unwrap();
    let other = connect(&profile, password).await.unwrap();
    let name = format!("rq_edits_{}", uuid::Uuid::new_v4().simple());
    server.client.batch_execute(&format!("CREATE TABLE public.{name} (account integer, id bigint, note text, active boolean DEFAULT true, PRIMARY KEY(account, id)); INSERT INTO public.{name} VALUES (1, 9223372036854775807, 'first'), (2, 9223372036854775807, 'second')")).await.unwrap();
    let request = TableBrowseRequest {
        object: ObjectRef {
            connection_id: profile.id.clone(),
            database: profile.database.clone(),
            schema: Some("public".into()),
            kind: ObjectKind::Table,
            name: name.clone(),
            relation: None,
            data_type: None,
        },
        column_rules: vec![],
        filters: vec![],
        sort: vec![],
        cursor: None,
        page_size: 10,
    };
    let original = browse(&server.client, &profile, &request).await.unwrap();
    let update = |row: usize, value: &str| EditOperation::Update {
        identity: original.rows[row].identity.clone().unwrap(),
        values: [("note".into(), Some(value.into()))].into(),
    };
    let batch = EditBatch {
        table: original.table.clone(),
        operations: vec![update(0, "mine"), update(1, "also mine")],
    };
    let mut retargeted = profile.clone();
    retargeted.host = "another-postgres.example".into();
    let rejected = apply(&mut server.client, &retargeted, &batch).await;
    assert_eq!(rejected.status, EditStatus::Conflict);
    other
        .client
        .execute(
            &format!("UPDATE public.{name} SET note = $1 WHERE account = 2"),
            &[&"concurrent"],
        )
        .await
        .unwrap();
    let report = apply(&mut server.client, &profile, &batch).await;
    assert_eq!(report.status, EditStatus::Conflict);
    assert_eq!(report.operation_index, Some(1));
    let after = browse(&server.client, &profile, &request).await.unwrap();
    assert_eq!(after.rows[0].cells[2].as_deref(), Some("first"));
    assert_eq!(after.rows[1].cells[2].as_deref(), Some("concurrent"));

    let mut malicious = request.clone();
    malicious.filters = vec![Filter {
        column: "note".into(),
        value: Some("' OR true --".into()),
    }];
    assert!(
        browse(&server.client, &profile, &malicious)
            .await
            .unwrap()
            .rows
            .is_empty()
    );
    malicious.sort = vec![Sort {
        column: "note; select 1 --".into(),
        descending: false,
    }];
    assert_eq!(
        browse(&server.client, &profile, &malicious)
            .await
            .unwrap_err()
            .code,
        "table_column"
    );

    profile.grid_read_only = true;
    assert!(
        !browse(&server.client, &profile, &request)
            .await
            .unwrap()
            .editable
    );
    let locked = apply(&mut server.client, &profile, &batch).await;
    assert_eq!(locked.status, EditStatus::Failed);
    assert_eq!(locked.error.unwrap().code, "grid_read_only");
    profile.grid_read_only = false;

    let mut paged = request.clone();
    paged.page_size = 1;
    paged.sort = vec![Sort {
        column: "id".into(),
        descending: true,
    }];
    let first = browse(&server.client, &profile, &paged).await.unwrap();
    paged.cursor = first.next_cursor;
    assert!(paged.cursor.is_some());
    let second = browse(&server.client, &profile, &paged).await.unwrap();
    assert_ne!(first.rows[0].cells[0], second.rows[0].cells[0]);
    assert_eq!(
        first.rows[0].cells[1].as_deref(),
        Some("9223372036854775807")
    );

    let batch = EditBatch {
        table: after.table,
        operations: vec![
            update(0, "committed"),
            EditOperation::Delete {
                identity: after.rows[1].identity.clone().unwrap(),
            },
            EditOperation::Insert {
                values: [
                    ("account".into(), Some("3".into())),
                    ("id".into(), Some("9".into())),
                    ("note".into(), None),
                ]
                .into(),
            },
        ],
    };
    assert_eq!(
        apply(&mut server.client, &profile, &batch).await.status,
        EditStatus::Committed
    );
    let committed = browse(&server.client, &profile, &request).await.unwrap();
    assert_eq!(committed.rows[0].cells[2].as_deref(), Some("committed"));
    assert_eq!(
        committed.rows[1].cells,
        [
            Some("3".into()),
            Some("9".into()),
            None,
            Some("true".into())
        ]
    );
    server
        .client
        .batch_execute(&format!("DROP TABLE public.{name}"))
        .await
        .unwrap();
}

#[tokio::test]
async fn filters_and_sorts_keep_null_rows_in_place() {
    let (profile, password) =
        profile_from_url(&std::env::var("ROWQUILL_TEST_PG_URL").expect("disposable PostgreSQL"))
            .unwrap();
    let server = connect(&profile, password.as_deref().map(String::as_str))
        .await
        .unwrap();
    let name = format!("rq_filters_{}", uuid::Uuid::new_v4().simple());
    server.client.batch_execute(&format!("CREATE TABLE public.{name} (id integer PRIMARY KEY, note text); INSERT INTO public.{name} VALUES (1, 'a'), (2, NULL), (3, 'b')")).await.unwrap();
    let request = TableBrowseRequest {
        object: ObjectRef {
            connection_id: profile.id.clone(),
            database: profile.database.clone(),
            schema: Some("public".into()),
            kind: ObjectKind::Table,
            name: name.clone(),
            relation: None,
            data_type: None,
        },
        column_rules: vec![],
        filters: vec![],
        sort: vec![],
        cursor: None,
        page_size: 10,
    };
    let filter = |column: &str, value: Option<&str>| Filter {
        column: column.into(),
        value: value.map(Into::into),
    };
    let mut seen = Vec::new();
    for (filters, descending) in [
        (vec![filter("note", None)], false),
        (vec![filter("note", Some("a"))], false),
        (vec![filter("note", None), filter("id", Some("2"))], false),
        (vec![], true),
    ] {
        let mut request = request.clone();
        request.filters = filters;
        if descending {
            request.sort = vec![Sort {
                column: "note".into(),
                descending,
            }];
        }
        let page = browse(&server.client, &profile, &request).await;
        seen.push(page.map(|page| {
            page.rows
                .into_iter()
                .map(|row| row.cells[0].clone().unwrap())
                .collect::<Vec<_>>()
                .join(",")
        }));
    }
    server
        .client
        .batch_execute(&format!("DROP TABLE public.{name}"))
        .await
        .unwrap();
    let seen: Vec<_> = seen.into_iter().map(Result::unwrap).collect();
    assert_eq!(seen, ["2", "1", "2", "3,1,2"]);
}

#[tokio::test]
async fn unvalidated_not_null_keeps_null_rows_last() {
    let (profile, password) =
        profile_from_url(&std::env::var("ROWQUILL_TEST_PG_URL").expect("disposable PostgreSQL"))
            .unwrap();
    let server = connect(&profile, password.as_deref().map(String::as_str))
        .await
        .unwrap();
    let version: i32 = server
        .client
        .query_one("SELECT current_setting('server_version_num')::int4", &[])
        .await
        .unwrap()
        .get(0);
    if version < 180_000 {
        eprintln!("skipped: NOT NULL ... NOT VALID needs PostgreSQL 18, server is {version}");
        return;
    }
    let name = format!("rq_notvalid_{}", uuid::Uuid::new_v4().simple());
    server.client.batch_execute(&format!("CREATE TABLE public.{name} (id integer PRIMARY KEY, note text); INSERT INTO public.{name} VALUES (1, 'a'), (2, NULL), (3, 'b'); ALTER TABLE public.{name} ADD CONSTRAINT {name}_note NOT NULL note NOT VALID")).await.unwrap();
    let request = TableBrowseRequest {
        object: ObjectRef {
            connection_id: profile.id.clone(),
            database: profile.database.clone(),
            schema: Some("public".into()),
            kind: ObjectKind::Table,
            name: name.clone(),
            relation: None,
            data_type: None,
        },
        column_rules: vec![],
        filters: vec![],
        sort: vec![Sort {
            column: "note".into(),
            descending: true,
        }],
        cursor: None,
        page_size: 10,
    };
    let page = browse(&server.client, &profile, &request).await;
    server
        .client
        .batch_execute(&format!("DROP TABLE public.{name}"))
        .await
        .unwrap();
    let ids: Vec<_> = page
        .unwrap()
        .rows
        .into_iter()
        .map(|row| row.cells[0].clone().unwrap())
        .collect();
    assert_eq!(ids, ["3", "1", "2"]);
}

#[tokio::test]
async fn a_page_over_the_size_limit_leaves_the_connection_usable() {
    let (profile, password) =
        profile_from_url(&std::env::var("ROWQUILL_TEST_PG_URL").unwrap()).unwrap();
    let server = connect(&profile, password.as_deref().map(String::as_str))
        .await
        .unwrap();
    let name = format!("rq_page_{}", uuid::Uuid::new_v4().simple());
    server.client.batch_execute(&format!("CREATE TABLE public.{name}(n integer PRIMARY KEY, note text); INSERT INTO public.{name} SELECT n, repeat('x', 1000000) FROM generate_series(1,101) n")).await.unwrap();
    let mut request = TableBrowseRequest {
        object: ObjectRef {
            connection_id: profile.id.clone(),
            database: profile.database.clone(),
            schema: Some("public".into()),
            kind: ObjectKind::Table,
            name: name.clone(),
            relation: None,
            data_type: None,
        },
        column_rules: vec![],
        filters: vec![],
        sort: vec![],
        cursor: None,
        page_size: 100,
    };
    assert_eq!(
        browse(&server.client, &profile, &request)
            .await
            .unwrap_err()
            .code,
        "table_page_size"
    );
    request.page_size = 10;
    let page = browse(&server.client, &profile, &request).await.unwrap();
    assert_eq!((page.rows.len(), page.next_cursor), (10, Some(10)));
    server
        .client
        .batch_execute(&format!("UPDATE public.{name} SET note='small'"))
        .await
        .unwrap();
    request.page_size = 101;
    let page = browse(&server.client, &profile, &request).await.unwrap();
    assert_eq!((page.rows.len(), page.next_cursor), (101, None));
    server
        .client
        .batch_execute(&format!("DROP TABLE public.{name}"))
        .await
        .unwrap();
}

#[tokio::test]
async fn a_key_to_a_partitioned_table_opens_the_table_and_not_its_partitions() {
    let (profile, password) =
        profile_from_url(&std::env::var("ROWQUILL_TEST_PG_URL").expect("disposable PostgreSQL"))
            .unwrap();
    let server = connect(&profile, password.as_deref().map(String::as_str))
        .await
        .unwrap();
    let schema = format!("rq_partitions_{}", uuid::Uuid::new_v4().simple());
    server
        .client
        .batch_execute(&format!(
            "CREATE SCHEMA {schema}; SET search_path = {schema};
             CREATE TABLE plain (id integer PRIMARY KEY);
             CREATE TABLE parent (id integer PRIMARY KEY) PARTITION BY RANGE (id);
             CREATE TABLE parent_low PARTITION OF parent FOR VALUES FROM (0) TO (100);
             CREATE TABLE parent_high PARTITION OF parent FOR VALUES FROM (100) TO (200);
             CREATE TABLE child (k integer, parent_id integer REFERENCES parent, plain_id integer REFERENCES plain) PARTITION BY RANGE (k);
             CREATE TABLE child_low PARTITION OF child FOR VALUES FROM (0) TO (100);
             RESET search_path"
        ))
        .await
        .unwrap();
    for table in ["child", "child_low"] {
        let request = TableBrowseRequest {
            object: ObjectRef {
                schema: Some(schema.clone()),
                kind: ObjectKind::Table,
                name: table.into(),
                ..ObjectRef::database(&profile)
            },
            column_rules: vec![],
            filters: vec![],
            sort: vec![],
            cursor: None,
            page_size: 10,
        };
        let page = browse(&server.client, &profile, &request).await.unwrap();
        let mut targets: Vec<_> = page
            .foreign_keys
            .iter()
            .map(|key| key.target.name.as_str())
            .collect();
        targets.sort_unstable();
        assert_eq!(targets, ["parent", "plain"], "{table}");
    }
    server
        .client
        .batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .await
        .unwrap();
}
