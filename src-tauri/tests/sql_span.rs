use rowquill::sql_span::{
    TextSelection, editor_position, resolve_statement, validate_single_query,
};

fn selection(anchor_utf16: u32, focus_utf16: u32) -> TextSelection {
    TextSelection {
        anchor_utf16,
        focus_utf16,
    }
}

#[test]
fn finds_statement_with_nested_comment_and_dollar_quote() {
    let sql = "/* outer /* ; */ */ SELECT $body$a;b$body$, E'it\\'s;';\nSELECT 2;";
    let first = resolve_statement(sql, selection(34, 34)).unwrap();
    let second = resolve_statement(sql, selection(61, 61)).unwrap();
    assert_eq!(
        &sql[first.start_utf16 as usize..first.end_utf16 as usize],
        "SELECT $body$a;b$body$, E'it\\'s;';"
    );
    assert_eq!(
        &sql[second.start_utf16 as usize..second.end_utf16 as usize],
        "SELECT 2;"
    );
}

#[test]
fn rejects_mvp_multi_statement_selection() {
    let sql = "SELECT ';'; SELECT 2;";
    assert_eq!(
        resolve_statement(sql, selection(sql.len() as u32, 0))
            .unwrap_err()
            .code,
        "multiple_statements"
    );
}

#[test]
fn maps_server_position_after_emoji() {
    assert_eq!(editor_position("SELECT '🙂', invalid", 13, 13), 26);
    let sql = "-- 🙂\n SELECT 2;";
    let span = resolve_statement(sql, selection(13, 13)).unwrap();
    assert_eq!(span.start_utf16, 7);
}

#[test]
fn a_semicolon_inside_a_quoted_identifier_is_not_a_boundary() {
    let sql = "select \"weird; column\"; select 2;";
    assert_eq!(
        resolve_statement(sql, selection(15, 15)).unwrap().end_utf16,
        23
    );
}

#[test]
fn refuses_a_span_that_can_be_two_statements_with_legacy_backslash_escapes() {
    let sql = "SELECT 'foo\\' -- '; SELECT 2;";
    assert_eq!(
        validate_single_query(sql).unwrap_err().code,
        "ambiguous_statement"
    );
    assert!(validate_single_query("SELECT 'C:\\';").is_ok());
}

#[test]
fn trailing_unicode_whitespace_does_not_invert_the_range() {
    for sql in [
        "SELECT 1;\u{a0}",
        "SELECT 1; \u{a0}",
        "SELECT 1; \u{3000}\n",
    ] {
        let end = sql.encode_utf16().count() as u32;
        for caret in [0, end] {
            let span = resolve_statement(sql, selection(caret, caret)).unwrap();
            assert_eq!(
                (span.start_utf16, span.end_utf16),
                (0, 9),
                "{sql:?} at {caret}"
            );
        }
    }
    let span = resolve_statement("SELECT 1\u{a0}", selection(9, 9)).unwrap();
    assert_eq!((span.start_utf16, span.end_utf16), (0, 8));
}
