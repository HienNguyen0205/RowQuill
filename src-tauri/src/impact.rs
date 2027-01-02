use crate::{
    console_safety,
    driver::identifier,
    error::AppError,
    profiles::Engine,
    sql_assist::dialect,
    sql_parameters::{self, ParameterValues},
};
use mysql_async::{Conn, prelude::Queryable};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Serialize, Serializer, ser::SerializeStruct};
use sqlparser::{
    ast::{
        AssignmentTarget, BinaryOperator, CastKind, DataType, Expr, FromTable, Ident, ObjectName,
        Statement, TableFactor, TableWithJoins, UnaryOperator, Value,
    },
    parser::Parser,
};
use std::{
    collections::BTreeSet,
    hash::{Hash, Hasher},
};
use tokio_postgres::{Client, SimpleQueryMessage};

pub(crate) const MAX_MATCHES: u64 = 10_001;
const MAX_SAMPLE: usize = 50;
const MAX_COLUMNS: usize = 32;

pub(crate) type BoundValues = Option<ParameterValues>;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ImpactCount {
    Exact(u64),
    LowerBound(u64),
    #[allow(dead_code)]
    Estimate(u64),
    #[default]
    Unknown,
}

impl ImpactCount {
    fn from_count(count: u64) -> Self {
        if count >= MAX_MATCHES {
            Self::LowerBound(MAX_MATCHES)
        } else {
            Self::Exact(count)
        }
    }

    pub fn warns_at(self, threshold: u64) -> bool {
        match self {
            Self::Exact(value) => value > threshold,
            // A capped read cannot prove that the underlying match count is within the threshold.
            Self::LowerBound(_) | Self::Estimate(_) | Self::Unknown => true,
        }
    }
}

impl Serialize for ImpactCount {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (kind, value) = match self {
            Self::Exact(value) => ("exact", Some(value)),
            Self::LowerBound(value) => ("lowerBound", Some(value)),
            Self::Estimate(value) => ("estimate", Some(value)),
            Self::Unknown => ("unknown", None),
        };
        let mut output =
            serializer.serialize_struct("ImpactCount", 1 + usize::from(value.is_some()))?;
        output.serialize_field("kind", kind)?;
        if let Some(value) = value {
            output.serialize_field("value", &value.to_string())?;
        }
        output.end()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SchemaRevision(String);

impl SchemaRevision {
    pub(crate) fn from_parts(parts: impl IntoIterator<Item = impl Hash>) -> Self {
        let mut hash = std::hash::DefaultHasher::new();
        for part in parts {
            part.hash(&mut hash);
        }
        Self(hash.finish().to_string())
    }

    pub(crate) fn check(&self, current: Result<Self, AppError>) -> Result<(), AppError> {
        match current {
            Ok(current) if self == &current => Ok(()),
            _ => Err(AppError::new(
                "write_review_schema_changed",
                "The database schema or session context changed. Review the remaining SQL before running it.",
                true,
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ImpactLimitation {
    UnpredictableSql,
    UnsafeTable,
    CannotRead,
    Timeout,
    TriggersOrCascades,
    SampleColumnsLimited,
    SampleUnavailable,
}

#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ImpactOperation {
    Update,
    Delete,
}

pub(crate) struct ReadPreview {
    engine: Engine,
    relation_sql: String,
    table: String,
    schema: Option<String>,
    alias: Option<String>,
    predicate: String,
    predicate_columns: BTreeSet<String>,
    assignments: Vec<(String, String)>,
    operation: ImpactOperation,
}

#[derive(Debug)]
struct BaseTable {
    schema: String,
    table: String,
    columns: Vec<String>,
    effects: bool,
}

#[derive(Default)]
pub(crate) struct RawImpact {
    count: ImpactCount,
    table: Option<BaseTable>,
    operation: Option<ImpactOperation>,
    changed_columns: Vec<String>,
    rows: Vec<Vec<Option<String>>>,
    limitations: Vec<ImpactLimitation>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Impact {
    pub count: ImpactCount,
    pub operation: Option<ImpactOperation>,
    pub columns: Vec<String>,
    pub changed_columns: Vec<String>,
    pub rows: Vec<ImpactRow>,
    pub limitations: Vec<ImpactLimitation>,
}

#[derive(Debug, Serialize)]
pub(crate) struct ImpactRow {
    before: Vec<Option<String>>,
    proposed: Option<Vec<Option<String>>>,
}

impl RawImpact {
    pub fn unknown(reason: ImpactLimitation) -> Self {
        Self {
            limitations: vec![reason],
            ..Self::default()
        }
    }

    pub fn project(
        self,
        mut project_cell: impl FnMut(&str, &str, &str, Option<&str>) -> Option<String>,
    ) -> Impact {
        let Self {
            table,
            count,
            operation,
            changed_columns,
            rows,
            limitations,
        } = self;
        let (columns, rows) = table.map_or_else(
            || (vec![], vec![]),
            |table| {
                let rows = rows
                    .into_iter()
                    .map(|row| {
                        let mut values = row.iter().map(Option::as_deref);
                        let mut project = |column: &String| {
                            project_cell(
                                &table.schema,
                                &table.table,
                                column,
                                values.next().flatten(),
                            )
                        };
                        let before = table.columns.iter().map(&mut project).collect();
                        let proposed =
                            if operation == Some(ImpactOperation::Update) && !table.effects {
                                Some(changed_columns.iter().map(project).collect())
                            } else {
                                None
                            };
                        ImpactRow { before, proposed }
                    })
                    .collect();
                (table.columns, rows)
            },
        );
        Impact {
            count,
            operation,
            columns,
            changed_columns,
            rows,
            limitations,
        }
    }
}

fn unsupported() -> AppError {
    AppError::new(
        "impact_unsupported",
        "This statement cannot be previewed safely.",
        false,
    )
}

pub(crate) fn unavailable() -> AppError {
    AppError::new(
        "impact_read",
        "The database did not provide the metadata or data needed for preview.",
        true,
    )
}

pub(crate) fn timed_out() -> AppError {
    AppError::new(
        "impact_timeout",
        "The database preview reached its time limit.",
        true,
    )
}

fn ident(engine: Engine, ident: &Ident) -> String {
    if engine == Engine::Postgres && ident.quote_style.is_none() {
        ident.value.to_ascii_lowercase()
    } else {
        ident.value.clone()
    }
}

fn name_ident(name: &ObjectName) -> Result<&Ident, AppError> {
    match name.0.as_slice() {
        [part] => part.as_ident().ok_or_else(unsupported),
        _ => Err(unsupported()),
    }
}

fn value_sql(engine: Engine, expression: &Expr) -> Result<String, AppError> {
    let output = match expression {
        Expr::Value(value) => match &value.value {
            Value::Number(number, false) if crate::export::is_number(number) => number.clone(),
            Value::Boolean(_) | Value::Null => value.to_string(),
            Value::SingleQuotedString(text) | Value::EscapedStringLiteral(text)
                if !text.contains('\0') || engine != Engine::Postgres =>
            {
                sql_parameters::literal(
                    engine,
                    &crate::sql_parameters::ParameterValue::Text {
                        value: text.clone(),
                    },
                )?
            }
            _ => return Err(unsupported()),
        },
        Expr::Nested(expr) => value_sql(engine, expr)?,
        Expr::UnaryOp { op, expr }
            if matches!(op, UnaryOperator::Minus | UnaryOperator::Plus)
                && matches!(expr.as_ref(), Expr::Value(value) if matches!(&value.value, Value::Number(_, false))) =>
        {
            format!("({op}{})", value_sql(engine, expr)?)
        }
        // These are the literal encodings used by RowQuill's typed text binds.
        Expr::Convert {
            is_try: false,
            expr,
            data_type: None,
            charset: Some(charset),
            target_before_value: false,
            styles,
        } if engine == Engine::Mysql
            && styles.is_empty()
            && name_ident(charset)?.value.eq_ignore_ascii_case("utf8mb4") =>
        {
            format!("CONVERT({} USING utf8mb4)", hex_sql(expr)?)
        }
        Expr::Cast {
            kind: CastKind::Cast,
            expr,
            data_type: DataType::Text,
            format: None,
        } if engine == Engine::Sqlite => {
            format!("CAST({} AS TEXT)", hex_sql(expr)?)
        }
        _ => return Err(unsupported()),
    };
    // Nested numeric literals preserve their value and remain unavailable as arbitrary expressions.
    Ok(output)
}

fn hex_sql(expression: &Expr) -> Result<String, AppError> {
    match expression {
        Expr::Value(value) => match &value.value {
            Value::HexStringLiteral(hex)
                if hex.len() % 2 == 0 && hex.bytes().all(|byte| byte.is_ascii_hexdigit()) =>
            {
                Ok(format!("X'{hex}'"))
            }
            _ => Err(unsupported()),
        },
        _ => Err(unsupported()),
    }
}

fn column_sql(
    engine: Engine,
    expression: &Expr,
    relation: &str,
    columns: &mut BTreeSet<String>,
) -> Result<String, AppError> {
    let column = match expression {
        Expr::Identifier(column) => column,
        Expr::CompoundIdentifier(parts) => match parts.as_slice() {
            [qualifier, column] if ident(engine, qualifier) == relation => column,
            _ => return Err(unsupported()),
        },
        _ => return Err(unsupported()),
    };
    let name = ident(engine, column);
    columns.insert(name.clone());
    Ok(identifier(engine, &name))
}

fn predicate_sql(
    engine: Engine,
    expression: &Expr,
    relation: &str,
    columns: &mut BTreeSet<String>,
) -> Result<String, AppError> {
    let output = match expression {
        Expr::Nested(expr) => predicate_sql(engine, expr, relation, columns)?,
        Expr::BinaryOp { left, op, right }
            if matches!(op, BinaryOperator::And | BinaryOperator::Or) =>
        {
            let left = predicate_sql(engine, left, relation, columns)?;
            let right = predicate_sql(engine, right, relation, columns)?;
            format!("({left} {op} {right})")
        }
        Expr::BinaryOp { left, op, right }
            if matches!(
                op,
                BinaryOperator::Eq
                    | BinaryOperator::NotEq
                    | BinaryOperator::Gt
                    | BinaryOperator::Lt
                    | BinaryOperator::GtEq
                    | BinaryOperator::LtEq
            ) =>
        {
            let op = if engine == Engine::Postgres {
                format!("OPERATOR(pg_catalog.{op})")
            } else {
                op.to_string()
            };
            let (left, right) = if let Ok(column) = column_sql(engine, left, relation, columns) {
                (column, value_sql(engine, right)?)
            } else {
                (
                    value_sql(engine, left)?,
                    column_sql(engine, right, relation, columns)?,
                )
            };
            format!("({left} {op} {right})")
        }
        Expr::IsNull(expr) | Expr::IsNotNull(expr) => {
            let not = if matches!(expression, Expr::IsNotNull(_)) {
                " NOT"
            } else {
                ""
            };
            format!(
                "({} IS{not} NULL)",
                column_sql(engine, expr, relation, columns)?
            )
        }
        Expr::UnaryOp {
            op: UnaryOperator::Not,
            expr,
        } => format!("(NOT {})", predicate_sql(engine, expr, relation, columns)?),
        Expr::Value(value) if matches!(value.value, Value::Boolean(_)) => value.to_string(),
        _ => return Err(unsupported()),
    };
    Ok(output)
}

pub(crate) fn impact_query(
    engine: Engine,
    sql: &str,
    bind: &BoundValues,
) -> Result<ReadPreview, AppError> {
    if !console_safety::known_lexing(engine, sql)
        || (engine != Engine::Sqlite && sql.contains('\\'))
    {
        return Err(unsupported());
    }
    let (bound, _) = sql_parameters::bind(engine, sql.to_owned(), bind.clone())?;
    let statements = Parser::parse_sql(dialect(engine), &bound).map_err(|_| unsupported())?;
    let (operation, table, selection, assignments) = match statements.as_slice() {
        [Statement::Update(update)]
            if update.from.is_none()
                && update.or.is_none()
                && update.on_cluster.is_none()
                && update.output.is_none()
                && update.returning.is_none()
                && update.order_by.is_empty()
                && update.limit.is_none()
                && update.settings.is_none()
                && update.optimizer_hints.is_empty() =>
        {
            (
                ImpactOperation::Update,
                &update.table,
                &update.selection,
                update.assignments.as_slice(),
            )
        }
        [Statement::Delete(delete)]
            if delete.tables.is_empty()
                && delete.using.is_none()
                && delete.on_cluster.is_none()
                && delete.output.is_none()
                && delete.returning.is_none()
                && delete.order_by.is_empty()
                && delete.limit.is_none()
                && delete.settings.is_none()
                && delete.optimizer_hints.is_empty() =>
        {
            let FromTable::WithFromKeyword(tables) = &delete.from else {
                return Err(unsupported());
            };
            let [table] = tables.as_slice() else {
                return Err(unsupported());
            };
            (ImpactOperation::Delete, table, &delete.selection, &[][..])
        }
        _ => return Err(unsupported()),
    };
    if assignments.len() > MAX_COLUMNS {
        return Err(unsupported());
    }
    let TableWithJoins {
        relation:
            TableFactor::Table {
                name,
                alias,
                args: None,
                with_hints,
                version: None,
                with_ordinality: false,
                partitions,
                json_path: None,
                sample: None,
                index_directives,
                inheritance: None,
            },
        joins,
    } = table
    else {
        return Err(unsupported());
    };
    if !joins.is_empty()
        || !with_hints.is_empty()
        || !partitions.is_empty()
        || !index_directives.is_empty()
    {
        return Err(unsupported());
    }
    let names = name
        .0
        .iter()
        .map(|part| {
            part.as_ident()
                .map(|part| ident(engine, part))
                .ok_or_else(unsupported)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let (schema, table) = match names.as_slice() {
        [table] => (None, table.clone()),
        [schema, table] => (Some(schema.clone()), table.clone()),
        _ => return Err(unsupported()),
    };
    let alias = alias
        .as_ref()
        .map(|alias| {
            if alias.columns.is_empty() && alias.at.is_none() {
                Ok(ident(engine, &alias.name))
            } else {
                Err(unsupported())
            }
        })
        .transpose()?;
    let mut predicate_columns = BTreeSet::new();
    let predicate = selection
        .as_ref()
        .map(|expression| {
            predicate_sql(
                engine,
                expression,
                alias.as_deref().unwrap_or(&table),
                &mut predicate_columns,
            )
            .map(|predicate| format!(" WHERE {predicate}"))
        })
        .transpose()?
        .unwrap_or_default();
    let mut seen = BTreeSet::new();
    let assignments = assignments
        .iter()
        .map(|assignment| {
            let AssignmentTarget::ColumnName(column) = &assignment.target else {
                return Err(unsupported());
            };
            let column = ident(engine, name_ident(column)?);
            if !seen.insert(column.clone()) {
                return Err(unsupported());
            }
            Ok((column, value_sql(engine, &assignment.value)?))
        })
        .collect::<Result<Vec<_>, AppError>>()?;
    let relation_sql = names
        .iter()
        .map(|part| identifier(engine, part))
        .collect::<Vec<_>>()
        .join(".");
    Ok(ReadPreview {
        engine,
        relation_sql,
        table,
        schema,
        alias,
        predicate,
        predicate_columns,
        assignments,
        operation,
    })
}

impl ReadPreview {
    fn sources(&self, table: &BaseTable) -> String {
        let mut source = format!(
            "{}.{}",
            identifier(self.engine, &table.schema),
            identifier(self.engine, &table.table)
        );
        if let Some(alias) = &self.alias {
            source.push_str(&format!(" AS {}", identifier(self.engine, alias)));
        }
        source
    }

    fn count_sql(&self, table: &BaseTable) -> String {
        let count = if self.engine == Engine::Postgres {
            "pg_catalog.count"
        } else {
            "COUNT"
        };
        format!(
            "SELECT {count}(*) FROM (SELECT 1 FROM {}{} LIMIT {MAX_MATCHES}) AS rq_matches",
            self.sources(table),
            self.predicate,
        )
    }

    fn sample_sql(&self, table: &BaseTable) -> String {
        // Omit long values completely. Returning a shortened prefix would make
        // suffix masking reveal characters from the middle of a sensitive value.
        let display_value = |value: &str| {
            let size = match self.engine {
                Engine::Postgres => format!("pg_catalog.octet_length(({value})::pg_catalog.text)"),
                Engine::Mysql => format!("LENGTH({value})"),
                Engine::Sqlite => format!("length(CAST(({value}) AS BLOB))"),
            };
            let value = if self.engine == Engine::Postgres {
                format!("({value})::pg_catalog.text")
            } else {
                value.to_owned()
            };
            format!("CASE WHEN {size} > 4096 THEN '…' ELSE {value} END")
        };
        let mut fields = table
            .columns
            .iter()
            .map(|column| display_value(&identifier(self.engine, column)))
            .collect::<Vec<_>>();
        if !table.effects {
            fields.extend(
                self.assignments
                    .iter()
                    .map(|(_, value)| display_value(value)),
            );
        }
        format!(
            "SELECT {} FROM {}{} LIMIT {MAX_SAMPLE}",
            fields.join(", "),
            self.sources(table),
            self.predicate
        )
    }

    fn begin_impact(&self, mut table: BaseTable, count: u64) -> RawImpact {
        let mut limitations = vec![];
        if table.effects {
            limitations.push(ImpactLimitation::TriggersOrCascades);
        }
        if table.columns.len() > MAX_COLUMNS {
            table.columns.truncate(MAX_COLUMNS);
            limitations.push(ImpactLimitation::SampleColumnsLimited);
        }
        RawImpact {
            count: ImpactCount::from_count(count),
            table: Some(table),
            operation: Some(self.operation),
            changed_columns: self
                .assignments
                .iter()
                .map(|(name, _)| name.clone())
                .collect(),
            rows: vec![],
            limitations,
        }
    }
}

pub(crate) async fn postgres_schema_revision(client: &Client) -> Result<SchemaRevision, AppError> {
    let row = client
        .query_one(
            "SELECT current_user::pg_catalog.text,
                pg_catalog.current_setting('search_path'),
                pg_catalog.current_setting('standard_conforming_strings'),
                pg_catalog.md5(COALESCE((
                    SELECT pg_catalog.string_agg(part, ',' ORDER BY part)
                    FROM (
                        SELECT 'n' || oid || ':' || xmin::pg_catalog.text AS part
                          FROM pg_catalog.pg_namespace
                         WHERE oid >= 16384 AND nspname !~ '^pg_(toast_)?temp_'
                        UNION ALL
                        SELECT 'r' || oid || ':' || xmin::pg_catalog.text
                          FROM pg_catalog.pg_class
                         WHERE oid >= 16384 AND NOT pg_catalog.pg_is_other_temp_schema(relnamespace)
                        UNION ALL
                        SELECT 'a' || a.attrelid || ':' || a.attnum || ':' || a.xmin::pg_catalog.text
                          FROM pg_catalog.pg_attribute a JOIN pg_catalog.pg_class c ON c.oid = a.attrelid
                         WHERE a.attrelid >= 16384 AND NOT pg_catalog.pg_is_other_temp_schema(c.relnamespace)
                        UNION ALL
                        SELECT 't' || oid || ':' || xmin::pg_catalog.text
                          FROM pg_catalog.pg_trigger WHERE tgrelid >= 16384
                        UNION ALL
                        SELECT 'p' || oid || ':' || xmin::pg_catalog.text
                          FROM pg_catalog.pg_policy WHERE polrelid >= 16384
                    ) AS relations
                ), ''))",
            &[],
        )
        .await
        .map_err(|_| unavailable())?;
    Ok(SchemaRevision::from_parts(
        (0..4).map(|index| row.get::<_, &str>(index)),
    ))
}

/// Schema, table, column, type, nullability, default and extra attributes.
type MysqlColumn = (
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    String,
);

pub(crate) async fn mysql_schema_revision(conn: &mut Conn) -> Result<SchemaRevision, AppError> {
    let options: (Option<String>, String, String, String) = conn
        .query_first("SELECT DATABASE(), @@SESSION.sql_mode, CURRENT_USER(), CURRENT_ROLE()")
        .await
        .map_err(|_| unavailable())?
        .ok_or_else(unavailable)?;
    let definitions: Vec<MysqlColumn> = conn.query(
        "SELECT TABLE_SCHEMA, TABLE_NAME, COLUMN_NAME, COLUMN_TYPE, IS_NULLABLE, COLUMN_DEFAULT, EXTRA
           FROM INFORMATION_SCHEMA.COLUMNS
          WHERE TABLE_SCHEMA NOT IN ('information_schema', 'performance_schema', 'mysql', 'sys')
          ORDER BY BINARY TABLE_SCHEMA, BINARY TABLE_NAME, ORDINAL_POSITION",
    ).await.map_err(|_| unavailable())?;
    let constraints: Vec<(String, String, String, String)> = conn.query(
        "SELECT CONSTRAINT_SCHEMA, TABLE_NAME, CONSTRAINT_NAME, CONSTRAINT_TYPE
           FROM INFORMATION_SCHEMA.TABLE_CONSTRAINTS
          WHERE CONSTRAINT_SCHEMA NOT IN ('information_schema', 'performance_schema', 'mysql', 'sys')
          ORDER BY BINARY CONSTRAINT_SCHEMA, BINARY TABLE_NAME, BINARY CONSTRAINT_NAME",
    ).await.map_err(|_| unavailable())?;
    let dependencies: Vec<(String, String, String)> = conn
        .query(
            "SELECT TRIGGER_SCHEMA, TRIGGER_NAME, ACTION_STATEMENT FROM INFORMATION_SCHEMA.TRIGGERS
          ORDER BY BINARY TRIGGER_SCHEMA, BINARY TRIGGER_NAME",
        )
        .await
        .map_err(|_| unavailable())?;
    let schemas: Vec<String> = conn
        .query("SELECT SCHEMA_NAME FROM INFORMATION_SCHEMA.SCHEMATA ORDER BY BINARY SCHEMA_NAME")
        .await
        .map_err(|_| unavailable())?;
    let views: Vec<(String, String, Option<String>)> = conn
        .query(
            "SELECT TABLE_SCHEMA, TABLE_NAME, VIEW_DEFINITION FROM INFORMATION_SCHEMA.VIEWS
          ORDER BY BINARY TABLE_SCHEMA, BINARY TABLE_NAME",
        )
        .await
        .map_err(|_| unavailable())?;
    Ok(SchemaRevision::from_parts([(
        options,
        definitions,
        constraints,
        dependencies,
        schemas,
        views,
    )]))
}

fn sqlite_databases(conn: &Connection) -> Result<Vec<String>, AppError> {
    let mut stmt = conn
        .prepare("PRAGMA database_list")
        .map_err(|_| unavailable())?;
    let mut databases = stmt
        .query_map([], |row| row.get::<_, String>(1))
        .map_err(|_| unavailable())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| unavailable())?;
    databases.retain(|schema| schema != "temp");
    databases.insert(0, "temp".to_owned());
    Ok(databases)
}

pub(crate) fn sqlite_schema_revision(conn: &Connection) -> Result<SchemaRevision, AppError> {
    let databases = sqlite_databases(conn)?;
    let fingerprints = databases
        .into_iter()
        .map(|schema| {
            let version = conn
                .query_row(
                    &format!(
                        "PRAGMA {}.schema_version",
                        identifier(Engine::Sqlite, &schema)
                    ),
                    [],
                    |row| row.get::<_, i64>(0),
                )
                .map_err(|_| unavailable())?;
            Ok((schema, version))
        })
        .collect::<Result<Vec<_>, AppError>>()?;
    Ok(SchemaRevision::from_parts(fingerprints))
}

pub(crate) async fn postgres_preview(
    client: &Client,
    plan: &ReadPreview,
) -> Result<RawImpact, AppError> {
    let standard_strings: String = client
        .query_one(
            "SELECT pg_catalog.current_setting('standard_conforming_strings')",
            &[],
        )
        .await
        .map_err(|_| unavailable())?
        .get(0);
    if standard_strings != "on" {
        return Ok(RawImpact::unknown(ImpactLimitation::UnsafeTable));
    }
    // Pin the resolved relation only for this short read. The caller rolls back the
    // read transaction or savepoint as soon as the preview completes.
    client
        .batch_execute(&format!(
            "LOCK TABLE ONLY {} IN ACCESS SHARE MODE",
            plan.relation_sql
        ))
        .await
        .map_err(|_| unavailable())?;
    let rows = client
        .query(
            "SELECT n.nspname::pg_catalog.text, c.relname::pg_catalog.text,
                EXISTS (SELECT 1 FROM pg_catalog.pg_trigger g WHERE g.tgrelid = c.oid)
                    OR EXISTS (SELECT 1 FROM pg_catalog.pg_constraint k WHERE k.confrelid = c.oid),
                a.attname::pg_catalog.text, a.atttypid < 10000 AND a.attgenerated = '',
                c.oid >= 16384 AND c.relkind = 'r' AND am.amname = 'heap'
                    AND NOT c.relrowsecurity AND NOT c.relhasrules AND NOT c.relhassubclass
                    AND NOT EXISTS (SELECT 1 FROM pg_catalog.pg_index i WHERE i.indrelid = c.oid
                                    AND (i.indexprs IS NOT NULL OR i.indpred IS NOT NULL))
           FROM pg_catalog.pg_class c
           JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
           JOIN pg_catalog.pg_am am ON am.oid = c.relam
           JOIN pg_catalog.pg_attribute a ON a.attrelid = c.oid
          WHERE c.oid = pg_catalog.to_regclass($1) AND a.attnum > 0 AND NOT a.attisdropped
          ORDER BY a.attnum",
            &[&plan.relation_sql],
        )
        .await
        .map_err(|_| unavailable())?;
    let Some(first) = rows.first() else {
        return Ok(RawImpact::unknown(ImpactLimitation::UnsafeTable));
    };
    if !first.get::<_, bool>(5)
        || !rows.iter().all(|row| row.get::<_, bool>(4))
        || !plan
            .predicate_columns
            .iter()
            .all(|name| rows.iter().any(|row| row.get::<_, &str>(3) == name))
        || !plan
            .assignments
            .iter()
            .all(|(name, _)| rows.iter().any(|row| row.get::<_, &str>(3) == name))
    {
        return Ok(RawImpact::unknown(ImpactLimitation::UnsafeTable));
    }
    let table = BaseTable {
        schema: first.get(0),
        table: first.get(1),
        effects: first.get(2),
        columns: rows.iter().map(|row| row.get(3)).collect(),
    };
    let count = client
        .query_one(&plan.count_sql(&table), &[])
        .await
        .map_err(|_| unavailable())?
        .get::<_, i64>(0);
    let mut impact = plan.begin_impact(table, count as u64);
    let table = impact.table.as_ref().expect("table from plan");
    match client.simple_query(&plan.sample_sql(table)).await {
        Ok(rows) => {
            impact.rows = rows
                .into_iter()
                .filter_map(|message| match message {
                    SimpleQueryMessage::Row(row) => Some(
                        (0..row.len())
                            .map(|index| row.get(index).map(str::to_owned))
                            .collect(),
                    ),
                    _ => None,
                })
                .collect()
        }
        Err(_) => impact.limitations.push(ImpactLimitation::SampleUnavailable),
    }
    Ok(impact)
}

pub(crate) async fn mysql_preview(
    conn: &mut Conn,
    plan: &ReadPreview,
) -> Result<RawImpact, AppError> {
    let meta: Option<(String, String)> = conn.exec_first(
        "SELECT t.TABLE_SCHEMA, t.TABLE_NAME FROM INFORMATION_SCHEMA.TABLES t
          WHERE BINARY t.TABLE_SCHEMA = BINARY COALESCE(?, DATABASE()) AND BINARY t.TABLE_NAME = BINARY ?
            AND t.TABLE_TYPE = 'BASE TABLE' AND t.ENGINE = 'InnoDB'",
        (plan.schema.as_deref(), &plan.table),
    ).await.map_err(|_| unavailable())?;
    let Some((schema, table)) = meta else {
        return Ok(RawImpact::unknown(ImpactLimitation::UnsafeTable));
    };
    let definition: Option<(String, String)> = conn
        .query_first(format!(
            "SHOW CREATE TABLE {}.{}",
            identifier(Engine::Mysql, &schema),
            identifier(Engine::Mysql, &table),
        ))
        .await
        .map_err(|_| unavailable())?;
    if definition.is_none_or(|(_, ddl)| !ddl.starts_with("CREATE TABLE ")) {
        return Ok(RawImpact::unknown(ImpactLimitation::UnsafeTable));
    }
    let columns: Vec<(String, String, String)> = conn.exec(
        "SELECT COLUMN_NAME, GENERATION_EXPRESSION, EXTRA FROM INFORMATION_SCHEMA.COLUMNS
          WHERE BINARY TABLE_SCHEMA = BINARY ? AND BINARY TABLE_NAME = BINARY ? ORDER BY ORDINAL_POSITION",
        (&schema, &table),
    ).await.map_err(|_| unavailable())?;
    if columns.is_empty()
        || columns
            .iter()
            .any(|(_, generated, _)| !generated.is_empty())
    {
        return Ok(RawImpact::unknown(ImpactLimitation::UnsafeTable));
    }
    // A role can read table data without the TRIGGER privilege. In that case the
    // trigger catalog can omit entries, so keep proposed values visibly qualified.
    let effects: Option<u8> = conn.exec_first(
        "SELECT EXISTS (SELECT 1 FROM INFORMATION_SCHEMA.TRIGGERS
                        WHERE BINARY EVENT_OBJECT_SCHEMA = BINARY ? AND BINARY EVENT_OBJECT_TABLE = BINARY ?)
             OR EXISTS (SELECT 1 FROM INFORMATION_SCHEMA.REFERENTIAL_CONSTRAINTS
                        WHERE BINARY UNIQUE_CONSTRAINT_SCHEMA = BINARY ? AND BINARY REFERENCED_TABLE_NAME = BINARY ?)",
        (&schema, &table, &schema, &table),
    ).await.map_err(|_| unavailable())?;
    let table = BaseTable {
        schema,
        table,
        effects: effects != Some(0)
            || plan.operation == ImpactOperation::Update
                && columns
                    .iter()
                    .any(|(_, _, extra)| extra.to_ascii_lowercase().contains("on update")),
        columns: columns.into_iter().map(|(name, _, _)| name).collect(),
    };
    let count: Option<u64> = conn
        .query_first(plan.count_sql(&table))
        .await
        .map_err(|_| unavailable())?;
    let mut impact = plan.begin_impact(table, count.ok_or_else(unavailable)?);
    let table = impact.table.as_ref().expect("table from plan");
    match conn
        .query::<mysql_async::Row, _>(plan.sample_sql(table))
        .await
    {
        Ok(rows) => {
            impact.rows = rows
                .into_iter()
                .map(crate::driver::mysql::decode_full)
                .collect()
        }
        Err(_) => impact.limitations.push(ImpactLimitation::SampleUnavailable),
    }
    Ok(impact)
}

pub(crate) fn sqlite_preview(conn: &Connection, plan: &ReadPreview) -> Result<RawImpact, AppError> {
    let databases = plan
        .schema
        .as_ref()
        .map_or_else(|| sqlite_databases(conn), |schema| Ok(vec![schema.clone()]))?;
    let mut resolved = None;
    for schema in databases {
        let entry = conn.query_row(
            "SELECT name, type FROM pragma_table_list WHERE schema = ?1 COLLATE NOCASE AND name = ?2 COLLATE NOCASE",
            params![schema, plan.table],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        ).optional().map_err(|_| unavailable())?;
        if let Some((table, kind)) = entry {
            if kind != "table" || table.starts_with("sqlite_") {
                return Ok(RawImpact::unknown(ImpactLimitation::UnsafeTable));
            }
            resolved = Some((schema, table));
            break;
        }
    }
    let Some((schema, table)) = resolved else {
        return Ok(RawImpact::unknown(ImpactLimitation::UnsafeTable));
    };
    let mut stmt = conn
        .prepare("SELECT name, hidden FROM pragma_table_xinfo(?1, ?2) ORDER BY cid")
        .map_err(|_| unavailable())?;
    let columns = stmt
        .query_map(params![table, schema], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })
        .map_err(|_| unavailable())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| unavailable())?;
    if columns.is_empty() || columns.iter().any(|(_, hidden)| *hidden != 0) {
        return Ok(RawImpact::unknown(ImpactLimitation::UnsafeTable));
    }
    let columns: Vec<_> = columns.into_iter().map(|(name, _)| name).collect();
    let schema_catalog = format!("{}.sqlite_schema", identifier(Engine::Sqlite, &schema));
    let effects = conn.query_row(&format!(
        "SELECT EXISTS (SELECT 1 FROM {schema_catalog} WHERE type = 'trigger' AND tbl_name = ?1 COLLATE NOCASE)
             OR EXISTS (SELECT 1 FROM temp.sqlite_schema WHERE type = 'trigger' AND tbl_name = ?1 COLLATE NOCASE)
             OR EXISTS (SELECT 1 FROM {schema_catalog}, pragma_foreign_key_list(name, ?2) f
                         WHERE type = 'table' AND f.\"table\" = ?1 COLLATE NOCASE)"),
        params![table, schema], |row| row.get::<_, bool>(0),
    ).map_err(|_| unavailable())?;
    let table = BaseTable {
        schema,
        table,
        columns,
        effects,
    };
    let count = conn
        .query_row(&plan.count_sql(&table), [], |row| row.get::<_, i64>(0))
        .map_err(|_| unavailable())?;
    let mut impact = plan.begin_impact(table, count as u64);
    let table = impact.table.as_ref().expect("table from plan");
    match sqlite_sample(conn, &plan.sample_sql(table)) {
        Ok(rows) => impact.rows = rows,
        Err(_) => impact.limitations.push(ImpactLimitation::SampleUnavailable),
    }
    Ok(impact)
}

fn sqlite_sample(
    conn: &Connection,
    sql: &str,
) -> Result<Vec<Vec<Option<String>>>, rusqlite::Error> {
    let mut stmt = conn.prepare(sql)?;
    let count = stmt.column_count();
    stmt.query_map([], |row| {
        use rusqlite::types::ValueRef;
        (0..count)
            .map(|index| {
                Ok(Some(match row.get_ref(index)? {
                    ValueRef::Null => return Ok(None),
                    ValueRef::Integer(value) => value.to_string(),
                    ValueRef::Real(value) => value.to_string(),
                    ValueRef::Text(bytes) => String::from_utf8_lossy(bytes).into_owned(),
                    ValueRef::Blob(bytes) => crate::driver::hex_bytes(bytes),
                }))
            })
            .collect::<Result<Vec<_>, _>>()
    })?
    .collect::<Result<Vec<_>, _>>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s05_impact_query_rejects_unverified_reads() {
        let engine = Engine::Postgres;
        for sql in [
            "DELETE FROM t USING u WHERE t.id=u.id",
            "UPDATE t SET status = nextval('sentinel') WHERE id=1",
            "UPDATE t SET status = 'done' WHERE side_effect(id)",
            "UPDATE t SET status = 'done' WHERE id IN (SELECT id FROM u)",
            "UPDATE t SET status = 'done'; DELETE FROM t",
        ] {
            assert!(impact_query(engine, sql, &None).is_err(), "{sql}");
        }
        assert!(
            impact_query(
                Engine::Mysql,
                "UPDATE t SET status = :status WHERE id = :id",
                &Some(
                    [
                        (
                            "status".into(),
                            crate::sql_parameters::ParameterValue::Text {
                                value: "new".into()
                            }
                        ),
                        (
                            "id".into(),
                            crate::sql_parameters::ParameterValue::Number { value: "1".into() }
                        ),
                    ]
                    .into()
                )
            )
            .is_ok()
        );
    }

    #[test]
    fn s05_impact_query_counts_and_samples_uncommitted_rows_without_writing() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE t (id INTEGER, note TEXT);
             CREATE TABLE sentinel (hits INTEGER);
             CREATE TRIGGER stamp AFTER UPDATE ON t
             BEGIN INSERT INTO sentinel VALUES (new.id); END;
             BEGIN;
             WITH RECURSIVE ids(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM ids WHERE n < 101)
             INSERT INTO t SELECT n, 'before' FROM ids;",
        )
        .unwrap();
        let plan = impact_query(
            Engine::Sqlite,
            "UPDATE t SET note = :new WHERE id > 0",
            &Some(
                [(
                    "new".into(),
                    crate::sql_parameters::ParameterValue::Text {
                        value: "after".into(),
                    },
                )]
                .into(),
            ),
        )
        .unwrap();
        let impact = sqlite_preview(&conn, &plan)
            .unwrap()
            .project(|_, _, _, cell| cell.map(str::to_owned));
        assert_eq!(impact.count, ImpactCount::Exact(101));
        assert_eq!(impact.rows.len(), 50);
        assert_eq!(impact.changed_columns, ["note"]);
        assert_eq!(impact.rows[0].before[1].as_deref(), Some("before"));
        assert!(impact.rows[0].proposed.is_none());
        assert!(
            impact
                .limitations
                .contains(&ImpactLimitation::TriggersOrCascades)
        );
        let effects: i64 = conn
            .query_row("SELECT count(*) FROM sentinel", [], |row| row.get(0))
            .unwrap();
        assert_eq!(effects, 0);
        let schema = sqlite_schema_revision(&conn).unwrap();
        conn.execute_batch("ALTER TABLE t ADD COLUMN new_col;")
            .unwrap();
        assert!(schema.check(sqlite_schema_revision(&conn)).is_err());
        conn.execute_batch("ROLLBACK;").unwrap();
        let rows: i64 = conn
            .query_row("SELECT count(*) FROM t", [], |row| row.get(0))
            .unwrap();
        assert_eq!(rows, 0);
    }

    #[test]
    fn s05_impact_query_bounds_large_counts_and_projected_values() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE t (id INTEGER, note TEXT);
             WITH RECURSIVE ids(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM ids WHERE n < 10002)
             INSERT INTO t SELECT n, CASE WHEN n = 1 THEN hex(zeroblob(4096)) ELSE 'short' END FROM ids;",
        ).unwrap();
        let schema = sqlite_schema_revision(&conn).unwrap();
        let plan = impact_query(Engine::Sqlite, "DELETE FROM t WHERE id >= 1", &None).unwrap();
        let impact = sqlite_preview(&conn, &plan)
            .unwrap()
            .project(|_, _, _, cell| cell.map(str::to_owned));
        assert_eq!(impact.count, ImpactCount::LowerBound(10_001));
        assert_eq!(impact.rows.len(), 50);
        assert_eq!(impact.rows[0].before[1].as_deref(), Some("…"));
        assert!(schema.check(sqlite_schema_revision(&conn)).is_ok());
    }
}
