use crate::{
    catalog::{ObjectKind, ObjectRef},
    driver::{mysql, sqlite},
    error::AppError,
    join_completion::RelationReference,
    postgres::{
        connection::{ConnectCredentials, connect_with_credentials},
        table::{foreign_keys, table_error},
    },
    profiles::{ConnectionProfile, Engine},
    schema_tools::{ColumnShape, RelationShape, mysql_foreign_keys, sqlite_foreign_keys},
};
use mysql_async::prelude::Queryable;
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Default)]
pub(crate) struct Documentation {
    pub(crate) comment: Option<String>,
    pub(crate) column_comments: BTreeMap<String, String>,
    pub(crate) entries: Vec<Definition>,
    pub(crate) restricted: bool,
}

pub(crate) struct Definition {
    pub(crate) kind: &'static str,
    pub(crate) name: String,
    pub(crate) text: String,
    pub(crate) columns: Vec<String>,
}

pub(crate) struct RelationMetadata {
    pub(crate) shape: RelationShape,
    pub(crate) doc: Documentation,
}

pub(crate) type EditorCatalog = BTreeMap<RelationReference, RelationMetadata>;

fn relation(
    profile: &ConnectionProfile,
    schema: String,
    name: String,
    table: bool,
) -> RelationMetadata {
    RelationMetadata {
        shape: RelationShape {
            object: ObjectRef {
                schema: Some(schema),
                name,
                kind: if table {
                    ObjectKind::Table
                } else {
                    ObjectKind::View
                },
                ..ObjectRef::database(profile)
            },
            columns: Vec::new(),
            primary_key: Vec::new(),
            foreign_keys: Vec::new(),
            definitions: BTreeMap::new(),
            plain_table: false,
        },
        doc: Documentation::default(),
    }
}

fn column(
    name: String,
    data_type: String,
    nullable: bool,
    default_value: Option<String>,
) -> ColumnShape {
    ColumnShape {
        name,
        data_type,
        nullable,
        default_value,
        special: None,
        collation: None,
    }
}

pub(crate) fn truncate_comment(mut comment: String) -> String {
    let mut end = comment.len().min(4096);
    while !comment.is_char_boundary(end) {
        end -= 1;
    }
    comment.truncate(end);
    comment
}

/// Read only the referenced relations under the current database role.
pub(crate) async fn load(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
    references: BTreeSet<RelationReference>,
    documentation: bool,
) -> Result<EditorCatalog, AppError> {
    match profile.engine {
        Engine::Postgres => {
            let conn = connect_with_credentials(profile, credentials).await?;
            let results = futures_util::future::join_all(references.into_iter().map(|reference| {
                let client = &conn.client;
                async move {
                    let data = postgres(client, profile, &reference, documentation).await;
                    data.map(|data| data.map(|data| (reference, data)))
                }
            }))
            .await;
            Ok(results
                .into_iter()
                .collect::<Result<Vec<_>, _>>()?
                .into_iter()
                .flatten()
                .collect())
        }
        Engine::Mysql => {
            let mut conn = mysql::connect_profile(profile, credentials.database).await?;
            let mut catalog = EditorCatalog::new();
            for reference in references {
                if let Some(data) = mysql(&mut conn, profile, &reference, documentation).await? {
                    catalog.insert(reference, data);
                }
            }
            Ok(catalog)
        }
        Engine::Sqlite => {
            let local = profile.clone();
            sqlite::read(profile, move |conn| {
                let tx = conn.unchecked_transaction().map_err(sqlite::query_error)?;
                let mut catalog = EditorCatalog::new();
                for reference in references {
                    if let Some(data) = sqlite(&tx, &local, &reference, documentation)? {
                        catalog.insert(reference, data);
                    }
                }
                Ok(catalog)
            })
            .await
        }
    }
}

async fn postgres(
    client: &tokio_postgres::Client,
    profile: &ConnectionProfile,
    (schema, name): &RelationReference,
    documentation: bool,
) -> Result<Option<RelationMetadata>, AppError> {
    let Some(row) = client.query_opt(r#"
        SELECT c.oid, n.nspname, c.relkind NOT IN ('v','m'),
               pg_catalog.has_table_privilege(c.oid, 'SELECT, INSERT, UPDATE, DELETE, TRUNCATE, REFERENCES, TRIGGER'),
               CASE WHEN $3 AND pg_catalog.has_table_privilege(c.oid, 'SELECT, INSERT, UPDATE, DELETE, TRUNCATE, REFERENCES, TRIGGER')
                    THEN left(pg_catalog.obj_description(c.oid,'pg_class'), 4096) END
        FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid=c.relnamespace
        WHERE c.relname=$2 AND (n.nspname=$1 OR ($1 IS NULL AND pg_catalog.pg_table_is_visible(c.oid)))
          AND c.relkind IN ('r','p','f','v','m') AND pg_catalog.has_schema_privilege(n.oid,'USAGE')
          AND (pg_catalog.has_table_privilege(c.oid, 'SELECT, INSERT, UPDATE, DELETE, TRUNCATE, REFERENCES, TRIGGER')
               OR pg_catalog.has_any_column_privilege(c.oid, 'SELECT, INSERT, UPDATE, REFERENCES'))
    "#, &[schema, name, &documentation]).await.map_err(table_error)? else { return Ok(None) };
    let oid: u32 = row.get(0);
    let schema: String = row.get(1);
    let table: bool = row.get(2);
    let full_access: bool = row.get(3);
    let mut item = relation(profile, schema, name.clone(), table);
    item.doc.restricted = !full_access;
    item.doc.comment = row.get::<_, Option<String>>(4).map(truncate_comment);
    let columns = client.query(r#"
        SELECT a.attname, pg_catalog.format_type(a.atttypid,a.atttypmod), NOT a.attnotnull,
               CASE WHEN $2 THEN pg_catalog.pg_get_expr(d.adbin,d.adrelid) END,
               CASE WHEN $2 THEN left(pg_catalog.col_description(a.attrelid,a.attnum),4096) END
        FROM pg_catalog.pg_attribute a
        LEFT JOIN pg_catalog.pg_attrdef d ON d.adrelid=a.attrelid AND d.adnum=a.attnum
        WHERE a.attrelid=$1 AND a.attnum>0 AND NOT a.attisdropped
          AND ($3 OR pg_catalog.has_column_privilege(a.attrelid,a.attnum,'SELECT, INSERT, UPDATE, REFERENCES'))
        ORDER BY a.attnum
    "#, &[&oid, &documentation, &full_access]).await.map_err(table_error)?;
    for row in columns {
        let name: String = row.get(0);
        if let Some(comment) = row.get::<_, Option<String>>(4) {
            item.doc
                .column_comments
                .insert(name.clone(), truncate_comment(comment));
        }
        item.shape
            .columns
            .push(column(name, row.get(1), row.get(2), row.get(3)));
    }
    if full_access && table {
        item.shape.foreign_keys = foreign_keys(client, &item.shape.object, oid).await?;
    }
    if documentation && full_access {
        let entries = client.query(r#"
            SELECT 'constraint', c.conname::text, pg_catalog.pg_get_constraintdef(c.oid,false),
                   ARRAY(SELECT a.attname::text FROM unnest(c.conkey) WITH ORDINALITY k(col,seq)
                         JOIN pg_catalog.pg_attribute a ON a.attrelid=c.conrelid AND a.attnum=k.col ORDER BY k.seq),
                   c.contype='p'
            FROM pg_catalog.pg_constraint c WHERE c.conrelid=$1 AND c.contype IN ('p','u','f','c','x')
            UNION ALL
            SELECT 'index', idx.relname::text, pg_catalog.pg_get_indexdef(i.indexrelid),
                   ARRAY(SELECT a.attname::text FROM pg_catalog.pg_attribute a WHERE a.attrelid=i.indrelid
                         AND (a.attnum=ANY(i.indkey) OR EXISTS (
                             SELECT 1 FROM pg_catalog.pg_depend d WHERE d.objid=i.indexrelid
                               AND d.classid='pg_catalog.pg_class'::regclass AND d.refclassid=d.classid
                               AND d.refobjid=i.indrelid AND d.refobjsubid=a.attnum))),
                   false
            FROM pg_catalog.pg_index i JOIN pg_catalog.pg_class idx ON idx.oid=i.indexrelid WHERE i.indrelid=$1
            ORDER BY 1,2 LIMIT 256
        "#, &[&oid]).await.map_err(table_error)?;
        for row in entries {
            let kind: &str = row.get(0);
            let columns: Vec<String> = row.get(3);
            if row.get(4) {
                item.shape.primary_key.clone_from(&columns);
            }
            item.doc.entries.push(Definition {
                kind: if kind == "index" {
                    "index"
                } else {
                    "constraint"
                },
                name: row.get(1),
                text: row.get(2),
                columns,
            });
        }
    }
    Ok(Some(item))
}

type ColumnRow = (String, String, String, Option<String>, Option<String>);
/// Uniqueness, then the column or expression of each key part.
type IndexKeys = (bool, Vec<(Option<String>, Option<String>)>);

async fn mysql(
    conn: &mut mysql_async::Conn,
    profile: &ConnectionProfile,
    (requested_schema, name): &RelationReference,
    documentation: bool,
) -> Result<Option<RelationMetadata>, AppError> {
    let schema = &profile.database;
    if requested_schema
        .as_ref()
        .is_some_and(|requested| requested != schema)
    {
        return Ok(None);
    }
    let error = |err| mysql::query_error(&err);
    let Some((table, comment)): Option<(String, Option<String>)> = conn.exec_first(
        "SELECT TABLE_TYPE,IF(?,LEFT(TABLE_COMMENT,4096),NULL) FROM information_schema.TABLES WHERE BINARY TABLE_SCHEMA=BINARY ? AND BINARY TABLE_NAME=BINARY ?",
        (documentation, schema, name),
    ).await.map_err(error)? else { return Ok(None) };
    let table = table == "BASE TABLE";
    let mut item = relation(profile, schema.clone(), name.clone(), table);
    item.doc.comment = comment.filter(|c| !c.is_empty()).map(truncate_comment);
    let columns: Vec<ColumnRow> = conn.exec(r#"
        SELECT COLUMN_NAME,COLUMN_TYPE,IS_NULLABLE,IF(?,COLUMN_DEFAULT,NULL),IF(?,LEFT(COLUMN_COMMENT,4096),NULL)
        FROM information_schema.COLUMNS WHERE BINARY TABLE_SCHEMA=BINARY ? AND BINARY TABLE_NAME=BINARY ? ORDER BY ORDINAL_POSITION
    "#, (documentation, documentation, schema, name)).await.map_err(error)?;
    for (name, data_type, nullable, default, comment) in columns {
        if let Some(comment) = comment.filter(|c| !c.is_empty()) {
            item.doc
                .column_comments
                .insert(name.clone(), truncate_comment(comment));
        }
        item.shape
            .columns
            .push(column(name, data_type, nullable == "YES", default));
    }
    if item.shape.columns.is_empty() {
        return Ok(None);
    }
    if table {
        item.shape.foreign_keys = mysql_foreign_keys(conn, &item.shape.object, schema, Some(name))
            .await?
            .into_values()
            .collect();
        let visible: BTreeSet<_> = item.shape.columns.iter().map(|c| c.name.as_str()).collect();
        item.shape
            .foreign_keys
            .retain(|key| key.columns.iter().all(|c| visible.contains(c.as_str())));
        if documentation {
            let indexes: Vec<(String, Option<String>, Option<String>, u8)> = conn.exec(r#"
                SELECT INDEX_NAME,COLUMN_NAME,EXPRESSION,NON_UNIQUE FROM information_schema.STATISTICS
                WHERE BINARY TABLE_SCHEMA=BINARY ? AND BINARY TABLE_NAME=BINARY ? ORDER BY INDEX_NAME,SEQ_IN_INDEX
            "#, (schema, name)).await.map_err(error)?;
            let mut definitions: BTreeMap<String, IndexKeys> = BTreeMap::new();
            for (index, column, expression, non_unique) in indexes {
                definitions
                    .entry(index)
                    .or_insert_with(|| (non_unique == 0, Vec::new()))
                    .1
                    .push((column, expression));
            }
            for (name, (unique, keys)) in definitions {
                if keys
                    .iter()
                    .any(|(column, _)| column.as_deref().is_none_or(|c| !visible.contains(c)))
                {
                    item.doc.restricted = true;
                    continue;
                }
                let columns: Vec<_> = keys.into_iter().filter_map(|(column, _)| column).collect();
                if name == "PRIMARY" {
                    item.shape.primary_key.clone_from(&columns);
                }
                item.doc.entries.push(Definition {
                    kind: "index",
                    name,
                    text: format!(
                        "{}({})",
                        if unique { "UNIQUE " } else { "" },
                        columns.join(", ")
                    ),
                    columns,
                });
            }
        }
    }
    Ok(Some(item))
}

fn sqlite(
    conn: &Connection,
    profile: &ConnectionProfile,
    (schema, name): &RelationReference,
    documentation: bool,
) -> Result<Option<RelationMetadata>, AppError> {
    if schema
        .as_deref()
        .is_some_and(|schema| !schema.eq_ignore_ascii_case("main"))
    {
        return Ok(None);
    }
    let Some((name, kind)) = conn
        .query_row(
            r#"
        SELECT name,type FROM main.sqlite_schema
        WHERE name=? COLLATE NOCASE AND type IN ('table','view')
    "#,
            [name],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()
        .map_err(sqlite::query_error)?
    else {
        return Ok(None);
    };
    let table = kind == "table";
    let mut item = relation(profile, "main".into(), name.clone(), table);
    let mut query = conn.prepare(r#"SELECT name,type,"notnull",dflt_value,pk FROM pragma_table_xinfo(?, 'main') ORDER BY cid"#).map_err(sqlite::query_error)?;
    let rows = query
        .query_map([&name], |row| {
            Ok((
                column(
                    row.get(0)?,
                    row.get(1)?,
                    !row.get::<_, bool>(2)?,
                    row.get(3)?,
                ),
                row.get::<_, u32>(4)?,
            ))
        })
        .map_err(sqlite::query_error)?;
    let mut primary = BTreeMap::new();
    for row in rows {
        let (column, position) = row.map_err(sqlite::query_error)?;
        if position > 0 {
            primary.insert(position, column.name.clone());
        }
        item.shape.columns.push(column);
    }
    item.shape.primary_key = primary.into_values().collect();
    if table {
        item.shape.foreign_keys = sqlite_foreign_keys(conn, &item.shape.object, &name)?;
        if documentation {
            let mut query = conn.prepare(r#"
                SELECT i.name, i."unique", group_concat(k.name, ', '), s.sql
                FROM pragma_index_list(?, 'main') i LEFT JOIN pragma_index_xinfo(i.name, 'main') k ON k.key
                LEFT JOIN main.sqlite_schema s ON s.name=i.name AND s.type='index'
                GROUP BY i.name ORDER BY i.name
            "#).map_err(sqlite::query_error)?;
            let indexes = query
                .query_map([&name], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, bool>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<String>>(3)?,
                    ))
                })
                .map_err(sqlite::query_error)?;
            for row in indexes {
                let (name, unique, summary, sql) = row.map_err(sqlite::query_error)?;
                let mut query = conn.prepare(r#"SELECT name FROM pragma_index_xinfo(?, 'main') WHERE key AND name IS NOT NULL ORDER BY seqno"#).map_err(sqlite::query_error)?;
                let columns = query
                    .query_map(params![name], |row| row.get(0))
                    .map_err(sqlite::query_error)?
                    .collect::<Result<Vec<String>, _>>()
                    .map_err(sqlite::query_error)?;
                item.doc.entries.push(Definition {
                    kind: "index",
                    name,
                    text: sql.unwrap_or_else(|| {
                        format!(
                            "{}({})",
                            if unique { "UNIQUE " } else { "" },
                            summary.unwrap_or_default()
                        )
                    }),
                    columns,
                });
            }
        }
    }
    Ok(Some(item))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        hover::{HoverInfo, hover_context},
        join_completion::{candidates_with, tests::request},
        postgres::{catalog::relation_columns, connection::profile_from_url},
    };
    use uuid::Uuid;

    fn names(names: &[&str]) -> BTreeSet<RelationReference> {
        names
            .iter()
            .map(|name| (None, (*name).to_owned()))
            .collect()
    }

    async fn load_named(
        profile: &ConnectionProfile,
        password: Option<&str>,
        tables: &[&str],
    ) -> EditorCatalog {
        let credentials = ConnectCredentials {
            database: password,
            ..Default::default()
        };
        load(profile, credentials, names(tables), true)
            .await
            .unwrap()
    }

    fn joins(catalog: &EditorCatalog, engine: Engine, sql: &str) -> Vec<String> {
        candidates_with(&request(sql, sql.len()), engine, |source| {
            catalog.get(&source.reference()?).map(|item| &item.shape)
        })
        .into_iter()
        .map(|item| item.insert_text)
        .collect()
    }

    fn hover(catalog: &EditorCatalog, engine: Engine, sql: &str, symbol: &str) -> HoverInfo {
        hover_context(
            &request(sql, sql.find(symbol).unwrap() + symbol.len()),
            engine,
        )
        .unwrap()
        .describe(|source| {
            catalog
                .get(&source.reference()?)
                .map(|item| (&item.shape, Some(&item.doc)))
        })
        .unwrap()
    }

    fn entry<'a>(info: &'a HoverInfo, kind: &str, name: &str) -> &'a str {
        &info
            .entries
            .iter()
            .find(|entry| entry.kind == kind && entry.name.contains(name))
            .unwrap()
            .text
    }

    #[tokio::test]
    async fn sqlite_metadata_drives_joins_and_hover() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("shop.sqlite");
        Connection::open(&path).unwrap().execute_batch(r#"
            CREATE TABLE "Customers" (region TEXT, id INTEGER, PRIMARY KEY (region, id));
            CREATE TABLE orders (id INTEGER PRIMARY KEY, region TEXT NOT NULL DEFAULT 'vn', customer INTEGER,
                FOREIGN KEY (region, customer) REFERENCES "Customers");
            CREATE INDEX orders_region ON orders (region, lower(region));
            CREATE VIEW recent AS SELECT id FROM orders;
        "#).unwrap();
        let profile: ConnectionProfile = serde_json::from_value(serde_json::json!({
            "id": Uuid::new_v4().to_string(), "engine": "sqlite", "label": "Shop", "database": "shop.sqlite",
            "sqlitePath": path, "environment": "local", "saveHistory": false
        })).unwrap();
        let catalog = load_named(
            &profile,
            None,
            &["customers", "orders", "recent", "missing"],
        )
        .await;
        assert_eq!(catalog.len(), 3);
        // The declaration names no target columns, so they come from the parent key in its own order.
        assert_eq!(
            joins(
                &catalog,
                Engine::Sqlite,
                "SELECT * FROM orders o JOIN customers c "
            ),
            [r#"ON "c"."region" = "o"."region" AND "c"."id" = "o"."customer""#]
        );
        let info = hover(
            &catalog,
            Engine::Sqlite,
            "SELECT o.region FROM orders o",
            "region",
        );
        assert_eq!(info.data_type.as_deref(), Some("TEXT"));
        assert_eq!(info.nullable, Some(false));
        assert_eq!(info.default_value.as_deref(), Some("'vn'"));
        assert!(entry(&info, "index", "orders_region").contains("lower(region)"));
        let other = ("temp".to_owned(), "orders".to_owned());
        let scoped = BTreeSet::from([(Some(other.0), other.1)]);
        assert!(
            load(&profile, ConnectCredentials::default(), scoped, true)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    #[ignore = "requires a disposable PostgreSQL server"]
    async fn postgres_metadata_follows_the_rights_of_the_role() {
        let (mut profile, password) = profile_from_url(
            &std::env::var("ROWQUILL_TEST_PG_URL").expect("disposable PostgreSQL"),
        )
        .unwrap();
        let admin = connect_with_credentials(
            &profile,
            ConnectCredentials {
                database: password.as_deref().map(String::as_str),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        let id = Uuid::new_v4().simple().to_string();
        let (customers, orders, role) = (format!("c_{id}"), format!("o_{id}"), format!("rq_{id}"));
        admin.client.batch_execute(&format!(r#"
            CREATE TABLE {customers} (region text, id bigint, PRIMARY KEY (region, id));
            CREATE TABLE {orders} (id bigint PRIMARY KEY, region text DEFAULT 'vn', billing bigint, shipping bigint CHECK (shipping > 0),
                CONSTRAINT billing_fk FOREIGN KEY (region, billing) REFERENCES {customers},
                CONSTRAINT shipping_fk FOREIGN KEY (region, shipping) REFERENCES {customers});
            CREATE INDEX lower_region_{id} ON {orders} (lower(region));
            COMMENT ON TABLE {orders} IS '<b>Orders</b>';
            COMMENT ON COLUMN {orders}.region IS 'Sales region';
            CREATE ROLE {role} LOGIN PASSWORD 'fixture';
            GRANT USAGE ON SCHEMA public TO {role};
            GRANT SELECT (id) ON {orders} TO {role};
        "#)).await.unwrap();
        let tables = [orders.as_str(), customers.as_str()];
        let full = load_named(&profile, password.as_deref().map(String::as_str), &tables).await;
        let found = joins(
            &full,
            Engine::Postgres,
            &format!("SELECT * FROM {orders} o JOIN {customers} c "),
        );
        assert_eq!(
            found,
            [
                r#"ON "c"."region" = "o"."region" AND "c"."id" = "o"."billing""#,
                r#"ON "c"."region" = "o"."region" AND "c"."id" = "o"."shipping""#,
            ]
        );
        let sql = format!("SELECT o.region, o.shipping FROM {orders} o");
        let info = hover(&full, Engine::Postgres, &sql, "region");
        assert_eq!(info.comment.as_deref(), Some("Sales region"));
        assert_eq!(info.default_value.as_deref(), Some("'vn'::text"));
        assert!(entry(&info, "index", "lower_region").contains("lower(region)"));
        assert!(!info.restricted);
        let checked = hover(&full, Engine::Postgres, &sql, "shipping");
        assert!(entry(&checked, "constraint", "shipping_check").contains("CHECK"));
        let table = hover(&full, Engine::Postgres, &sql, &orders);
        assert_eq!(table.comment.as_deref(), Some("<b>Orders</b>"));

        let admin_user = std::mem::replace(&mut profile.user, role.clone());
        let limited = load_named(&profile, Some("fixture"), &tables).await;
        assert_eq!(limited.len(), 1, "a table without any grant stays hidden");
        let shape = &limited.values().next().unwrap().shape;
        assert_eq!(
            shape
                .columns
                .iter()
                .map(|column| column.name.as_str())
                .collect::<Vec<_>>(),
            ["id"]
        );
        let credentials = ConnectCredentials {
            database: Some("fixture"),
            ..Default::default()
        };
        let conn = connect_with_credentials(&profile, credentials)
            .await
            .unwrap();
        let completed = relation_columns(&conn.client, None, &orders).await.unwrap();
        assert_eq!(
            completed.expect("a granted column completes").columns,
            ["id"]
        );
        assert!(
            relation_columns(&conn.client, None, &customers)
                .await
                .unwrap()
                .is_none()
        );
        drop(conn);
        let table = hover(&limited, Engine::Postgres, &sql, &orders);
        assert!(table.restricted && table.comment.is_none() && table.entries.is_empty());
        assert_eq!(
            hover(&limited, Engine::Postgres, &sql, "region").status,
            "unavailable"
        );
        admin
            .client
            .batch_execute(&format!("REVOKE SELECT (id) ON {orders} FROM {role}"))
            .await
            .unwrap();
        assert!(
            load_named(&profile, Some("fixture"), &tables)
                .await
                .is_empty()
        );

        profile.user = admin_user;
        admin
            .client
            .batch_execute(&format!(
                "DROP TABLE {orders}, {customers}; DROP OWNED BY {role}; DROP ROLE {role}"
            ))
            .await
            .unwrap();
    }

    #[tokio::test]
    #[ignore = "requires a disposable MySQL server with TLS on loopback"]
    async fn mysql_metadata_drives_joins_and_hover() {
        let _schema = crate::production_tests::MYSQL_SCHEMA.write().await;
        let port: u16 = std::env::var("ROWQUILL_TEST_MYSQL_PORT")
            .expect("disposable MySQL")
            .parse()
            .unwrap();
        let ca =
            std::fs::read_to_string(std::env::var_os("ROWQUILL_TEST_MYSQL_CA").unwrap()).unwrap();
        let password = std::env::var("ROWQUILL_TEST_MYSQL_PASSWORD").unwrap();
        let profile: ConnectionProfile = serde_json::from_value(serde_json::json!({
            "id": Uuid::new_v4().to_string(), "engine": "mysql", "label": "MySQL", "host": "localhost", "port": port,
            "database": "rowquill", "user": "rowquill", "tls": { "mode": "verifyFull", "caPem": ca },
            "environment": "local", "saveHistory": false
        })).unwrap();
        let id = Uuid::new_v4().simple().to_string();
        let (customers, orders) = (format!("c_{id}"), format!("o_{id}"));
        let mut admin = mysql::connect_profile(&profile, Some(&password))
            .await
            .unwrap();
        admin
            .query_drop(format!(
                "CREATE TABLE {customers} (region VARCHAR(8), id BIGINT, PRIMARY KEY (region, id))"
            ))
            .await
            .unwrap();
        admin.query_drop(format!(
            "CREATE TABLE {orders} (id BIGINT PRIMARY KEY, region VARCHAR(8) NOT NULL DEFAULT 'vn' COMMENT 'Sales region', customer BIGINT,
             KEY by_region (region, customer), CONSTRAINT fk_{id} FOREIGN KEY (region, customer) REFERENCES {customers} (region, id)) COMMENT 'Orders'"
        )).await.unwrap();
        let catalog =
            load_named(&profile, Some(&password), &[&orders, &customers, "missing"]).await;
        assert_eq!(catalog.len(), 2);
        assert_eq!(
            joins(
                &catalog,
                Engine::Mysql,
                &format!("SELECT * FROM {orders} o JOIN {customers} c ")
            ),
            ["ON `c`.`region` = `o`.`region` AND `c`.`id` = `o`.`customer`"]
        );
        let sql = format!("SELECT o.region FROM {orders} o");
        let info = hover(&catalog, Engine::Mysql, &sql, "region");
        assert_eq!(info.data_type.as_deref(), Some("varchar(8)"));
        assert_eq!(
            (info.nullable, info.default_value.as_deref()),
            (Some(false), Some("vn"))
        );
        assert_eq!(info.comment.as_deref(), Some("Sales region"));
        assert_eq!(entry(&info, "index", "by_region"), "(region, customer)");
        assert_eq!(
            hover(&catalog, Engine::Mysql, &sql, &orders)
                .comment
                .as_deref(),
            Some("Orders")
        );
        admin
            .query_drop(format!("DROP TABLE {orders}, {customers}"))
            .await
            .unwrap();
    }
}
