use crate::{driver::identifier, error::AppError, profiles::Engine, schema_tools::RelationShape};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum TemplateKind {
    Select,
    Insert,
    Update,
    Delete,
    Create,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TemplateColumn {
    pub name: String,
    pub data_type: String,
    pub writable: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TemplateKey {
    pub column: String,
    pub parameter: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SqlTemplate {
    pub sql: String,
    pub columns: Vec<TemplateColumn>,
    pub keys: Vec<TemplateKey>,
    pub reconstructed: bool,
}

fn error(code: &'static str, message: &str) -> AppError {
    AppError::new(code, message, false)
}

fn numeric_key(data_type: &str) -> bool {
    let normalized = data_type.to_ascii_lowercase();
    matches!(
        normalized.split([' ', '(']).next().unwrap_or_default(),
        "tinyint"
            | "smallint"
            | "mediumint"
            | "int"
            | "integer"
            | "bigint"
            | "float"
            | "double"
            | "real"
            | "numeric"
            | "decimal"
            | "int2"
            | "int4"
            | "int8"
    )
}

pub(crate) fn generate_sql(
    engine: Engine,
    relation: &RelationShape,
    kind: TemplateKind,
    selected: Option<&[String]>,
) -> Result<SqlTemplate, AppError> {
    let quote = |name: &str| identifier(engine, name);
    let schema = relation.object.schema.as_deref().ok_or_else(|| {
        error(
            "template_table",
            "Choose a table from the database explorer.",
        )
    })?;
    let table = format!("{}.{}", quote(schema), quote(&relation.object.name));
    let columns: Vec<_> = relation
        .columns
        .iter()
        .map(|column| {
            let special = column.special.as_deref().unwrap_or("").to_ascii_lowercase();
            let generated = match engine {
                Engine::Postgres => {
                    special.contains("generated=") || special.contains("identity=a")
                }
                Engine::Mysql => {
                    special.contains("virtual generated")
                        || special.contains("stored generated")
                        || special.contains("auto_increment")
                }
                Engine::Sqlite => special.starts_with("generated") || special.contains("hidden"),
            };
            TemplateColumn {
                name: column.name.clone(),
                data_type: column.data_type.clone(),
                writable: !generated,
            }
        })
        .collect();
    let keys: Vec<_> = relation
        .primary_key
        .iter()
        .enumerate()
        .map(|(index, column)| {
            let kind = if engine != Engine::Sqlite
                && relation
                    .columns
                    .iter()
                    .any(|field| field.name == *column && numeric_key(&field.data_type))
            {
                "num"
            } else {
                "text"
            };
            TemplateKey {
                column: column.clone(),
                parameter: format!("rq_key_{kind}_{}", index + 1),
            }
        })
        .collect();
    if matches!(kind, TemplateKind::Update | TemplateKind::Delete)
        && (keys.is_empty()
            || keys
                .iter()
                .any(|key| !columns.iter().any(|column| column.name == key.column)))
    {
        return Err(error(
            "missing_key",
            "This template requires every primary key column.",
        ));
    }
    let relations = relation.definitions.get("Relation properties");
    if matches!(
        kind,
        TemplateKind::Insert | TemplateKind::Update | TemplateKind::Delete
    ) && (relation.object.kind != crate::catalog::ObjectKind::Table
        || engine == Engine::Postgres
            && relations.is_some_and(|properties| properties.starts_with("f ·")))
    {
        return Err(error(
            "template_table",
            "This object has no supported writable table definition.",
        ));
    }
    let fields: Vec<_> = columns
        .iter()
        .enumerate()
        .filter(|(_, column)| {
            selected.is_none_or(|names| names.contains(&column.name))
                && (!matches!(kind, TemplateKind::Insert | TemplateKind::Update) || column.writable)
        })
        .collect();
    if matches!(
        kind,
        TemplateKind::Select | TemplateKind::Insert | TemplateKind::Update
    ) && fields.is_empty()
    {
        return Err(error(
            "template_columns",
            "Choose at least one eligible column.",
        ));
    }
    if selected.is_some_and(|names| {
        names
            .iter()
            .any(|name| !fields.iter().any(|(_, column)| column.name == *name))
    }) {
        return Err(error(
            "template_columns",
            "A selected column is not available for this template.",
        ));
    }
    let names = || {
        fields
            .iter()
            .map(|(_, column)| quote(&column.name))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let predicate = || {
        keys.iter()
            .map(|key| {
                let name = quote(&key.column);
                // Binary equality cannot match a differently spelled SQLite key even
                // when a column and its primary-key index use different collations.
                let collation = if engine == Engine::Sqlite {
                    " COLLATE BINARY"
                } else {
                    ""
                };
                format!("{name}{collation} = :{}", key.parameter)
            })
            .collect::<Vec<_>>()
            .join(" AND ")
    };
    let only = if engine == Engine::Postgres
        && !relations.is_some_and(|properties| properties.starts_with("p ·"))
    {
        "ONLY "
    } else {
        ""
    };
    let sql = match kind {
        TemplateKind::Select => format!("SELECT {}\nFROM {table};", names()),
        TemplateKind::Insert => {
            let params = fields
                .iter()
                .map(|(index, _)| format!(":set_{}", index + 1))
                .collect::<Vec<_>>()
                .join(", ");
            format!("INSERT INTO {table} ({})\nVALUES ({params});", names())
        }
        TemplateKind::Update => {
            let set = fields
                .iter()
                .map(|(index, column)| format!("{} = :set_{}", quote(&column.name), index + 1))
                .collect::<Vec<_>>()
                .join(", ");
            format!("UPDATE {only}{table}\nSET {set}\nWHERE {};", predicate())
        }
        TemplateKind::Delete => format!("DELETE FROM {only}{table}\nWHERE {};", predicate()),
        TemplateKind::Create => String::new(),
    };
    Ok(SqlTemplate {
        sql,
        columns,
        keys,
        reconstructed: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        catalog::{ObjectKind, ObjectRef},
        schema_tools::ColumnShape,
    };

    #[test]
    fn g03_sqlite_delete_uses_exact_key_text() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch("CREATE TABLE t (id TEXT COLLATE NOCASE, payload TEXT, PRIMARY KEY(id COLLATE BINARY)) WITHOUT ROWID;
            INSERT INTO t VALUES ('A', 'one'), ('a', 'two');").unwrap();
        let relation = RelationShape {
            object: ObjectRef {
                connection_id: "test".into(),
                database: "t.db".into(),
                schema: Some("main".into()),
                name: "t".into(),
                kind: ObjectKind::Table,
                relation: None,
                data_type: None,
            },
            columns: vec![ColumnShape {
                name: "id".into(),
                data_type: "TEXT".into(),
                nullable: false,
                default_value: None,
                special: None,
                collation: None,
            }],
            primary_key: vec!["id".into()],
            foreign_keys: vec![],
            definitions: Default::default(),
            plain_table: false,
        };
        let template = generate_sql(Engine::Sqlite, &relation, TemplateKind::Delete, None).unwrap();
        assert_eq!(
            db.execute(&template.sql, &[(":rq_key_text_1", &"A")])
                .unwrap(),
            1
        );
        assert_eq!(
            db.query_row("SELECT id FROM t", [], |row| row.get::<_, String>(0))
                .unwrap(),
            "a"
        );
    }

    #[test]
    fn g03_generate_sql_uses_every_key_and_omits_generated_fields() {
        let column = |name: &str, special: Option<&str>| ColumnShape {
            name: name.into(),
            data_type: "integer".into(),
            nullable: false,
            default_value: None,
            special: special.map(str::to_string),
            collation: None,
        };
        let mut relation = RelationShape {
            object: ObjectRef {
                connection_id: "test".into(),
                database: "db".into(),
                schema: Some("schema".into()),
                name: "order".into(),
                kind: ObjectKind::Table,
                relation: None,
                data_type: None,
            },
            columns: vec![
                column("id", None),
                column("tenant", None),
                column("virtual", Some("generated=s virtual generated")),
            ],
            primary_key: vec!["tenant".into(), "id".into()],
            foreign_keys: vec![],
            definitions: Default::default(),
            plain_table: true,
        };
        for engine in [Engine::Postgres, Engine::Mysql, Engine::Sqlite] {
            let sql = generate_sql(engine, &relation, TemplateKind::Update, None)
                .unwrap()
                .sql;
            let (collation, kind) = if engine == Engine::Sqlite {
                (" COLLATE BINARY", "text")
            } else {
                ("", "num")
            };
            assert!(sql.contains(&format!(
                "WHERE {}{collation} = :rq_key_{kind}_1 AND {}{collation} = :rq_key_{kind}_2",
                identifier(engine, "tenant"),
                identifier(engine, "id")
            )));
            assert!(sql.contains(":set_1"));
            assert!(!sql.contains("virtual"));
        }
        relation.primary_key.clear();
        assert!(
            matches!(generate_sql(Engine::Postgres, &relation, TemplateKind::Delete, None), Err(error) if error.code == "missing_key")
        );
    }
}
