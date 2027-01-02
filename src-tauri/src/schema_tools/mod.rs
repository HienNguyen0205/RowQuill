mod reader;

use crate::{
    catalog::{ObjectKind, ObjectRef},
    driver::identifier,
    error::AppError,
    profiles::Engine,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub use reader::load;
pub(crate) use reader::{mysql_foreign_keys, read_catalog, read_indexes, sqlite_foreign_keys};

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnShape {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    pub default_value: Option<String>,
    pub special: Option<String>,
    pub collation: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForeignKeyShape {
    pub name: String,
    pub columns: Vec<String>,
    pub target: ObjectRef,
    pub target_columns: Vec<String>,
    pub rules: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RelationShape {
    pub object: ObjectRef,
    pub columns: Vec<ColumnShape>,
    pub primary_key: Vec<String>,
    pub foreign_keys: Vec<ForeignKeyShape>,
    pub definitions: BTreeMap<String, String>,
    pub plain_table: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaSnapshot {
    pub scope: ObjectRef,
    pub engine: Engine,
    pub relations: Vec<RelationShape>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaPair {
    pub source: ObjectRef,
    pub target: ObjectRef,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaDiff {
    pub changes: Vec<SchemaChange>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SchemaChange {
    pub object: String,
    pub item: String,
    pub kind: &'static str,
    pub before: Option<String>,
    pub after: Option<String>,
    pub sql: Option<String>,
}

fn change(
    object: &str,
    item: &str,
    before: Option<String>,
    after: Option<String>,
    sql: Option<String>,
) -> SchemaChange {
    let kind = match (&before, &after) {
        (None, _) => "added",
        (_, None) => "removed",
        _ => "changed",
    };
    SchemaChange {
        object: object.into(),
        item: item.into(),
        kind,
        before,
        after,
        sql,
    }
}

pub fn compare(source: &SchemaSnapshot, target: &SchemaSnapshot) -> Result<SchemaDiff, AppError> {
    if source.scope.kind != ObjectKind::Schema || target.scope.kind != ObjectKind::Schema {
        return Err(AppError::new(
            "schema_scope",
            "Choose a source and a destination schema.",
            false,
        ));
    }
    let source_relations: BTreeMap<_, _> = source
        .relations
        .iter()
        .map(|relation| (relation.object.name.as_str(), relation))
        .collect();
    let target_relations: BTreeMap<_, _> = target
        .relations
        .iter()
        .map(|relation| (relation.object.name.as_str(), relation))
        .collect();
    let names: BTreeSet<_> = source_relations
        .keys()
        .chain(target_relations.keys())
        .copied()
        .collect();
    let can_generate = source.engine == target.engine && source.engine != Engine::Sqlite;
    let mut changes = Vec::new();
    for name in names {
        let qualified = format!(
            "{}.{}",
            identifier(target.engine, &target.scope.name),
            identifier(target.engine, name)
        );
        match (source_relations.get(name), target_relations.get(name)) {
            (Some(new), None) => {
                let sql = can_generate
                    .then(|| create_table(new, target.engine, &qualified))
                    .flatten();
                changes.push(change(
                    name,
                    "Relation",
                    None,
                    Some(describe_relation(new)),
                    sql,
                ));
            }
            (None, Some(old)) => changes.push(change(
                name,
                "Relation",
                Some(describe_relation(old)),
                None,
                None,
            )),
            (Some(new), Some(old)) if new.object.kind != old.object.kind => {
                changes.push(change(
                    name,
                    "Relation",
                    Some(describe_relation(old)),
                    Some(describe_relation(new)),
                    None,
                ));
            }
            (Some(new), Some(old)) => {
                let migration = (can_generate
                    && new.plain_table
                    && old.plain_table
                    && new.object.kind == ObjectKind::Table)
                    .then_some((target.engine, qualified.as_str()));
                compare_relation(new, old, source, target, migration, &mut changes);
            }
            _ => (),
        }
    }
    Ok(SchemaDiff { changes })
}

fn describe_relation(relation: &RelationShape) -> String {
    if relation.object.kind == ObjectKind::View {
        relation
            .definitions
            .get("View definition")
            .cloned()
            .unwrap_or_else(|| "View".into())
    } else if let Some(sql) = relation.definitions.get("Table declaration") {
        sql.clone()
    } else {
        let body = relation
            .columns
            .iter()
            .map(|column| format!("{} {}", column.name, describe_column(column)))
            .collect::<Vec<_>>()
            .join("\n");
        let keys = keys_text(&relation.primary_key)
            .map_or(String::new(), |keys| format!("\nPrimary key · {keys}"));
        let foreign_keys = relation
            .foreign_keys
            .iter()
            .map(|key| {
                format!(
                    "\nForeign key · {} {}",
                    key.name,
                    describe_key(key, relation.object.schema.as_deref().unwrap_or_default())
                )
            })
            .collect::<String>();
        let definitions = relation
            .definitions
            .iter()
            .map(|(name, definition)| format!("\n{name} · {definition}"))
            .collect::<String>();
        format!("Table\n{body}{keys}{foreign_keys}{definitions}")
    }
}

fn describe_column(column: &ColumnShape) -> String {
    let mut parts = vec![column.data_type.clone()];
    if !column.nullable {
        parts.push("NOT NULL".into());
    }
    if let Some(default) = &column.default_value {
        parts.push(format!("DEFAULT {default}"));
    }
    if let Some(special) = &column.special {
        parts.push(special.clone());
    }
    if let Some(collation) = &column.collation {
        parts.push(format!("COLLATE {collation}"));
    }
    parts.join(" ")
}

fn compare_relation(
    new: &RelationShape,
    old: &RelationShape,
    source: &SchemaSnapshot,
    target: &SchemaSnapshot,
    migration: Option<(Engine, &str)>,
    changes: &mut Vec<SchemaChange>,
) {
    let name = &new.object.name;
    let new_columns: BTreeMap<_, _> = new
        .columns
        .iter()
        .map(|column| (column.name.as_str(), column))
        .collect();
    let old_columns: BTreeMap<_, _> = old
        .columns
        .iter()
        .map(|column| (column.name.as_str(), column))
        .collect();
    let keys = new.columns.iter().map(|column| column.name.as_str()).chain(
        old_columns
            .keys()
            .filter(|name| !new_columns.contains_key(*name))
            .copied(),
    );
    let append_only = migration.is_some_and(|(engine, _)| {
        new.columns
            .iter()
            .map(|column| &column.name)
            .take(old.columns.len())
            .eq(old.columns.iter().map(|column| &column.name))
            && new
                .columns
                .iter()
                .skip(old.columns.len())
                .all(|column| column.nullable && column_sql(column, engine).is_some())
    });
    for key in keys {
        let new_column = new_columns.get(key);
        let old_column = old_columns.get(key);
        if new_column == old_column {
            continue;
        }
        let sql = match (migration, new_column, old_column) {
            (Some((engine, qualified)), Some(column), None) if append_only && column.nullable => {
                column_sql(column, engine)
                    .map(|definition| format!("ALTER TABLE {qualified} ADD COLUMN {definition};"))
            }
            _ => None,
        };
        changes.push(change(
            name,
            &format!("Column · {key}"),
            old_column.map(|column| describe_column(column)),
            new_column.map(|column| describe_column(column)),
            sql,
        ));
    }
    if new.primary_key != old.primary_key {
        changes.push(change(
            name,
            "Primary key",
            keys_text(&old.primary_key),
            keys_text(&new.primary_key),
            None,
        ));
    }
    let new_order: Vec<_> = new
        .columns
        .iter()
        .filter(|column| old_columns.contains_key(column.name.as_str()))
        .map(|column| column.name.clone())
        .collect();
    let old_order: Vec<_> = old
        .columns
        .iter()
        .filter(|column| new_columns.contains_key(column.name.as_str()))
        .map(|column| column.name.clone())
        .collect();
    if old_order != new_order {
        changes.push(change(
            name,
            "Column order",
            keys_text(&old_order),
            keys_text(&new_order),
            None,
        ));
    }
    let mut desired = new.definitions.clone();
    let mut existing = old.definitions.clone();
    desired.extend(new.foreign_keys.iter().map(|key| {
        (
            format!("Foreign key · {}", key.name),
            describe_key(key, &source.scope.name),
        )
    }));
    existing.extend(old.foreign_keys.iter().map(|key| {
        (
            format!("Foreign key · {}", key.name),
            describe_key(key, &target.scope.name),
        )
    }));
    for label in desired
        .keys()
        .chain(existing.keys())
        .collect::<BTreeSet<_>>()
    {
        if desired.get(label) != existing.get(label) {
            changes.push(change(
                name,
                label,
                existing.get(label).cloned(),
                desired.get(label).cloned(),
                None,
            ));
        }
    }
}

fn keys_text(names: &[String]) -> Option<String> {
    (!names.is_empty()).then(|| names.join(", "))
}

fn describe_key(key: &ForeignKeyShape, local_schema: &str) -> String {
    let schema = key.target.schema.as_deref().unwrap_or_default();
    let target = if schema == local_schema {
        key.target.name.clone()
    } else {
        format!("{schema}.{}", key.target.name)
    };
    format!(
        "({}) → {} ({}) {}",
        key.columns.join(", "),
        target,
        key.target_columns.join(", "),
        key.rules
    )
}

fn create_table(relation: &RelationShape, engine: Engine, qualified: &str) -> Option<String> {
    if relation.object.kind != ObjectKind::Table
        || !relation.plain_table
        || !relation.foreign_keys.is_empty()
        || relation.columns.is_empty()
    {
        return None;
    }
    let suffix = match engine {
        Engine::Mysql if relation.definitions.len() == 1 => {
            format!(
                " ENGINE=InnoDB DEFAULT {}",
                mysql_collation(relation.definitions.get("Table collation")?)?
            )
        }
        Engine::Postgres if relation.definitions.is_empty() => String::new(),
        _ => return None,
    };
    let mut columns = relation
        .columns
        .iter()
        .map(|column| column_sql(column, engine))
        .collect::<Option<Vec<_>>>()?;
    if !relation.primary_key.is_empty() {
        let keys = relation
            .primary_key
            .iter()
            .map(|key| identifier(engine, key))
            .collect::<Vec<_>>()
            .join(", ");
        columns.push(format!("PRIMARY KEY ({keys})"));
    }
    Some(format!(
        "CREATE TABLE {qualified} (\n    {}\n){suffix};",
        columns.join(",\n    ")
    ))
}

fn column_sql(column: &ColumnShape, engine: Engine) -> Option<String> {
    let data_type = column.data_type.trim();
    if column.default_value.is_some() || column.special.is_some() || !plain_type(data_type, engine)
    {
        return None;
    }
    let collation = match (&column.collation, engine) {
        (None, _) => String::new(),
        (Some(value), Engine::Mysql) => format!(" {}", mysql_collation(value)?),
        (Some(_), _) => return None,
    };
    Some(format!(
        "{} {data_type}{collation}{}",
        identifier(engine, &column.name),
        if column.nullable { "" } else { " NOT NULL" }
    ))
}

fn mysql_collation(value: &str) -> Option<String> {
    if !value
        .bytes()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
    {
        return None;
    }
    let (charset, _) = value.split_once('_')?;
    if charset.is_empty() {
        return None;
    }
    Some(format!("CHARACTER SET {charset} COLLATE {value}"))
}

pub(crate) fn plain_type(data_type: &str, engine: Engine) -> bool {
    let (base, arguments) = if let Some((name, rest)) = data_type.split_once('(') {
        let Some(args) = rest.strip_suffix(')') else {
            return false;
        };
        if !args.split(',').all(|arg| {
            !arg.trim().is_empty() && arg.trim().bytes().all(|byte| byte.is_ascii_digit())
        }) {
            return false;
        }
        (name.trim(), true)
    } else {
        (data_type, false)
    };
    let base = base.to_ascii_lowercase();
    match base.as_str() {
        "char" | "varchar" | "character varying" | "character" | "decimal" | "numeric" => true,
        "bigint" | "boolean" | "date" | "integer" | "real" | "smallint" | "text" => !arguments,
        "bytea"
        | "double precision"
        | "json"
        | "jsonb"
        | "uuid"
        | "time without time zone"
        | "timestamp without time zone"
        | "timestamp with time zone" => engine == Engine::Postgres && !arguments,
        "int" | "bigint unsigned" | "double" | "float" | "tinyint" | "time" | "timestamp"
        | "datetime" | "binary" | "varbinary" | "blob" => {
            engine == Engine::Mysql
                || (engine == Engine::Sqlite
                    && !arguments
                    && matches!(base.as_str(), "int" | "double" | "float" | "blob"))
        }
        _ => false,
    }
}
