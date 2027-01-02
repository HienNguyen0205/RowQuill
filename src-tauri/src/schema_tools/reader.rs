use super::{ColumnShape, ForeignKeyShape, RelationShape, SchemaSnapshot};
use crate::{
    catalog::{ObjectKind, ObjectRef},
    driver::{mysql, sqlite},
    error::AppError,
    postgres::{
        connection::{ConnectCredentials, connect_with_credentials},
        table::table_error,
    },
    profiles::{ConnectionProfile, Engine},
};
use mysql_async::prelude::Queryable;
use rusqlite::{Connection, params};
use std::{collections::BTreeMap, time::Duration};

const MAX_RELATIONS: usize = 200;

pub async fn load(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    scope: &ObjectRef,
) -> Result<SchemaSnapshot, AppError> {
    let relations = read_catalog(profile, credentials, scope, None).await?;
    let snapshot = SchemaSnapshot {
        scope: scope.clone(),
        engine: profile.engine,
        relations,
    };
    if serde_json::to_vec(&snapshot).map_or(true, |bytes| bytes.len() > 6 * 1024 * 1024) {
        return Err(too_large());
    }
    Ok(snapshot)
}

pub(crate) async fn read_catalog(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    scope: &ObjectRef,
    table: Option<&str>,
) -> Result<Vec<RelationShape>, AppError> {
    if scope.kind != ObjectKind::Schema
        || scope.schema.as_deref() != Some(scope.name.as_str())
        || scope.connection_id != profile.id
        || scope.database != profile.database
        || scope.name.is_empty()
        || scope.name.contains('\0')
        || (profile.engine == Engine::Mysql && scope.name != profile.database)
        || (profile.engine == Engine::Sqlite && scope.name != "main")
    {
        return Err(AppError::new(
            "schema_scope",
            "Choose a schema available on this connection.",
            false,
        ));
    }
    tokio::time::timeout(
        Duration::from_secs(u64::from(profile.connect_timeout_seconds) + 20),
        async {
            match profile.engine {
                Engine::Postgres => postgres_schema(profile, credentials, scope, table).await,
                Engine::Mysql => mysql_schema(profile, credentials.database, scope, table).await,
                Engine::Sqlite => {
                    let scope = scope.clone();
                    let table = table.map(str::to_owned);
                    sqlite::read(profile, move |conn| {
                        let tx = conn.unchecked_transaction().map_err(sqlite::query_error)?;
                        sqlite_schema(&tx, &scope, table.as_deref())
                    })
                    .await
                }
            }
        },
    )
    .await
    .map_err(|_| AppError::new("schema_timeout", "Loading this schema timed out.", true))?
}

struct Collector<'a> {
    scope: &'a ObjectRef,
    relations: BTreeMap<String, RelationShape>,
}

impl<'a> Collector<'a> {
    fn new(scope: &'a ObjectRef) -> Self {
        Self {
            scope,
            relations: BTreeMap::new(),
        }
    }

    fn add_relation(
        &mut self,
        name: String,
        kind: ObjectKind,
        plain_table: bool,
    ) -> Result<(), AppError> {
        if self.relations.len() == MAX_RELATIONS {
            return Err(too_large());
        }
        let object = ObjectRef {
            kind,
            name: name.clone(),
            ..self.scope.clone()
        };
        self.relations.insert(
            name,
            RelationShape {
                object,
                columns: Vec::new(),
                primary_key: Vec::new(),
                foreign_keys: Vec::new(),
                definitions: BTreeMap::new(),
                plain_table,
            },
        );
        Ok(())
    }

    fn definition(&mut self, table: &str, name: String, value: String) {
        if let Some(relation) = self.relations.get_mut(table) {
            relation.definitions.insert(name, value);
        }
    }

    fn key(&mut self, table: &str, key: ForeignKeyShape) {
        if let Some(relation) = self.relations.get_mut(table) {
            relation.foreign_keys.push(key);
        }
    }

    fn finish(self) -> Vec<RelationShape> {
        self.relations.into_values().collect()
    }
}

fn too_large() -> AppError {
    AppError::new(
        "schema_size",
        "This schema exceeds the diagram and comparison limit of 200 relations or 6 MiB of metadata.",
        false,
    )
}

fn target(scope: &ObjectRef, schema: String, name: String) -> ObjectRef {
    ObjectRef {
        schema: Some(schema),
        name,
        kind: ObjectKind::Table,
        ..scope.clone()
    }
}

async fn postgres_schema(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    scope: &ObjectRef,
    table: Option<&str>,
) -> Result<Vec<RelationShape>, AppError> {
    let mut connection = connect_with_credentials(profile, credentials).await?;
    let tx = connection
        .client
        .build_transaction()
        .read_only(true)
        .isolation_level(tokio_postgres::IsolationLevel::RepeatableRead)
        .start()
        .await
        .map_err(table_error)?;
    tx.batch_execute("SET LOCAL lock_timeout = '4s'")
        .await
        .map_err(table_error)?;
    let schema = &scope.name;
    let accessible = tx.query_opt("SELECT has_schema_privilege(oid, 'USAGE') FROM pg_catalog.pg_namespace WHERE nspname=$1", &[schema]).await.map_err(table_error)?;
    if !accessible.is_some_and(|row| row.get(0)) {
        return Err(AppError::new(
            "catalog_permission",
            "This account does not have USAGE on this schema.",
            false,
        ));
    }
    let mut snapshot = Collector::new(scope);
    let relations = tx.query(r#"
        SELECT c.relname, c.relkind::text, c.relkind='r' AND NOT c.relispartition AND c.relpersistence='p'
            AND c.reloptions IS NULL AND c.reltablespace=0 AND NOT c.relrowsecurity
            AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_inherits WHERE inhrelid=c.oid OR inhparent=c.oid),
            CASE WHEN c.relkind IN ('v','m') THEN pg_catalog.pg_get_viewdef(c.oid, false) END,
            CASE WHEN c.relkind<>'r' OR c.relispartition OR c.relrowsecurity OR c.relpersistence<>'p'
                 OR c.reltablespace<>0 OR c.reloptions IS NOT NULL THEN
                 concat_ws(' · ', c.relkind::text, c.relpersistence::text, 'partition='||c.relispartition::text,
                   'row security='||c.relrowsecurity::text, tablespace.spcname, array_to_string(c.reloptions, ','), pg_catalog.pg_get_expr(c.relpartbound, c.oid)) END
        FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON c.relnamespace=n.oid
        LEFT JOIN pg_catalog.pg_tablespace tablespace ON tablespace.oid=c.reltablespace
        WHERE n.nspname=$1 AND ($2::text IS NULL OR c.relname=$2)
          AND c.relkind IN ('r','p','f','v','m') ORDER BY c.relname LIMIT 201
    "#, &[schema, &table]).await.map_err(table_error)?;
    for row in relations {
        let name: String = row.get(0);
        let kind: String = row.get(1);
        snapshot.add_relation(
            name.clone(),
            if matches!(kind.as_str(), "m" | "v") {
                ObjectKind::View
            } else {
                ObjectKind::Table
            },
            row.get(2),
        )?;
        if let Some(definition) = row.get(3) {
            snapshot.definition(&name, "View definition".into(), definition);
        }
        if let Some(properties) = row.get(4) {
            snapshot.definition(&name, "Relation properties".into(), properties);
        }
    }
    let columns = tx.query(r#"
        SELECT c.relname,a.attname,pg_catalog.format_type(a.atttypid,a.atttypmod),NOT a.attnotnull,
            pg_catalog.pg_get_expr(d.adbin,d.adrelid),
            NULLIF(concat_ws(' · ', 'identity='||NULLIF(a.attidentity::text,''), 'generated='||NULLIF(a.attgenerated::text,''),
                  CASE WHEN tn.nspname<>'pg_catalog' THEN 'type schema='||tn.nspname END), ''),
            CASE WHEN co.oid IS NOT NULL THEN nc.nspname||'.'||co.collname END
        FROM pg_catalog.pg_attribute a JOIN pg_catalog.pg_class c ON c.oid=a.attrelid
        JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace JOIN pg_catalog.pg_type t ON t.oid=a.atttypid
        JOIN pg_catalog.pg_namespace tn ON tn.oid=t.typnamespace
        LEFT JOIN pg_catalog.pg_attrdef d ON d.adrelid=c.oid AND d.adnum=a.attnum
        LEFT JOIN pg_catalog.pg_collation co ON co.oid=a.attcollation AND a.attcollation<>t.typcollation
        LEFT JOIN pg_catalog.pg_namespace nc ON nc.oid=co.collnamespace
        WHERE n.nspname=$1 AND ($2::text IS NULL OR c.relname=$2)
          AND c.relkind IN ('r','p','f','v','m') AND a.attnum>0 AND NOT a.attisdropped
        ORDER BY c.relname,a.attnum LIMIT 12001
    "#, &[schema, &table]).await.map_err(table_error)?;
    if columns.len() > 12_000 {
        return Err(too_large());
    }
    for row in columns {
        if let Some(relation) = snapshot.relations.get_mut(row.get::<_, &str>(0)) {
            relation.columns.push(ColumnShape {
                name: row.get(1),
                data_type: row.get(2),
                nullable: row.get(3),
                default_value: row.get(4),
                special: row.get(5),
                collation: row.get(6),
            });
        }
    }
    for row in tx.query(r#"
        SELECT tbl.relname, c.conname, c.contype::text, pg_catalog.pg_get_constraintdef(c.oid,false),
            ARRAY(SELECT a.attname::text FROM unnest(c.conkey) WITH ORDINALITY AS x(number,position)
                  JOIN pg_catalog.pg_attribute a ON a.attrelid=c.conrelid AND a.attnum=x.number ORDER BY x.position),
            refns.nspname, ref.relname,
            ARRAY(SELECT a.attname::text FROM unnest(c.confkey) WITH ORDINALITY AS x(number,position)
                  JOIN pg_catalog.pg_attribute a ON a.attrelid=c.confrelid AND a.attnum=x.number ORDER BY x.position),
            concat_ws(' · ', 'ON UPDATE '||CASE c.confupdtype WHEN 'a' THEN 'NO ACTION' WHEN 'r' THEN 'RESTRICT' WHEN 'c' THEN 'CASCADE' WHEN 'n' THEN 'SET NULL' WHEN 'd' THEN 'SET DEFAULT' END,
              'ON DELETE '||CASE c.confdeltype WHEN 'a' THEN 'NO ACTION' WHEN 'r' THEN 'RESTRICT' WHEN 'c' THEN 'CASCADE' WHEN 'n' THEN 'SET NULL' WHEN 'd' THEN 'SET DEFAULT' END,
              'match='||c.confmatchtype::text, 'deferrable='||c.condeferrable::text, 'initially deferred='||c.condeferred::text, 'validated='||c.convalidated::text),
            c.condeferrable OR EXISTS (
                SELECT 1 FROM pg_catalog.pg_index pk JOIN pg_catalog.pg_class idx ON idx.oid=pk.indexrelid
                WHERE pk.indexrelid=c.conindid AND (pk.indnatts<>pk.indnkeyatts OR NOT pk.indisvalid OR idx.reloptions IS NOT NULL OR idx.reltablespace<>0)
            )
        FROM pg_catalog.pg_constraint c JOIN pg_catalog.pg_class tbl ON tbl.oid=c.conrelid
        JOIN pg_catalog.pg_namespace n ON n.oid=tbl.relnamespace
        LEFT JOIN pg_catalog.pg_class ref ON ref.oid=c.confrelid LEFT JOIN pg_catalog.pg_namespace refns ON refns.oid=ref.relnamespace
        WHERE n.nspname=$1 AND ($2::text IS NULL OR tbl.relname=$2)
          AND ($2 IS NULL OR c.contype='p') AND c.contype IN ('p','f','c','u','x') ORDER BY tbl.relname,c.conname
    "#, &[schema, &table]).await.map_err(table_error)? {
        let table: &str = row.get(0);
        let name: String = row.get(1);
        match row.get::<_, &str>(2) {
            "p" => if let Some(relation) = snapshot.relations.get_mut(table) {
                relation.primary_key = row.get(4);
                if row.get(9) { relation.definitions.insert("Primary key options".into(), row.get(3)); }
            },
            "f" => snapshot.key(table, ForeignKeyShape { name, columns: row.get(4), target: target(scope, row.get(5), row.get(6)), target_columns: row.get(7), rules: row.get(8) }),
            _ => snapshot.definition(table, format!("Constraint · {name}"), row.get(3)),
        }
    }
    if table.is_some() {
        return Ok(snapshot.finish());
    }
    for row in tx.query(r#"
        SELECT tbl.relname, idx.relname, concat_ws(' ', CASE WHEN i.indisunique THEN 'UNIQUE' END,
            pg_catalog.regexp_replace(pg_catalog.pg_get_indexdef(i.indexrelid), '^CREATE (UNIQUE )?INDEX ("([^"]|"")*"|[^ ]+) ON (ONLY )?("([^"]|"")*"|[^". ]+)(\.("([^"]|"")*"|[^ ]+))? USING ', ''),
            NULLIF('tablespace='||ts.spcname,''))
        FROM pg_catalog.pg_index i JOIN pg_catalog.pg_class tbl ON tbl.oid=i.indrelid JOIN pg_catalog.pg_namespace n ON n.oid=tbl.relnamespace
        JOIN pg_catalog.pg_class idx ON idx.oid=i.indexrelid
        LEFT JOIN pg_catalog.pg_tablespace ts ON ts.oid=idx.reltablespace
        WHERE n.nspname=$1 AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_constraint c WHERE c.conindid=i.indexrelid AND c.contype IN ('p','u','x'))
        ORDER BY tbl.relname,idx.relname
    "#, &[schema]).await.map_err(table_error)? {
        snapshot.definition(row.get(0), format!("Index · {}", row.get::<_, &str>(1)), row.get(2));
    }
    for row in tx.query(r#"
        SELECT tbl.relname, t.tgname, pg_catalog.pg_get_triggerdef(t.oid,false) ||
            CASE t.tgenabled WHEN 'D' THEN ' · disabled' WHEN 'R' THEN ' · replica' WHEN 'A' THEN ' · always' ELSE '' END
        FROM pg_catalog.pg_trigger t
        JOIN pg_catalog.pg_class tbl ON tbl.oid=t.tgrelid JOIN pg_catalog.pg_namespace n ON n.oid=tbl.relnamespace
        WHERE n.nspname=$1 AND NOT t.tgisinternal ORDER BY tbl.relname,t.tgname
    "#, &[schema]).await.map_err(table_error)? {
        snapshot.definition(row.get(0), format!("Trigger · {}", row.get::<_, &str>(1)), row.get(2));
    }
    Ok(snapshot.finish())
}

async fn mysql_schema(
    profile: &ConnectionProfile,
    password: Option<&str>,
    scope: &ObjectRef,
    table: Option<&str>,
) -> Result<Vec<RelationShape>, AppError> {
    let mut conn = mysql::connect_profile(profile, password).await?;
    let schema = &scope.name;
    let mut snapshot = Collector::new(scope);
    type RelationRow = (
        String,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    );
    let rows: Vec<RelationRow> = conn.exec(r#"
        SELECT t.TABLE_NAME,t.TABLE_TYPE,t.ENGINE,t.CREATE_OPTIONS,t.TABLE_COLLATION,v.VIEW_DEFINITION
        FROM information_schema.TABLES t LEFT JOIN information_schema.VIEWS v
          ON BINARY v.TABLE_SCHEMA=BINARY t.TABLE_SCHEMA AND BINARY v.TABLE_NAME=BINARY t.TABLE_NAME
        WHERE t.TABLE_SCHEMA=? AND (? IS NULL OR BINARY t.TABLE_NAME=BINARY ?) ORDER BY t.TABLE_NAME LIMIT 201
    "#, (schema, table, table)).await.map_err(|error| mysql::query_error(&error))?;
    for (name, kind, engine, options, collation, view) in rows {
        let table = kind == "BASE TABLE";
        let plain = table
            && engine.as_deref() == Some("InnoDB")
            && options.as_deref().is_none_or(str::is_empty);
        snapshot.add_relation(
            name.clone(),
            if table {
                ObjectKind::Table
            } else {
                ObjectKind::View
            },
            plain,
        )?;
        if let Some(view) = view {
            snapshot.definition(&name, "View definition".into(), view);
        }
        if table && !plain {
            snapshot.definition(
                &name,
                "Relation properties".into(),
                format!(
                    "{} {}",
                    engine.unwrap_or_default(),
                    options.unwrap_or_default()
                ),
            );
        }
        if let Some(collation) = collation {
            snapshot.definition(&name, "Table collation".into(), collation);
        }
    }
    type ColumnRow = (
        String,
        String,
        String,
        String,
        Option<String>,
        String,
        Option<String>,
        Option<String>,
        String,
    );
    let rows: Vec<ColumnRow> = conn.exec(r#"
        SELECT TABLE_NAME,COLUMN_NAME,COLUMN_TYPE,IS_NULLABLE,COLUMN_DEFAULT,EXTRA,GENERATION_EXPRESSION,COLLATION_NAME,COLUMN_COMMENT
        FROM information_schema.COLUMNS WHERE TABLE_SCHEMA=? AND (? IS NULL OR BINARY TABLE_NAME=BINARY ?)
        ORDER BY TABLE_NAME,ORDINAL_POSITION LIMIT 12001
    "#, (schema, table, table)).await.map_err(|error| mysql::query_error(&error))?;
    if rows.len() > 12_000 {
        return Err(too_large());
    }
    for (
        table,
        name,
        data_type,
        nullable,
        default_value,
        mut extra,
        generated,
        collation,
        comment,
    ) in rows
    {
        if let Some(relation) = snapshot.relations.get_mut(&table) {
            if !comment.is_empty() {
                if !extra.is_empty() {
                    extra.push_str(" · ");
                }
                extra.push_str("comment=");
                extra.push_str(&comment);
            }
            let special = if let Some(generated) = generated.filter(|value| !value.is_empty()) {
                Some(format!("{extra} · {generated}"))
            } else {
                (!extra.is_empty()).then_some(extra)
            };
            relation.columns.push(ColumnShape {
                name,
                data_type,
                nullable: nullable == "YES",
                default_value,
                special,
                collation,
            });
        }
    }
    let primary: Vec<(String, String)> = conn.exec("SELECT TABLE_NAME,COLUMN_NAME FROM information_schema.KEY_COLUMN_USAGE WHERE TABLE_SCHEMA=? AND (? IS NULL OR BINARY TABLE_NAME=BINARY ?) AND CONSTRAINT_NAME='PRIMARY' ORDER BY TABLE_NAME,ORDINAL_POSITION", (schema, table, table)).await.map_err(|error| mysql::query_error(&error))?;
    for (table, column) in primary {
        if let Some(relation) = snapshot.relations.get_mut(&table) {
            relation.primary_key.push(column);
        }
    }
    if table.is_some() {
        return Ok(snapshot.finish());
    }
    let grouped = mysql_foreign_keys(&mut conn, scope, schema, None).await?;
    for ((table, _), key) in grouped {
        snapshot.key(&table, key);
    }
    type IndexRow = (
        String,
        String,
        u8,
        String,
        Option<String>,
        Option<String>,
        Option<u64>,
        String,
    );
    let indexes: Vec<IndexRow> = conn.exec(r#"
        SELECT TABLE_NAME,INDEX_NAME,NON_UNIQUE,INDEX_TYPE,COALESCE(COLUMN_NAME,EXPRESSION),COLLATION,SUB_PART,IS_VISIBLE
        FROM information_schema.STATISTICS WHERE TABLE_SCHEMA=? AND INDEX_NAME<>'PRIMARY' ORDER BY TABLE_NAME,INDEX_NAME,SEQ_IN_INDEX
    "#, (schema,)).await.map_err(|error| mysql::query_error(&error))?;
    for (table, index, non_unique, method, name, order, prefix, visible) in indexes {
        if let Some(relation) = snapshot.relations.get_mut(&table) {
            let entry = relation
                .definitions
                .entry(format!("Index · {index}"))
                .or_insert_with(|| {
                    format!(
                        "{} {method} · visible={visible}",
                        if non_unique == 0 { "UNIQUE" } else { "INDEX" }
                    )
                });
            entry.push_str(&format!(
                " · {}{} {}",
                name.unwrap_or_default(),
                prefix.map(|size| format!("({size})")).unwrap_or_default(),
                order.unwrap_or_default()
            ));
        }
    }
    let checks: Vec<(String, String, String, String)> = conn.exec(r#"
        SELECT t.TABLE_NAME,t.CONSTRAINT_NAME,c.CHECK_CLAUSE,t.ENFORCED FROM information_schema.TABLE_CONSTRAINTS t JOIN information_schema.CHECK_CONSTRAINTS c
          ON c.CONSTRAINT_SCHEMA=t.CONSTRAINT_SCHEMA AND c.CONSTRAINT_NAME=t.CONSTRAINT_NAME WHERE t.TABLE_SCHEMA=? AND t.CONSTRAINT_TYPE='CHECK'
    "#, (schema,)).await.map_err(|error| mysql::query_error(&error))?;
    for (table, name, mut definition, enforced) in checks {
        if enforced == "NO" {
            definition.push_str(" · NOT ENFORCED");
        }
        snapshot.definition(&table, format!("Constraint · {name}"), definition);
    }
    let triggers: Vec<(String, String, String, String, String)> = conn.exec("SELECT EVENT_OBJECT_TABLE,TRIGGER_NAME,ACTION_TIMING,EVENT_MANIPULATION,ACTION_STATEMENT FROM information_schema.TRIGGERS WHERE TRIGGER_SCHEMA=?", (schema,)).await.map_err(|error| mysql::query_error(&error))?;
    for (table, name, timing, event, statement) in triggers {
        snapshot.definition(
            &table,
            format!("Trigger · {name}"),
            format!("{timing} {event} {statement}"),
        );
    }
    Ok(snapshot.finish())
}

pub(crate) async fn mysql_foreign_keys(
    conn: &mut mysql_async::Conn,
    scope: &ObjectRef,
    schema: &str,
    table: Option<&str>,
) -> Result<BTreeMap<(String, String), ForeignKeyShape>, AppError> {
    type KeyRow = (
        String,
        String,
        String,
        String,
        String,
        String,
        String,
        String,
    );
    let keys: Vec<KeyRow> = conn.exec(r#"
        SELECT k.TABLE_NAME,k.CONSTRAINT_NAME,k.COLUMN_NAME,k.REFERENCED_TABLE_SCHEMA,k.REFERENCED_TABLE_NAME,k.REFERENCED_COLUMN_NAME,r.UPDATE_RULE,r.DELETE_RULE
        FROM information_schema.KEY_COLUMN_USAGE k JOIN information_schema.REFERENTIAL_CONSTRAINTS r
          ON r.CONSTRAINT_SCHEMA=k.CONSTRAINT_SCHEMA AND r.CONSTRAINT_NAME=k.CONSTRAINT_NAME AND r.TABLE_NAME=k.TABLE_NAME
        WHERE k.TABLE_SCHEMA=? AND (? IS NULL OR BINARY k.TABLE_NAME=BINARY ?)
        ORDER BY k.TABLE_NAME,k.CONSTRAINT_NAME,k.ORDINAL_POSITION
    "#, (schema, table, table)).await.map_err(|error| mysql::query_error(&error))?;
    let mut grouped = BTreeMap::new();
    for (table, name, column, schema, reference, foreign_column, update, delete) in keys {
        let key = grouped
            .entry((table, name.clone()))
            .or_insert_with(|| ForeignKeyShape {
                name,
                columns: Vec::new(),
                target: target(scope, schema, reference),
                target_columns: Vec::new(),
                rules: format!("ON UPDATE {update} · ON DELETE {delete}"),
            });
        key.columns.push(column);
        key.target_columns.push(foreign_column);
    }
    Ok(grouped)
}

pub(crate) fn sqlite_foreign_keys(
    conn: &Connection,
    scope: &ObjectRef,
    name: &str,
) -> Result<Vec<ForeignKeyShape>, AppError> {
    let mut keys = conn.prepare(r#"SELECT id,"table","from","to",on_update,on_delete,"match" FROM pragma_foreign_key_list(?, 'main') ORDER BY id,seq"#).map_err(sqlite::query_error)?;
    let mut rows = keys.query([name]).map_err(sqlite::query_error)?;
    let mut grouped = BTreeMap::new();
    while let Some(row) = rows.next().map_err(sqlite::query_error)? {
        let id: i64 = row.get(0).map_err(sqlite::query_error)?;
        let foreign: String = row.get(1).map_err(sqlite::query_error)?;
        let update: String = row.get(4).map_err(sqlite::query_error)?;
        let delete: String = row.get(5).map_err(sqlite::query_error)?;
        let match_type: String = row.get(6).map_err(sqlite::query_error)?;
        let key = grouped.entry(id).or_insert_with(|| ForeignKeyShape {
            name: format!("FK {}", id + 1),
            columns: Vec::new(),
            target: target(scope, "main".into(), foreign),
            target_columns: Vec::new(),
            rules: format!("ON UPDATE {update} · ON DELETE {delete} · MATCH {match_type}"),
        });
        key.columns.push(row.get(2).map_err(sqlite::query_error)?);
        if let Some(column) = row.get(3).map_err(sqlite::query_error)? {
            key.target_columns.push(column);
        }
    }
    Ok(grouped.into_values().collect())
}

fn sqlite_schema(
    conn: &Connection,
    scope: &ObjectRef,
    table: Option<&str>,
) -> Result<Vec<RelationShape>, AppError> {
    let mut snapshot = Collector::new(scope);
    let mut stmt = conn
        .prepare(
            r#"
        SELECT s.name,s.type,s.sql,p.type,p.wr,p.strict FROM main.sqlite_schema s
        JOIN pragma_table_list p ON p.name=s.name AND p.schema='main'
        WHERE (?1 IS NULL OR s.name=?1) AND s.type IN ('table','view') AND s.name NOT GLOB 'sqlite_*' AND p.type<>'shadow'
        ORDER BY s.name LIMIT 201
    "#,
        )
        .map_err(sqlite::query_error)?;
    let mut entries = stmt.query([table]).map_err(sqlite::query_error)?;
    while let Some(row) = entries.next().map_err(sqlite::query_error)? {
        let name: String = row.get(0).map_err(sqlite::query_error)?;
        let kind: String = row.get(1).map_err(sqlite::query_error)?;
        let object_kind = if kind == "view" {
            ObjectKind::View
        } else {
            ObjectKind::Table
        };
        let table_kind: String = row.get(3).map_err(sqlite::query_error)?;
        let without_rowid: bool = row.get(4).map_err(sqlite::query_error)?;
        let strict: bool = row.get(5).map_err(sqlite::query_error)?;
        snapshot.add_relation(
            name.clone(),
            object_kind,
            table_kind == "table" && !without_rowid && !strict,
        )?;
        if let Some(sql) = row
            .get::<_, Option<String>>(2)
            .map_err(sqlite::query_error)?
        {
            let label = if object_kind == ObjectKind::View {
                "View definition"
            } else {
                "Table declaration"
            };
            snapshot.definition(&name, label.into(), sql);
        }
        let mut columns = conn.prepare(r#"SELECT name,type,"notnull",dflt_value,pk,hidden FROM pragma_table_xinfo(?, 'main') ORDER BY cid"#).map_err(sqlite::query_error)?;
        let resolved: Vec<(ColumnShape, i64)> = columns
            .query_map([&name], |row| {
                let pk: i64 = row.get(4)?;
                let hidden: i64 = row.get(5)?;
                let special = match hidden {
                    1 => Some("Virtual table hidden column".into()),
                    2 => Some("Generated virtual".into()),
                    3 => Some("Generated stored".into()),
                    _ => None,
                };
                Ok((
                    ColumnShape {
                        name: row.get(0)?,
                        data_type: row.get(1)?,
                        nullable: !row.get::<_, bool>(2)?,
                        default_value: row.get(3)?,
                        special,
                        collation: None,
                    },
                    pk,
                ))
            })
            .map_err(sqlite::query_error)?
            .collect::<Result<_, _>>()
            .map_err(sqlite::query_error)?;
        let mut primary_key: Vec<_> = resolved
            .iter()
            .filter(|(_, position)| *position > 0)
            .map(|(column, position)| (*position, column.name.clone()))
            .collect();
        primary_key.sort_by_key(|(position, _)| *position);
        if let Some(relation) = snapshot.relations.get_mut(&name) {
            relation.columns = resolved.into_iter().map(|(column, _)| column).collect();
            relation.primary_key = primary_key.into_iter().map(|(_, name)| name).collect();
        }
        if table.is_some() {
            break;
        }
        for key in sqlite_foreign_keys(conn, scope, &name)? {
            snapshot.key(&name, key);
        }
        let mut definitions = conn.prepare("SELECT name,type,sql FROM main.sqlite_schema WHERE tbl_name=?1 AND sql IS NOT NULL AND type IN ('index','trigger') ORDER BY type,name").map_err(sqlite::query_error)?;
        let mut rows = definitions
            .query(params![name])
            .map_err(sqlite::query_error)?;
        while let Some(row) = rows.next().map_err(sqlite::query_error)? {
            let label = if row.get::<_, String>(1).map_err(sqlite::query_error)? == "index" {
                "Index"
            } else {
                "Trigger"
            };
            snapshot.definition(
                &name,
                format!(
                    "{label} · {}",
                    row.get::<_, String>(0).map_err(sqlite::query_error)?
                ),
                row.get(2).map_err(sqlite::query_error)?,
            );
        }
    }
    let primary_keys: BTreeMap<_, _> = snapshot
        .relations
        .values()
        .map(|relation| (relation.object.name.clone(), relation.primary_key.clone()))
        .collect();
    for relation in snapshot.relations.values_mut() {
        for key in &mut relation.foreign_keys {
            if key.target_columns.is_empty()
                && let Some(columns) = primary_keys.get(&key.target.name)
            {
                key.target_columns.clone_from(columns);
            }
        }
    }
    Ok(snapshot.finish())
}

pub(crate) async fn read_indexes(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    scope: &ObjectRef,
    table: &str,
) -> Result<Vec<crate::index_advisor::IndexShape>, AppError> {
    use crate::index_advisor::IndexShape;
    let error = || {
        AppError::new(
            "index_catalog",
            "Index metadata is unavailable for this table.",
            false,
        )
    };
    if scope.connection_id != profile.id
        || scope.database != profile.database
        || scope.kind != ObjectKind::Schema
        || scope.schema.as_deref() != Some(scope.name.as_str())
        || (profile.engine == Engine::Mysql && scope.name != profile.database)
        || (profile.engine == Engine::Sqlite && scope.name != "main")
    {
        return Err(error());
    }

    tokio::time::timeout(Duration::from_secs(u64::from(profile.connect_timeout_seconds) + 15), async {
        match profile.engine {
            Engine::Postgres => {
                let connection = connect_with_credentials(profile, credentials).await?;
                let client = &connection.client;
                let relation = client.query_opt(
                    "SELECT t.oid, has_table_privilege(t.oid, 'SELECT') FROM pg_catalog.pg_class t JOIN pg_catalog.pg_namespace n ON n.oid=t.relnamespace WHERE n.nspname=$1 AND t.relname=$2 AND t.relkind IN ('r','p')",
                    &[&scope.name, &table],
                ).await.map_err(table_error)?.ok_or_else(error)?;
                if !relation.get::<_, bool>(1) { return Err(error()); }
                let oid: u32 = relation.get(0);
                let rows = client.query(r#"
                    SELECT idx.relname, i.indisunique, i.indisprimary,
                      EXISTS(SELECT 1 FROM pg_catalog.pg_constraint c WHERE c.conindid=i.indexrelid AND c.conrelid=i.indrelid AND c.contype IN ('p','u','x')),
                      am.amname='btree' AND i.indisvalid AND i.indisready AND i.indpred IS NULL AND i.indexprs IS NULL
                        AND NOT EXISTS (SELECT 1 FROM unnest(i.indclass::oid[], i.indcollation::oid[], i.indkey::smallint[]) AS k(opclass, coll_oid, number)
                            LEFT JOIN pg_catalog.pg_opclass op ON op.oid=k.opclass
                            LEFT JOIN pg_catalog.pg_attribute a ON a.attrelid=i.indrelid AND a.attnum=k.number
                            WHERE k.opclass IS NOT NULL AND (NOT op.opcdefault OR k.coll_oid<>a.attcollation)),
                      ARRAY(SELECT coalesce(a.attname::text, '') FROM unnest(i.indkey::smallint[]) WITH ORDINALITY AS k(number, position)
                            LEFT JOIN pg_catalog.pg_attribute a ON a.attrelid=i.indrelid AND a.attnum=k.number
                            WHERE k.position<=i.indnkeyatts ORDER BY k.position)
                    FROM pg_catalog.pg_index i JOIN pg_catalog.pg_class idx ON idx.oid=i.indexrelid
                    JOIN pg_catalog.pg_am am ON am.oid=idx.relam WHERE i.indrelid=$1 ORDER BY idx.relname LIMIT 257
                "#, &[&oid]).await.map_err(table_error)?;
                if rows.len() > 256 { return Err(error()); }
                Ok(rows.into_iter().map(|row| IndexShape {
                    name: row.get(0), unique: row.get(1), primary: row.get(2),
                    constraint: row.get(3), simple: row.get(4), columns: row.get(5),
                }).collect())
            }
            Engine::Mysql => {
                let mut conn = mysql::connect_profile(profile, credentials.database).await?;
                type Row = (String, u8, String, Option<String>, Option<u64>, String);
                let rows: Vec<Row> = conn.exec(r#"
                    SELECT INDEX_NAME,NON_UNIQUE,INDEX_TYPE,COLUMN_NAME,SUB_PART,IS_VISIBLE
                    FROM information_schema.STATISTICS WHERE TABLE_SCHEMA=? AND BINARY TABLE_NAME=BINARY ?
                    ORDER BY INDEX_NAME,SEQ_IN_INDEX LIMIT 4097
                "#, (&scope.name, table)).await.map_err(|issue| mysql::query_error(&issue))?;
                if rows.len() > 4096 { return Err(error()); }
                let mut indexes = BTreeMap::new();
                for (name, non_unique, method, column, prefix, visible) in rows {
                    let index = indexes.entry(name.clone()).or_insert_with(|| IndexShape {
                        primary: name == "PRIMARY", constraint: name == "PRIMARY", name,
                        unique: non_unique == 0, simple: true, columns: vec![],
                    });
                    index.simple &= method == "BTREE" && column.is_some() && prefix.is_none() && visible == "YES";
                    index.columns.push(column.unwrap_or_default());
                }
                Ok(indexes.into_values().collect())
            }
            Engine::Sqlite => {
                let table = table.to_owned();
                sqlite::read(profile, move |conn| {
                    let tx = conn.unchecked_transaction().map_err(sqlite::query_error)?;
                    let mut list = tx.prepare(r#"SELECT name,"unique",origin,partial FROM pragma_index_list(?, 'main') ORDER BY name LIMIT 257"#)
                        .map_err(sqlite::query_error)?;
                    let mut keys = tx.prepare(r#"SELECT name,coll FROM pragma_index_xinfo(?, 'main') WHERE "key" ORDER BY seqno"#)
                        .map_err(sqlite::query_error)?;
                    let mut indexes = Vec::new();
                    let rows = list.query_map([table], |row| Ok((row.get::<_, String>(0)?, row.get::<_, bool>(1)?, row.get::<_, String>(2)?, row.get::<_, bool>(3)?)))
                        .map_err(sqlite::query_error)?;
                    for row in rows {
                        if indexes.len() == 256 { return Err(error()); }
                        let (name, unique, origin, partial) = row.map_err(sqlite::query_error)?;
                        let mut simple = !partial;
                        let mut columns = Vec::new();
                        let rows = keys.query_map([&name], |row| Ok((row.get::<_, Option<String>>(0)?, row.get::<_, Option<String>>(1)?)))
                            .map_err(sqlite::query_error)?;
                        for row in rows {
                            let (column, collation) = row.map_err(sqlite::query_error)?;
                            simple &= column.is_some() && collation.as_deref() == Some("BINARY");
                            columns.push(column.unwrap_or_default());
                        }
                        indexes.push(IndexShape { name, unique, simple, columns, primary: origin == "pk", constraint: origin != "c" });
                    }
                    Ok(indexes)
                }).await
            }
        }
    }).await.map_err(|_| error())?
}
