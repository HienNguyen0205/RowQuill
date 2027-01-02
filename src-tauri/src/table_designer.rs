use crate::{
    catalog::{ObjectKind, ObjectRef},
    driver::identifier,
    error::AppError,
    index_advisor::IndexShape,
    profiles::Engine,
    schema_tools::{RelationShape, SchemaSnapshot, plain_type},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
};

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesignRequest {
    pub scope: ObjectRef,
    pub table: String,
    pub design: TableDesign,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "mode", rename_all = "camelCase")]
pub enum TableDesign {
    Create {
        columns: Vec<DesignColumn>,
        keys: Vec<DesignKey>,
    },
    Alter {
        edits: Vec<DesignEdit>,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesignColumn {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    pub default_value: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum KeyKind {
    Primary,
    Unique,
    Foreign,
    Index,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesignKey {
    pub kind: KeyKind,
    pub name: String,
    pub columns: Vec<String>,
    pub target_table: Option<String>,
    #[serde(default)]
    pub target_columns: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum DesignEdit {
    AddColumn { column: DesignColumn },
    RenameColumn { from: String, to: String },
    AlterColumn { column: DesignColumn },
    DropColumn { name: String },
    AddKey { key: DesignKey },
    DropKey { name: String, key_kind: KeyKind },
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesignChange {
    pub before: Option<String>,
    pub after: Option<String>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesignPreview {
    pub changes: Vec<DesignChange>,
    pub sql: Option<String>,
    pub warnings: Vec<&'static str>,
    pub manual: Vec<String>,
    pub catalog_generation: String,
}

fn invalid(message: impl Into<String>) -> AppError {
    AppError::new("table_design", message, false)
}

pub fn stale() -> AppError {
    AppError::new(
        "table_design_stale",
        "The schema changed. Reload the catalog and review the design again.",
        false,
    )
}

pub fn generation(snapshot: &SchemaSnapshot, indexes: &[IndexShape]) -> Result<String, AppError> {
    let mut hasher = DefaultHasher::new();
    serde_json::to_vec(&(snapshot, indexes))
        .map_err(|_| invalid("The catalog snapshot could not be read."))?
        .hash(&mut hasher);
    Ok(format!("{:016x}", hasher.finish()))
}

pub(crate) fn safe_name(engine: Engine, value: &str) -> bool {
    let size = if engine == Engine::Mysql {
        value.chars().count()
    } else {
        value.len()
    };
    !value.trim().is_empty()
        && size
            <= match engine {
                Engine::Postgres => 63,
                Engine::Mysql => 64,
                Engine::Sqlite => 255,
            }
        && !value.chars().any(char::is_control)
}

fn name_key(engine: Engine, value: &str) -> String {
    if engine == Engine::Postgres {
        value.to_owned()
    } else {
        value.to_ascii_lowercase()
    }
}

pub(crate) fn qualified(engine: Engine, schema: &str, name: &str) -> String {
    format!(
        "{}.{}",
        identifier(engine, schema),
        identifier(engine, name)
    )
}

pub(crate) fn index_sql(
    engine: Engine,
    schema: &str,
    table: &str,
    name: &str,
    columns: &[String],
) -> String {
    let (index, table) = if engine == Engine::Sqlite {
        (qualified(engine, schema, name), identifier(engine, table))
    } else {
        (identifier(engine, name), qualified(engine, schema, table))
    };
    format!(
        "CREATE INDEX {index} ON {table} ({});",
        column_list(engine, columns)
    )
}

fn column_list(engine: Engine, columns: &[String]) -> String {
    columns
        .iter()
        .map(|column| identifier(engine, column))
        .collect::<Vec<_>>()
        .join(", ")
}

fn default_sql(raw: &str) -> Result<String, AppError> {
    let raw = raw.trim();
    let literal = if let Some(body) = raw
        .strip_prefix('\'')
        .and_then(|text| text.strip_suffix('\''))
    {
        !body.contains(['\\', '\0']) && !body.replace("''", "").contains('\'')
    } else {
        raw.bytes()
            .all(|byte| byte.is_ascii_digit() || matches!(byte, b'-' | b'+' | b'.' | b'e' | b'E'))
            && raw.parse::<f64>().is_ok_and(f64::is_finite)
    };
    if literal
        || [
            "NULL",
            "TRUE",
            "FALSE",
            "CURRENT_DATE",
            "CURRENT_TIME",
            "CURRENT_TIMESTAMP",
        ]
        .iter()
        .any(|value| raw.eq_ignore_ascii_case(value))
    {
        Ok(raw.into())
    } else {
        Err(invalid(
            "Use a SQL literal or CURRENT_DATE, CURRENT_TIME, or CURRENT_TIMESTAMP as the default.",
        ))
    }
}

fn column_sql(engine: Engine, column: &DesignColumn) -> Result<String, AppError> {
    let data_type = column.data_type.trim();
    if !safe_name(engine, &column.name) {
        return Err(invalid("Enter a valid column name."));
    }
    if data_type.len() > 64
        || !(plain_type(data_type, engine)
            || (engine == Engine::Sqlite
                && ["INTEGER", "REAL", "TEXT", "BLOB", "NUMERIC"]
                    .iter()
                    .any(|kind| data_type.eq_ignore_ascii_case(kind))))
    {
        return Err(invalid(format!(
            "The type for {} is unavailable in the table designer.",
            column.name
        )));
    }
    let mut sql = format!("{} {data_type}", identifier(engine, &column.name));
    if !column.nullable {
        sql.push_str(" NOT NULL");
    }
    if let Some(default) = &column.default_value {
        let default = default_sql(default)?;
        if default.eq_ignore_ascii_case("NULL") && !column.nullable {
            return Err(invalid(format!(
                "{} is required and cannot default to NULL.",
                column.name
            )));
        }
        sql.push_str(" DEFAULT ");
        sql.push_str(&default);
    }
    Ok(sql)
}

fn relation_column(column: &crate::schema_tools::ColumnShape) -> DesignColumn {
    DesignColumn {
        name: column.name.clone(),
        data_type: column.data_type.clone(),
        nullable: column.nullable,
        default_value: column.default_value.clone(),
    }
}

fn describe(column: &DesignColumn) -> String {
    let mut result = format!("{} {}", column.name, column.data_type);
    if !column.nullable {
        result.push_str(" NOT NULL");
    }
    if let Some(default) = &column.default_value {
        result.push_str(&format!(" DEFAULT {default}"));
    }
    result
}

fn check_columns(
    engine: Engine,
    available: &BTreeMap<String, DesignColumn>,
    columns: &[String],
) -> Result<(), AppError> {
    if columns.is_empty() || columns.len() > 32 {
        return Err(invalid("A key must contain between 1 and 32 columns."));
    }
    let mut seen = BTreeSet::new();
    for name in columns {
        let name_key = name_key(engine, name);
        if !available.contains_key(&name_key) {
            return Err(invalid(format!("The key refers to missing column {name}.")));
        }
        if !seen.insert(name_key) {
            return Err(invalid(format!("The key repeats column {name}.")));
        }
    }
    Ok(())
}

fn key_sql(
    snapshot: &SchemaSnapshot,
    table: &str,
    columns: &BTreeMap<String, DesignColumn>,
    key: &DesignKey,
) -> Result<String, AppError> {
    let engine = snapshot.engine;
    if !safe_name(engine, &key.name) {
        return Err(invalid("Enter a valid key or index name."));
    }
    check_columns(engine, columns, &key.columns)?;
    let prefix = format!("CONSTRAINT {}", identifier(engine, &key.name));
    let listed = column_list(engine, &key.columns);
    Ok(match key.kind {
        KeyKind::Primary => format!("{prefix} PRIMARY KEY ({listed})"),
        KeyKind::Unique => format!("{prefix} UNIQUE ({listed})"),
        KeyKind::Index => index_sql(engine, &snapshot.scope.name, table, &key.name, &key.columns),
        KeyKind::Foreign => {
            let target = key
                .target_table
                .as_deref()
                .ok_or_else(|| invalid("Choose a referenced table."))?;
            let target_columns;
            let available = if name_key(engine, target) == name_key(engine, table) {
                columns
            } else {
                let relation = snapshot
                    .relations
                    .iter()
                    .find(|relation| {
                        relation.object.kind == ObjectKind::Table
                            && name_key(engine, &relation.object.name) == name_key(engine, target)
                    })
                    .ok_or_else(|| {
                        invalid(format!(
                            "Referenced table {target} is not present in the catalog."
                        ))
                    })?;
                target_columns = relation
                    .columns
                    .iter()
                    .map(|column| (name_key(engine, &column.name), relation_column(column)))
                    .collect();
                &target_columns
            };
            check_columns(engine, available, &key.target_columns)?;
            if key.columns.len() != key.target_columns.len() {
                return Err(invalid(
                    "A foreign key needs the same number of local and referenced columns.",
                ));
            }
            let target = if engine == Engine::Sqlite {
                identifier(engine, target)
            } else {
                qualified(engine, &snapshot.scope.name, target)
            };
            format!(
                "{prefix} FOREIGN KEY ({listed}) REFERENCES {target} ({})",
                column_list(engine, &key.target_columns)
            )
        }
    })
}

fn key_display(key: &DesignKey) -> String {
    format!("{:?} {} ({})", key.kind, key.name, key.columns.join(", "))
}

fn existing_name(relation: &RelationShape, name: &str, engine: Engine, prefix: &str) -> bool {
    relation.definitions.keys().any(|value| {
        value
            .strip_prefix(prefix)
            .is_some_and(|existing| name_key(engine, existing) == name_key(engine, name))
    })
}

fn check_index(
    snapshot: &SchemaSnapshot,
    indexes: &[IndexShape],
    key: &DesignKey,
    table: &str,
) -> Result<(), AppError> {
    if key.kind != KeyKind::Index {
        return Ok(());
    }
    let engine = snapshot.engine;
    let indexed = indexes.iter().any(|index| {
        name_key(engine, &index.name) == name_key(engine, &key.name)
            || (index.simple
                && index
                    .columns
                    .iter()
                    .map(|value| name_key(engine, value))
                    .eq(key.columns.iter().map(|value| name_key(engine, value))))
    });
    let name_taken = engine != Engine::Mysql
        && snapshot.relations.iter().any(|relation| {
            name_key(engine, &relation.object.name) == name_key(engine, &key.name)
                || (relation.object.name != table
                    && existing_name(relation, &key.name, engine, "Index · "))
        });
    if indexed || name_taken {
        return Err(invalid(
            "An index with this name or the same columns already exists.",
        ));
    }
    Ok(())
}

fn finish_preview(preview: &mut DesignPreview, statements: Vec<String>, engine: Engine) {
    if statements.is_empty() || !preview.manual.is_empty() {
        return;
    }
    preview
        .warnings
        .push("Schema changes can lock tables and may wait for other transactions.");
    if engine == Engine::Mysql {
        preview
            .warnings
            .push("MySQL DDL can commit implicitly and may be impossible to roll back.");
    }
    preview.sql = Some(statements.join("\n\n"));
}

fn create_diff(
    snapshot: &SchemaSnapshot,
    table: &str,
    columns: &[DesignColumn],
    keys: &[DesignKey],
    preview: &mut DesignPreview,
) -> Result<(), AppError> {
    let engine = snapshot.engine;
    if snapshot
        .relations
        .iter()
        .any(|relation| name_key(engine, &relation.object.name) == name_key(engine, table))
    {
        return Err(invalid("A relation with this name already exists."));
    }
    if columns.is_empty() || columns.len() > 200 || keys.len() > 100 {
        return Err(invalid(
            "Specify between 1 and 200 columns and at most 100 keys.",
        ));
    }

    let mut available = BTreeMap::new();
    let mut body = Vec::new();
    for column in columns {
        body.push(column_sql(engine, column)?);
        if available
            .insert(name_key(engine, &column.name), column.clone())
            .is_some()
        {
            return Err(invalid(format!("Column {} is duplicated.", column.name)));
        }
        preview.changes.push(DesignChange {
            before: None,
            after: Some(describe(column)),
        });
    }

    let mut names = BTreeSet::new();
    let mut index_columns = BTreeSet::new();
    let mut primary = false;
    let mut statements = Vec::new();
    for key in keys {
        let sql = key_sql(snapshot, table, &available, key)?;
        if !names.insert(name_key(engine, &key.name)) {
            return Err(invalid(format!("Key name {} is duplicated.", key.name)));
        }
        if key.kind == KeyKind::Primary && std::mem::replace(&mut primary, true) {
            return Err(invalid("A table can have one primary key."));
        }
        if key.kind == KeyKind::Index {
            check_index(snapshot, &[], key, table)?;
            if name_key(engine, &key.name) == name_key(engine, table) && engine != Engine::Mysql {
                return Err(invalid("Choose a different name for the table and index."));
            }
            if !index_columns.insert(
                key.columns
                    .iter()
                    .map(|value| name_key(engine, value))
                    .collect::<Vec<_>>(),
            ) {
                return Err(invalid(
                    "The design contains indexes with the same columns.",
                ));
            }
            statements.push(sql);
        } else {
            if key.kind == KeyKind::Primary
                && key
                    .columns
                    .iter()
                    .any(|name| available[&name_key(engine, name)].nullable)
            {
                return Err(invalid("Set primary key columns to required."));
            }
            body.push(sql);
        }
        preview.changes.push(DesignChange {
            before: None,
            after: Some(key_display(key)),
        });
    }

    statements.insert(
        0,
        format!(
            "CREATE TABLE {} (\n    {}\n);",
            qualified(engine, &snapshot.scope.name, table),
            body.join(",\n    ")
        ),
    );
    finish_preview(preview, statements, engine);
    Ok(())
}

fn drop_key_sql(
    snapshot: &SchemaSnapshot,
    relation: &RelationShape,
    indexes: &[IndexShape],
    removed: &BTreeSet<String>,
    kind: KeyKind,
    name: &str,
    table: &str,
) -> Result<Option<String>, AppError> {
    let engine = snapshot.engine;
    if !safe_name(engine, name) || removed.contains(&name_key(engine, name)) {
        return Err(invalid("Choose an existing key or index."));
    }
    let label = identifier(engine, name);
    let exists = match kind {
        KeyKind::Primary => !relation.primary_key.is_empty() && name == "PRIMARY",
        KeyKind::Foreign => relation
            .foreign_keys
            .iter()
            .any(|key| name_key(engine, &key.name) == name_key(engine, name)),
        KeyKind::Unique => {
            engine != Engine::Sqlite
                && indexes.iter().any(|i| {
                    i.unique && !i.primary && name_key(engine, &i.name) == name_key(engine, name)
                })
        }
        KeyKind::Index => indexes.iter().any(|index| {
            !index.constraint && name_key(engine, &index.name) == name_key(engine, name)
        }),
    };
    if !exists {
        return Err(invalid(format!("Key or index {name} was not found.")));
    }
    Ok(match (engine, kind) {
        (Engine::Sqlite | Engine::Postgres, KeyKind::Index) => Some(format!(
            "DROP INDEX {};",
            qualified(engine, &snapshot.scope.name, name)
        )),
        (Engine::Postgres, KeyKind::Foreign) => {
            Some(format!("ALTER TABLE {table} DROP CONSTRAINT {label};"))
        }
        (Engine::Postgres, KeyKind::Unique)
            if existing_name(relation, name, engine, "Constraint · ") =>
        {
            Some(format!("ALTER TABLE {table} DROP CONSTRAINT {label};"))
        }
        (Engine::Mysql, KeyKind::Primary) => Some(format!("ALTER TABLE {table} DROP PRIMARY KEY;")),
        (Engine::Mysql, KeyKind::Foreign) => {
            Some(format!("ALTER TABLE {table} DROP FOREIGN KEY {label};"))
        }
        (Engine::Mysql, KeyKind::Unique | KeyKind::Index) => {
            Some(format!("DROP INDEX {label} ON {table};"))
        }
        _ => None,
    })
}

pub fn design_diff(
    snapshot: &SchemaSnapshot,
    before: &RelationShape,
    edits: &[DesignEdit],
    indexes: &[IndexShape],
    preview: &mut DesignPreview,
) -> Result<(), AppError> {
    if !before.plain_table || before.object.kind != ObjectKind::Table {
        preview
            .manual
            .push("This relation has table properties the designer cannot preserve.".into());
        return Ok(());
    }
    if edits.len() > 100 {
        return Err(invalid("Use at most 100 edits in one design."));
    }
    let engine = snapshot.engine;
    let relation = &before.object.name;
    let table = qualified(engine, &snapshot.scope.name, relation);
    let mut available: BTreeMap<_, _> = before
        .columns
        .iter()
        .map(|column| (name_key(engine, &column.name), relation_column(column)))
        .collect();
    let mut special: BTreeSet<_> = before
        .columns
        .iter()
        .filter(|column| column.special.is_some() || column.collation.is_some())
        .map(|column| name_key(engine, &column.name))
        .collect();
    let mut primary = !before.primary_key.is_empty();
    let mut new_keys = BTreeSet::new();
    let mut new_indexes = BTreeSet::new();
    let mut removed_keys = BTreeSet::new();
    let mut statements = Vec::new();

    // Remove dependent keys before altering columns and add new keys against the final column names.
    let ordered =
        edits
            .iter()
            .filter(|edit| matches!(edit, DesignEdit::DropKey { .. }))
            .chain(edits.iter().filter(|edit| {
                !matches!(edit, DesignEdit::DropKey { .. } | DesignEdit::AddKey { .. })
            }))
            .chain(
                edits
                    .iter()
                    .filter(|edit| matches!(edit, DesignEdit::AddKey { .. })),
            );
    for edit in ordered {
        let (old, new) = match edit {
            DesignEdit::AddColumn { column } => {
                let key = name_key(engine, &column.name);
                if available.contains_key(&key) {
                    return Err(invalid(format!("Column {} already exists.", column.name)));
                }
                let sql = column_sql(engine, column)?;
                if engine == Engine::Sqlite
                    && ((!column.nullable && column.default_value.is_none())
                        || column.default_value.as_ref().is_some_and(|default| {
                            default.trim().to_ascii_uppercase().starts_with("CURRENT_")
                        }))
                {
                    preview.manual.push(format!(
                        "Adding column {} with these options requires a SQLite table rebuild.",
                        column.name
                    ));
                } else {
                    statements.push(format!("ALTER TABLE {table} ADD COLUMN {sql};"));
                    if !column.nullable {
                        preview
                            .warnings
                            .push("Existing rows must satisfy the new required column.");
                    }
                }
                available.insert(key, column.clone());
                (None, Some(describe(column)))
            }
            DesignEdit::RenameColumn { from, to } => {
                let old_key = name_key(engine, from);
                let new_key = name_key(engine, to);
                if !safe_name(engine, to) || available.contains_key(&new_key) {
                    return Err(invalid(format!(
                        "Column name {to} is invalid or already in use."
                    )));
                }
                let mut column = available
                    .remove(&old_key)
                    .ok_or_else(|| invalid(format!("Column {from} was not found.")))?;
                let old = describe(&column);
                statements.push(format!(
                    "ALTER TABLE {table} RENAME COLUMN {} TO {};",
                    identifier(engine, &column.name),
                    identifier(engine, to)
                ));
                column.name.clone_from(to);
                let new = describe(&column);
                available.insert(new_key.clone(), column);
                if special.remove(&old_key) {
                    special.insert(new_key);
                }
                (Some(old), Some(new))
            }
            DesignEdit::AlterColumn { column } => {
                let key = name_key(engine, &column.name);
                let old = available
                    .get(&key)
                    .ok_or_else(|| invalid(format!("Column {} was not found.", column.name)))?;
                let name = identifier(engine, &old.name);
                let type_changed = !old.data_type.eq_ignore_ascii_case(&column.data_type);
                let default_changed = old.default_value != column.default_value;
                let null_changed = old.nullable != column.nullable;
                if !type_changed && !default_changed && !null_changed {
                    continue;
                }
                if type_changed {
                    preview
                        .warnings
                        .push("Changing a column type can reject or lose existing values.");
                }
                match engine {
                    Engine::Sqlite => preview.manual.push(format!(
                        "Changing column {} requires a SQLite table rebuild.",
                        column.name
                    )),
                    _ if special.contains(&key) => preview.manual.push(format!(
                        "Column {} has attributes that require manual review.",
                        column.name
                    )),
                    Engine::Mysql if type_changed || null_changed => {
                        if !default_changed && old.default_value.is_some() {
                            preview.manual.push(format!(
                                "Changing column {} requires review of its existing MySQL default.",
                                column.name
                            ));
                        } else {
                            let definition = column_sql(engine, column)?;
                            statements
                                .push(format!("ALTER TABLE {table} MODIFY COLUMN {definition};"));
                        }
                    }
                    Engine::Mysql => {
                        let action = match &column.default_value {
                            Some(value) => format!("SET DEFAULT {}", default_sql(value)?),
                            None => "DROP DEFAULT".to_owned(),
                        };
                        statements
                            .push(format!("ALTER TABLE {table} ALTER COLUMN {name} {action};"));
                    }
                    Engine::Postgres => {
                        if type_changed {
                            column_sql(
                                engine,
                                &DesignColumn {
                                    default_value: None,
                                    ..column.clone()
                                },
                            )?;
                            statements.push(format!(
                                "ALTER TABLE {table} ALTER COLUMN {name} TYPE {};",
                                column.data_type.trim()
                            ));
                        }
                        if null_changed {
                            let action = if column.nullable { "DROP" } else { "SET" };
                            statements.push(format!(
                                "ALTER TABLE {table} ALTER COLUMN {name} {action} NOT NULL;"
                            ));
                        }
                        if default_changed {
                            let action = match &column.default_value {
                                Some(value) => format!("SET DEFAULT {}", default_sql(value)?),
                                None => "DROP DEFAULT".to_owned(),
                            };
                            statements
                                .push(format!("ALTER TABLE {table} ALTER COLUMN {name} {action};"));
                        }
                    }
                }
                let old = describe(old);
                available.insert(key, column.clone());
                (Some(old), Some(describe(column)))
            }
            DesignEdit::DropColumn { name } => {
                let key = name_key(engine, name);
                let old = available
                    .remove(&key)
                    .ok_or_else(|| invalid(format!("Column {name} was not found.")))?;
                if available.is_empty() {
                    return Err(invalid("Keep at least one column in the table."));
                }
                preview
                    .warnings
                    .push("Dropping a column permanently removes its stored values.");
                let has_dependencies = !before.primary_key.is_empty()
                    || !before.foreign_keys.is_empty()
                    || before.definitions.keys().any(|definition| {
                        definition.starts_with("Index · ")
                            || definition.starts_with("Constraint · ")
                            || definition.starts_with("Trigger · ")
                    })
                    || indexes
                        .iter()
                        .any(|index| !removed_keys.contains(&name_key(engine, &index.name)));
                match engine {
                    Engine::Sqlite => preview.manual.push(format!(
                        "Review SQLite table rebuild or DROP COLUMN requirements for {name}."
                    )),
                    _ if has_dependencies => preview.manual.push(format!(
                        "Dropping {name} requires review of keys, indexes, or triggers."
                    )),
                    _ => statements.push(format!(
                        "ALTER TABLE {table} DROP COLUMN {};",
                        identifier(engine, &old.name)
                    )),
                }
                (Some(describe(&old)), None)
            }
            DesignEdit::AddKey { key } => {
                let sql = key_sql(snapshot, relation, &available, key)?;
                let name = name_key(engine, &key.name);
                let exists = !removed_keys.contains(&name)
                    && (existing_name(before, &key.name, engine, "Constraint · ")
                        || before
                            .foreign_keys
                            .iter()
                            .any(|existing| name_key(engine, &existing.name) == name));
                if exists || !new_keys.insert(name) {
                    return Err(invalid(format!("Key name {} is already in use.", key.name)));
                }
                if key.kind == KeyKind::Primary {
                    if std::mem::replace(&mut primary, true) {
                        return Err(invalid("A table can have one primary key."));
                    }
                    if key
                        .columns
                        .iter()
                        .any(|name| available[&name_key(engine, name)].nullable)
                    {
                        return Err(invalid("Set primary key columns to required."));
                    }
                }
                if key.kind == KeyKind::Index {
                    check_index(snapshot, indexes, key, relation)?;
                    if !new_indexes.insert(
                        key.columns
                            .iter()
                            .map(|value| name_key(engine, value))
                            .collect::<Vec<_>>(),
                    ) {
                        return Err(invalid(
                            "The design contains indexes with the same columns.",
                        ));
                    }
                    statements.push(sql);
                } else if engine == Engine::Sqlite {
                    preview.manual.push(format!(
                        "Adding key {} requires a SQLite table rebuild.",
                        key.name
                    ));
                } else {
                    statements.push(format!("ALTER TABLE {table} ADD {sql};"));
                }
                (None, Some(key_display(key)))
            }
            DesignEdit::DropKey { name, key_kind } => {
                match drop_key_sql(
                    snapshot,
                    before,
                    indexes,
                    &removed_keys,
                    *key_kind,
                    name,
                    &table,
                )? {
                    Some(sql) => statements.push(sql),
                    None => preview.manual.push(format!(
                        "Removing key {name} requires manual review of the table declaration."
                    )),
                }
                removed_keys.insert(name_key(engine, name));
                if *key_kind == KeyKind::Primary {
                    primary = false;
                }
                (Some(format!("{key_kind:?} {name}")), None)
            }
        };
        preview.changes.push(DesignChange {
            before: old,
            after: new,
        });
    }

    preview.warnings.sort_unstable();
    preview.warnings.dedup();
    finish_preview(preview, statements, engine);
    Ok(())
}

pub fn preview(
    request: &DesignRequest,
    snapshot: &SchemaSnapshot,
    indexes: &[IndexShape],
) -> Result<DesignPreview, AppError> {
    let mut preview = DesignPreview {
        catalog_generation: generation(snapshot, indexes)?,
        ..DesignPreview::default()
    };
    if snapshot.scope != request.scope || !safe_name(snapshot.engine, &request.table) {
        return Err(invalid("Choose a valid target schema and table name."));
    }
    match &request.design {
        TableDesign::Create { columns, keys } => {
            create_diff(snapshot, &request.table, columns, keys, &mut preview)?
        }
        TableDesign::Alter { edits } => {
            let before = snapshot
                .relations
                .iter()
                .find(|relation| relation.object.name == request.table)
                .ok_or_else(|| invalid("The selected table is no longer in the schema."))?;
            design_diff(snapshot, before, edits, indexes, &mut preview)?;
        }
    }
    Ok(preview)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema_tools::ColumnShape;

    fn fixture(engine: Engine) -> SchemaSnapshot {
        let schema = if engine == Engine::Sqlite {
            "main"
        } else {
            "sales"
        };
        let scope = ObjectRef {
            connection_id: "fixture".into(),
            database: "fixture".into(),
            schema: Some(schema.into()),
            kind: ObjectKind::Schema,
            name: schema.into(),
            relation: None,
            data_type: None,
        };
        let relation = RelationShape {
            object: ObjectRef {
                kind: ObjectKind::Table,
                name: "clients".into(),
                ..scope.clone()
            },
            columns: vec![ColumnShape {
                name: "customer_id".into(),
                data_type: "INTEGER".into(),
                nullable: false,
                default_value: None,
                special: None,
                collation: None,
            }],
            primary_key: vec![],
            foreign_keys: vec![],
            definitions: BTreeMap::new(),
            plain_table: true,
        };
        SchemaSnapshot {
            scope,
            engine,
            relations: vec![relation],
        }
    }

    fn alter(snapshot: &SchemaSnapshot, edits: Vec<DesignEdit>) -> DesignRequest {
        DesignRequest {
            table: "clients".into(),
            scope: snapshot.scope.clone(),
            design: TableDesign::Alter { edits },
        }
    }

    #[test]
    fn m03_design_diff_rename_sqlite_keeps_rows_and_catalog_changes() {
        let mut snapshot = fixture(Engine::Sqlite);
        let request = alter(
            &snapshot,
            vec![DesignEdit::RenameColumn {
                from: "customer_id".into(),
                to: "customerref".into(),
            }],
        );
        let preview = preview(&request, &snapshot, &[]).unwrap();
        let sql = preview.sql.as_deref().unwrap();
        assert!(sql.contains("RENAME COLUMN"));
        assert!(!sql.contains("DROP") && !sql.contains("ADD"));
        assert!(preview.manual.is_empty());

        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE clients(customer_id INTEGER NOT NULL); INSERT INTO clients VALUES(91);",
        )
        .unwrap();
        db.execute_batch(sql).unwrap();
        let column: String = db
            .query_row("SELECT name FROM pragma_table_info('clients')", [], |row| {
                row.get(0)
            })
            .unwrap();
        let value: i64 = db
            .query_row("SELECT customerref FROM clients", [], |row| row.get(0))
            .unwrap();
        assert_eq!(column, "customerref");
        assert_eq!(value, 91);

        snapshot.relations[0].columns[0].name = column;
        assert_ne!(
            generation(&snapshot, &[]).unwrap(),
            preview.catalog_generation
        );
    }

    #[test]
    fn m03_design_diff_rejects_missing_key_columns_and_duplicate_indexes() {
        let snapshot = fixture(Engine::Postgres);
        let key = |column: &str| DesignEdit::AddKey {
            key: DesignKey {
                kind: KeyKind::Index,
                name: "new_idx".into(),
                columns: vec![column.into()],
                target_table: None,
                target_columns: vec![],
            },
        };
        let error = preview(&alter(&snapshot, vec![key("missing")]), &snapshot, &[]).unwrap_err();
        assert!(error.message.contains("missing column missing"));
        let duplicate = IndexShape {
            name: "old_idx".into(),
            columns: vec!["customer_id".into()],
            unique: false,
            primary: false,
            constraint: false,
            simple: true,
        };
        let error = preview(
            &alter(&snapshot, vec![key("customer_id")]),
            &snapshot,
            &[duplicate],
        )
        .unwrap_err();
        assert!(error.message.contains("already exists"));
    }

    #[test]
    fn m03_design_diff_needs_complete_sql_and_warns_about_mysql_commit() {
        let rename = || DesignEdit::RenameColumn {
            from: "customer_id".into(),
            to: "renamed".into(),
        };
        let snapshot = fixture(Engine::Sqlite);
        let request = alter(
            &snapshot,
            vec![
                rename(),
                DesignEdit::AlterColumn {
                    column: DesignColumn {
                        name: "renamed".into(),
                        data_type: "TEXT".into(),
                        nullable: false,
                        default_value: None,
                    },
                },
            ],
        );
        let result = preview(&request, &snapshot, &[]).unwrap();
        assert!(result.sql.is_none());
        assert!(result.manual[0].contains("rebuild"));

        let snapshot = fixture(Engine::Mysql);
        let result = preview(&alter(&snapshot, vec![rename()]), &snapshot, &[]).unwrap();
        assert!(
            result
                .warnings
                .iter()
                .any(|warning| warning.contains("implicitly"))
        );
        assert_eq!(
            result.sql.as_deref(),
            Some("ALTER TABLE `sales`.`clients` RENAME COLUMN `customer_id` TO `renamed`;")
        );
    }

    #[test]
    fn m03_design_diff_create_compound_key_and_index_round_trip() {
        let snapshot = fixture(Engine::Sqlite);
        let columns: Vec<_> = ["customer_id", "created_at"]
            .into_iter()
            .map(|name| DesignColumn {
                name: name.into(),
                data_type: "INTEGER".into(),
                nullable: false,
                default_value: Some("0".into()),
            })
            .collect();
        let keys = vec![
            DesignKey {
                kind: KeyKind::Primary,
                name: "pk".into(),
                columns: vec!["customer_id".into(), "created_at".into()],
                target_table: None,
                target_columns: vec![],
            },
            DesignKey {
                kind: KeyKind::Index,
                name: "by_date".into(),
                columns: vec!["created_at".into()],
                target_table: None,
                target_columns: vec![],
            },
        ];
        let request = DesignRequest {
            scope: snapshot.scope.clone(),
            table: "client events".into(),
            design: TableDesign::Create { columns, keys },
        };
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(
            preview(&request, &snapshot, &[])
                .unwrap()
                .sql
                .as_deref()
                .unwrap(),
        )
        .unwrap();
        let pk: i64 = db.query_row("SELECT COUNT(*) FROM pragma_table_info('client events') WHERE pk>0 AND dflt_value='0'", [], |row| row.get(0)).unwrap();
        let index: String = db
            .query_row("SELECT name FROM pragma_index_info('by_date')", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!((pk, index.as_str()), (2, "created_at"));
    }
}
