use rowquill::sql_assist::{CompletionRequest, RelationColumns, complete, format_sql};

#[test]
fn completion_resolves_inner_cte_and_alias_scope() {
    let query = "WITH c AS (SELECT 1 AS outer_col) SELECT x.outer_col FROM c x WHERE EXISTS (WITH c AS (SELECT 1 AS inner_col) SELECT x.| FROM c x)";
    let request = |query: &str| CompletionRequest {
        text: query.replace('|', ""),
        cursor_utf16: query.split('|').next().unwrap().encode_utf16().count() as u32,
        connection_id: "catalog".into(),
        catalog_generation: 3,
    };
    let relations = [RelationColumns {
        schema: "public".into(),
        name: "orders".into(),
        columns: vec!["order_id".into()],
    }];
    let items = complete(&request(query), &relations).unwrap();
    assert_eq!(
        items
            .iter()
            .map(|item| item.label.as_str())
            .collect::<Vec<_>>(),
        ["inner_col"]
    );
    let items = complete(&request("SELECT o.or| FROM public.orders AS o"), &relations).unwrap();
    assert_eq!(items[0].label, "order_id");
    assert_eq!(items[0].start_utf16, 9);
    assert_eq!(items[0].end_utf16, 11);
    let [orders] = relations;
    let relations = [
        orders,
        RelationColumns {
            schema: "public".into(),
            name: "people".into(),
            columns: vec!["person_id".into()],
        },
    ];
    let items = complete(
        &request("SELECT a.person_id FROM people a UNION ALL SELECT a.| FROM orders a"),
        &relations,
    )
    .unwrap();
    assert_eq!(
        items
            .iter()
            .map(|item| item.label.as_str())
            .collect::<Vec<_>>(),
        ["order_id"]
    );
}

#[test]
fn formatter_preserves_literals_and_comments() {
    let sql = "select E'not\\nSELECT', $$from -- quoted$$, 'first'\n 'second' /* keep\nfrom */ from t -- end\nwhere id = 1";
    let formatted = format_sql(sql).unwrap();
    assert!(formatted.starts_with("SELECT "));
    assert!(formatted.contains("\nFROM t -- end\nWHERE"));
    for expected in [
        "E'not\\nSELECT'",
        "$$from -- quoted$$",
        "'first'\n 'second'",
        "/* keep\nfrom */",
    ] {
        assert!(formatted.contains(expected));
    }
}
