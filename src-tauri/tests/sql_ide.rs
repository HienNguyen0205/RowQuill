use rowquill::{
    profiles::Engine,
    sql_assist::{
        CompletionRequest, RelationColumns, ResolvedColumns, complete_for_engine,
        relation_references_for_engine,
    },
    sql_ide::{Edit, inspect, rename},
};

fn caret(marked: &str) -> (String, u32) {
    (
        marked.replace('|', ""),
        marked.split('|').next().unwrap().encode_utf16().count() as u32,
    )
}

fn apply(sql: &str, edits: &[Edit]) -> String {
    let mut units: Vec<_> = sql.encode_utf16().collect();
    for edit in edits.iter().rev() {
        assert_eq!(
            String::from_utf16(&units[edit.start_utf16 as usize..edit.end_utf16 as usize]).unwrap(),
            edit.original
        );
        units.splice(
            edit.start_utf16 as usize..edit.end_utf16 as usize,
            edit.replacement.encode_utf16(),
        );
    }
    String::from_utf16(&units).unwrap()
}

#[test]
fn renames_one_postgres_binding_including_correlated_references_and_wildcards() {
    let (sql, cursor) = caret(
        "SELECT '🪶 a.id'; SELECT a|.id, a.* FROM public.orders AS a
      WHERE EXISTS (SELECT a.id FROM notes n WHERE n.order_id = a.id)
      AND EXISTS (SELECT a.id FROM archive a WHERE a.id = 1) -- a.id",
    );
    let plan = rename(&sql, cursor, "current order").unwrap();
    assert_eq!(plan.edits.len(), 5);
    assert_eq!(plan.edits.iter().filter(|edit| edit.declaration).count(), 1);
    let text = apply(&sql, &plan.edits);
    assert!(text.contains(
        "SELECT \"current order\".id, \"current order\".* FROM public.orders AS \"current order\""
    ));
    assert!(text.contains(
        "SELECT \"current order\".id FROM notes n WHERE n.order_id = \"current order\".id"
    ));
    assert!(text.contains("SELECT a.id FROM archive a WHERE a.id = 1) -- a.id"));
    assert!(text.starts_with("SELECT '🪶 a.id';"));
}

#[test]
fn cte_rename_respects_shadowing_and_implicit_table_qualifiers() {
    let (sql, cursor) = caret(
        "WITH so|urce(id) AS (SELECT 1) SELECT source.id FROM source
      WHERE EXISTS (WITH source AS (SELECT 2 AS id) SELECT source.id FROM source)",
    );
    let plan = rename(&sql, cursor, "picked").unwrap();
    assert_eq!(plan.edits.len(), 3);
    let text = apply(&sql, &plan.edits);
    assert!(text.starts_with("WITH picked(id) AS (SELECT 1) SELECT picked.id FROM picked"));
    assert!(text.contains("WITH source AS (SELECT 2 AS id) SELECT source.id FROM source"));
}

#[test]
fn rejects_rename_that_captures_another_binding_or_unqualified_row_reference() {
    let (sql, cursor) = caret(
        "SELECT a|.id FROM public.orders a WHERE EXISTS (SELECT 1 FROM customers b WHERE b.id = a.id)",
    );
    assert_eq!(
        rename(&sql, cursor, "b").unwrap_err().code,
        "rename_collision"
    );
    let (sql, cursor) = caret("SELECT row_to_json(a), a|.id FROM public.orders a");
    assert_eq!(
        rename(&sql, cursor, "fresh").unwrap_err().code,
        "rename_scope"
    );
}

#[test]
fn refuses_aliases_that_postgres_could_truncate_and_capture() {
    let prefix = "a".repeat(63);
    let (sql, cursor) = caret(&format!(
        "SELECT x|.id, (SELECT x.id FROM child AS {prefix}b) FROM parent AS x"
    ));
    assert_eq!(
        rename(&sql, cursor, &prefix).unwrap_err().code,
        "rename_scope"
    );
}

#[test]
fn keeps_join_and_derived_subquery_bindings_separate() {
    let (sql, cursor) = caret(
        "SELECT a|.id FROM orders a
      WHERE EXISTS (SELECT 1 FROM b JOIN c ON c.id = a.id JOIN d a ON a.id = c.id)
      AND EXISTS (SELECT a.id FROM (SELECT a.id) q, orders a)",
    );
    let plan = rename(&sql, cursor, "outer_order").unwrap();
    let updated = apply(&sql, &plan.edits);
    assert!(updated.contains("JOIN c ON c.id = outer_order.id JOIN d a ON a.id = c.id"));
    assert!(updated.contains("SELECT a.id FROM (SELECT outer_order.id) q, orders a"));
}

#[test]
fn declines_cte_rename_with_an_unmodeled_table_body() {
    let (sql, cursor) = caret("WITH a| AS (SELECT 1 AS id) TABLE a");
    assert_eq!(
        rename(&sql, cursor, "other").unwrap_err().code,
        "rename_scope"
    );
}

#[test]
fn reports_ambiguous_columns_and_replaces_misspelled_qualified_columns() {
    let relations = [
        ResolvedColumns {
            requested_schema: Some("public".into()),
            relation: RelationColumns {
                schema: "public".into(),
                name: "orders".into(),
                columns: vec!["id".into(), "quantity".into()],
            },
        },
        ResolvedColumns {
            requested_schema: Some("public".into()),
            relation: RelationColumns {
                schema: "public".into(),
                name: "people".into(),
                columns: vec!["id".into()],
            },
        },
    ];
    let (sql, cursor) =
        caret("SELECT '🪶', i|d, o.quantty FROM public.orders o JOIN public.people p ON o.id=p.id");
    let report = inspect(&sql, cursor, Engine::Postgres, &relations).unwrap();
    let ambiguous = report
        .issues
        .iter()
        .find(|issue| issue.code == "ambiguous_column")
        .unwrap();
    assert_eq!(ambiguous.fixes.len(), 2);
    let qualified = apply(&sql, &ambiguous.fixes[0].edits);
    assert!(qualified.contains("o.id, o.quantty") || qualified.contains("o.\"id\", o.quantty"));
    let typo = report
        .issues
        .iter()
        .find(|issue| issue.code == "unknown_column")
        .unwrap();
    assert!(apply(&sql, &typo.fixes[0].edits).contains("o.quantity FROM"));
}

#[test]
fn completion_projects_derived_source_with_native_quotes() {
    for (engine, quoted, expected) in [
        (Engine::Mysql, "`line qty`", "`line qty`"),
        (Engine::Sqlite, "[line qty]", "\"line qty\""),
    ] {
        let (text, cursor_utf16) = caret(&format!("SELECT d.li| FROM (SELECT 1 AS {quoted}) d"));
        let request = CompletionRequest {
            text,
            cursor_utf16,
            connection_id: "fixture".into(),
            catalog_generation: 0,
        };
        let items = complete_for_engine(&request, &[], engine).unwrap();
        assert_eq!(
            (items[0].label.as_str(), items[0].insert_text.as_str()),
            ("line qty", expected)
        );
    }
}

#[test]
fn mysql_completion_preserves_case_sensitive_relation_names() {
    let (text, cursor_utf16) = caret("SELECT T.It| FROM Store.OrderItems T");
    let request = CompletionRequest {
        text,
        cursor_utf16,
        connection_id: "fixture".into(),
        catalog_generation: 0,
    };
    let columns = [RelationColumns {
        schema: "Store".into(),
        name: "OrderItems".into(),
        columns: vec!["ItemCode".into()],
    }];
    let references = relation_references_for_engine(&request, Engine::Mysql).unwrap();
    assert!(references.contains(&(Some("Store".into()), "OrderItems".into())));
    let items = complete_for_engine(&request, &columns, Engine::Mysql).unwrap();
    assert_eq!(items[0].insert_text, "`ItemCode`");
}

#[test]
fn completion_keeps_columns_after_a_partial_alias_list_and_ignores_comments() {
    let columns = [RelationColumns {
        schema: "public".into(),
        name: "orders".into(),
        columns: vec!["id".into(), "note".into()],
    }];
    let request = |text| {
        let (text, cursor_utf16) = caret(text);
        CompletionRequest {
            text,
            cursor_utf16,
            connection_id: "fixture".into(),
            catalog_generation: 0,
        }
    };
    let items = complete_for_engine(
        &request("SELECT o.| FROM orders o(order_id)"),
        &columns,
        Engine::Postgres,
    )
    .unwrap();
    assert_eq!(
        items
            .iter()
            .map(|item| item.label.as_str())
            .collect::<Vec<_>>(),
        ["note", "order_id"]
    );
    let items = complete_for_engine(
        &request("SELECT 1 /*no|te*/ FROM orders"),
        &columns,
        Engine::Postgres,
    )
    .unwrap();
    assert!(items.is_empty());
}
