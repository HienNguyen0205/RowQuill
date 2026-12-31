use crate::{error::AppError, profiles::Engine, sql_span::parameter_ranges};
use serde::Deserialize;
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashSet},
    fmt::Write,
    ops::Range,
};

const MAX_SQL_BYTES: usize = 8 * 1024 * 1024;

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum ParameterValue {
    Auto { value: String },
    Text { value: String },
    Number { value: String },
    Null,
}

pub(crate) type ParameterValues = BTreeMap<String, ParameterValue>;

fn invalid(message: &str) -> AppError {
    AppError::new("query_parameters", message, false)
}

fn ranges(sql: &str, engine: Engine) -> Result<Vec<Range<usize>>, AppError> {
    if sql.len() > MAX_SQL_BYTES {
        return Err(invalid("The SQL statement exceeds 8 MiB."));
    }
    // shortcut: assumes MySQL's default escapes; read the session's sql_mode if NO_BACKSLASH_ESCAPES matters.
    let found = parameter_ranges(sql, engine, engine == Engine::Mysql)?;
    // A PostgreSQL session can turn backslash escapes on, and values are inserted as quoted text.
    // Only expand names that both interpretations agree on.
    if engine == Engine::Postgres
        && !found.is_empty()
        && sql.contains('\\')
        && parameter_ranges(sql, engine, true)? != found
    {
        return Err(invalid(
            "Backslash escaping makes the query parameter positions ambiguous.",
        ));
    }
    Ok(found)
}

/// The name of the parameter at `range`. Each `?` is named by its position: ?1, ?2 and so on.
fn name<'a>(sql: &'a str, range: &Range<usize>, position: &mut u32) -> Cow<'a, str> {
    if range.len() > 1 {
        return sql[range.start + 1..range.end].into();
    }
    *position += 1;
    format!("?{position}").into()
}

pub(crate) fn names(sql: &str, engine: Engine) -> Result<Vec<String>, AppError> {
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    let mut position = 0;
    for range in ranges(sql, engine)? {
        let name = name(sql, &range, &mut position);
        if name.len() > 128 {
            return Err(invalid(
                "Query parameter names may contain up to 128 characters.",
            ));
        }
        if seen.insert(name.clone()) {
            names.push(name.into_owned());
            if names.len() > 100 {
                return Err(invalid("A query may have up to 100 parameters."));
            }
        }
    }
    Ok(names)
}

fn is_number(value: &str) -> bool {
    value
        .bytes()
        .all(|byte| matches!(byte, b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-'))
        && serde_json::from_str::<serde_json::Number>(value).is_ok()
}

fn hex(value: &str) -> String {
    let mut encoded = String::with_capacity(value.len() * 2);
    for byte in value.bytes() {
        let _ = write!(encoded, "{byte:02X}");
    }
    encoded
}

fn literal(engine: Engine, parameter: &ParameterValue) -> Result<String, AppError> {
    let value = match parameter {
        ParameterValue::Null => return Ok("NULL".to_owned()),
        ParameterValue::Auto { value }
        | ParameterValue::Text { value }
        | ParameterValue::Number { value } => value,
    };
    if value.len() > 64 * 1024 {
        return Err(invalid(
            "A query parameter value may contain up to 64 KiB of text.",
        ));
    }
    if !matches!(parameter, ParameterValue::Text { .. }) && is_number(value) {
        // A following cast or operator must apply to the signed value as a whole.
        return Ok(if value.starts_with('-') {
            format!("({value})")
        } else {
            value.clone()
        });
    }
    if matches!(parameter, ParameterValue::Number { .. }) {
        return Err(invalid(
            "Enter a valid number for each numeric query parameter.",
        ));
    }
    match engine {
        Engine::Postgres if value.contains('\0') => Err(invalid(
            "PostgreSQL text parameters cannot contain a NUL character.",
        )),
        Engine::Postgres if value.contains('\\') => Ok(format!(
            "E'{}'",
            value.replace('\\', "\\134").replace('\'', "''")
        )),
        Engine::Mysql => Ok(format!("CONVERT(X'{}' USING utf8mb4)", hex(value))),
        Engine::Sqlite if value.contains('\0') => Ok(format!("CAST(X'{}' AS TEXT)", hex(value))),
        _ => Ok(format!("'{}'", value.replace('\'', "''"))),
    }
}

#[derive(Default)]
pub(crate) struct ParameterOffsets(Vec<(Range<u32>, Range<u32>)>);

impl ParameterOffsets {
    pub(crate) fn original(&self, offset: u32) -> u32 {
        let mut previous = (0, 0);
        for (bound, original) in &self.0 {
            if offset < bound.start {
                break;
            }
            if offset < bound.end {
                return original.start;
            }
            previous = (bound.end, original.end);
        }
        previous.1 + (offset - previous.0)
    }
}

pub(crate) fn bind(
    engine: Engine,
    sql: String,
    values: Option<ParameterValues>,
) -> Result<(String, ParameterOffsets), AppError> {
    let Some(values) = values else {
        return Ok((sql, ParameterOffsets::default()));
    };
    if values.len() > 100 || values.keys().any(|key| key.len() > 128) {
        return Err(invalid("The query parameter names or count are invalid."));
    }
    let literals = values
        .iter()
        .map(|(name, value)| Ok((name.as_str(), literal(engine, value)?)))
        .collect::<Result<BTreeMap<_, _>, AppError>>()?;
    let mut result = String::with_capacity(sql.len());
    let mut offsets = ParameterOffsets::default();
    let (mut cursor, mut original_end, mut bound_end) = (0, 0, 0);
    let mut position = 0;
    for range in ranges(&sql, engine)? {
        let value = literals
            .get(name(&sql, &range, &mut position).as_ref())
            .ok_or_else(|| invalid("Enter a value for each query parameter."))?;
        let plain = &sql[cursor..range.start];
        if result.len() + plain.len() + value.len() + 2 > MAX_SQL_BYTES {
            return Err(invalid(
                "The SQL statement with parameter values exceeds 8 MiB.",
            ));
        }
        result.push_str(plain);
        result.push(' ');
        result.push_str(value);
        result.push(' ');
        let plain_width = plain.encode_utf16().count() as u32;
        let original_start = original_end + plain_width;
        let bound_start = bound_end + plain_width;
        original_end = original_start + (range.end - range.start) as u32;
        bound_end = bound_start + value.encode_utf16().count() as u32 + 2;
        offsets
            .0
            .push((bound_start..bound_end, original_start..original_end));
        cursor = range.end;
    }
    if result.len() + sql.len() - cursor > MAX_SQL_BYTES {
        return Err(invalid(
            "The SQL statement with parameter values exceeds 8 MiB.",
        ));
    }
    result.push_str(&sql[cursor..]);
    Ok((result, offsets))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_unique_names_in_order_outside_sql_literals_and_comments() {
        assert_eq!(names("SELECT :id::text, ':literal', \"id:field\", $body$:body$body$, E':escape', :id; /* nested /* :comment */ :ignored */ SELECT :next -- :line", Engine::Postgres).unwrap(), ["id", "next"]);
        assert_eq!(
            names("SELECT `:identifier`, :id # :line\n, :next", Engine::Mysql).unwrap(),
            ["id", "next"]
        );
        assert_eq!(
            names(
                "SELECT [:identifier], :id, 'it''s :literal'",
                Engine::Sqlite
            )
            .unwrap(),
            ["id"]
        );
    }

    #[test]
    fn backslashes_in_strings_follow_each_engine() {
        for sql in [
            r"INSERT INTO t VALUES ('Don\'t forget :smile:')",
            r"SELECT 'a\':id'",
        ] {
            assert!(names(sql, Engine::Mysql).unwrap().is_empty(), "{sql}");
        }
        assert_eq!(
            names(
                r"SELECT * FROM t WHERE a = 'it\'s :x' AND id = :id",
                Engine::Mysql
            )
            .unwrap(),
            ["id"]
        );
        assert!(
            names(r"SELECT 'C:\', ':x'", Engine::Postgres)
                .unwrap()
                .is_empty()
        );
        // PostgreSQL can turn backslash escapes on for a session, which would move this name into a string.
        assert!(names(r"SELECT 'C:\', :id", Engine::Postgres).is_err());
    }

    #[test]
    fn question_marks_are_numbered_in_order() {
        for engine in [Engine::Postgres, Engine::Mysql, Engine::Sqlite] {
            let sql = "SELECT '?', \"?\" /* ? */ FROM t WHERE a = ? AND b IN (?, :id) AND c LIKE ?||'%' LIMIT ? OFFSET ?";
            assert_eq!(
                names(sql, engine).unwrap(),
                ["?1", "?2", "id", "?3", "?4", "?5"]
            );
        }
        assert_eq!(names("SELECT a ? b", Engine::Mysql).unwrap(), ["?1"]);
        // SQLite numbers these itself.
        assert!(names("SELECT ?1", Engine::Sqlite).unwrap().is_empty());

        let values = ["O'Brien", "7"].map(|value| ParameterValue::Auto {
            value: value.into(),
        });
        let values = ["?1", "?2"].map(str::to_owned).into_iter().zip(values);
        let (sql, _) = bind(Engine::Sqlite, "SELECT ?, ?".into(), Some(values.collect())).unwrap();
        rusqlite::Connection::open_in_memory()
            .unwrap()
            .query_row(&sql, [], |row| {
                assert_eq!(row.get::<_, String>(0)?, "O'Brien");
                assert_eq!(row.get::<_, i64>(1)?, 7);
                Ok(())
            })
            .unwrap();
    }

    #[test]
    fn postgres_question_mark_operators_are_not_parameters() {
        for sql in [
            "SELECT data ? 'key' FROM t",
            "SELECT data?'key', \"Data\" ? 'key', t.\"select\" ? 'key', t.values ? 'key'",
            "SELECT data ?| ARRAY['a'], data ?& ARRAY['a'], data ?? 'key'",
            "SELECT '{}'::jsonb ? 'key', (a || b) ? 'key', tags[1] ? 'key', $1 ? 'key'",
            "SELECT data /* note */ ? 'key', data @? '$.a'",
            "SELECT data OPERATOR(pg_catalog.?) 'key'",
            "CREATE OPERATOR ? (LEFTARG = a, FUNCTION = f)",
        ] {
            assert!(names(sql, Engine::Postgres).unwrap().is_empty(), "{sql}");
        }
        for (sql, count) in [
            ("SELECT * FROM t WHERE data ? ? AND id=?", 2),
            ("SELECT ?::int, -?, ARRAY[?], f(?), coalesce(a, ?)", 5),
            ("UPDATE t SET a = ?, b = CASE WHEN ? THEN ? ELSE ? END", 4),
            ("SELECT a BETWEEN ? AND ? OR NOT ? OR a ILIKE ?", 4),
            ("SELECT DATE ?, INTERVAL ?, a AT TIME ZONE ?", 3),
            ("DELETE FROM t WHERE a = ? RETURNING ?; SELECT ?", 3),
        ] {
            assert_eq!(names(sql, Engine::Postgres).unwrap().len(), count, "{sql}");
        }
    }

    #[test]
    fn preserves_text_numbers_and_nulls_without_treating_values_as_sql() {
        let template = "SELECT :text, :text, :number, :missing";
        let text = "O'Brien \\ Việt";
        let number = "9007199254740993";
        let values = || {
            BTreeMap::from([
                ("text".into(), ParameterValue::Text { value: text.into() }),
                (
                    "number".into(),
                    ParameterValue::Auto {
                        value: number.into(),
                    },
                ),
                ("missing".into(), ParameterValue::Null),
            ])
        };
        let (sqlite, _) = bind(Engine::Sqlite, template.into(), Some(values())).unwrap();
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.query_row(&sqlite, [], |row| {
            assert_eq!(row.get::<_, String>(0)?, text);
            assert_eq!(row.get::<_, String>(1)?, text);
            assert_eq!(row.get::<_, i64>(2)?.to_string(), number);
            assert_eq!(row.get::<_, Option<String>>(3)?, None);
            Ok(())
        })
        .unwrap();
        let (postgres, _) = bind(Engine::Postgres, template.into(), Some(values())).unwrap();
        assert!(postgres.contains(r"E'O''Brien \134 Việt'"));
        let (mysql, _) = bind(Engine::Mysql, template.into(), Some(values())).unwrap();
        assert!(mysql.contains("CONVERT(X'4F27427269656E205C205669E1BB8774' USING utf8mb4)"));
    }

    #[test]
    fn validates_numeric_values_and_maps_errors_to_the_template() {
        let (sql, offsets) = bind(
            Engine::Postgres,
            "SELECT ':x😺', :id, broken".into(),
            Some(BTreeMap::from([(
                "id".into(),
                ParameterValue::Auto {
                    value: "007".into(),
                },
            )])),
        )
        .unwrap();
        assert!(sql.contains("'007'"));
        assert_eq!(
            literal(
                Engine::Postgres,
                &ParameterValue::Auto {
                    value: "-42".into()
                }
            )
            .unwrap(),
            "(-42)"
        );
        assert_eq!(
            offsets.original(sql.split_once("broken").unwrap().0.encode_utf16().count() as u32),
            20
        );
        assert!(bind(Engine::Sqlite, "SELECT :id".into(), Some(BTreeMap::new())).is_err());
        assert!(
            literal(
                Engine::Sqlite,
                &ParameterValue::Number {
                    value: "12 foo".into()
                }
            )
            .is_err()
        );
    }

    #[test]
    fn check_the_expanded_sql_for_production_and_read_only_mode() {
        use crate::console_safety::{Risk, require_read_only, risks};

        for engine in [Engine::Postgres, Engine::Mysql, Engine::Sqlite] {
            let values = || {
                BTreeMap::from([(
                    "filter".into(),
                    ParameterValue::Text {
                        value: "Customer's \\ name".into(),
                    },
                )])
            };
            let (select, _) = bind(engine, "SELECT :filter".into(), Some(values())).unwrap();
            assert!(risks(engine, &select).is_empty());
            assert!(require_read_only(engine, &select).is_ok());
            let (update, _) = bind(
                engine,
                "UPDATE orders SET customer = :filter".into(),
                Some(values()),
            )
            .unwrap();
            assert_eq!(risks(engine, &update), [Risk::UpdateWithoutWhere]);
            let (filtered_delete, _) = bind(
                engine,
                "DELETE FROM orders WHERE customer = :filter".into(),
                Some(values()),
            )
            .unwrap();
            assert!(risks(engine, &filtered_delete).is_empty());
            assert!(require_read_only(engine, &filtered_delete).is_err());
        }
    }
}
