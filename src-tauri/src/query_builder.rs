use crate::{
    catalog::{ObjectKind, ObjectRef},
    driver::identifier,
    error::AppError,
    profiles::Engine,
    schema_tools::SchemaSnapshot,
    sql_parameters::{self, ParameterValue, ParameterValues},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SelectModel {
    sources: Vec<Source>,
    projections: Vec<Projection>,
    predicates: Vec<Predicate>,
    group_by: Vec<Column>,
    having: Vec<Predicate>,
    order_by: Vec<Sort>,
    limit: Option<u32>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Source {
    id: u16,
    object: ObjectRef,
    alias: String,
    join: Option<Join>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Join {
    kind: JoinKind,
    pairs: Vec<JoinPair>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum JoinKind {
    Inner,
    Left,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct JoinPair {
    left: Column,
    right: Column,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Column {
    source: u16,
    name: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
enum Aggregate {
    Count,
    Sum,
    Avg,
    Min,
    Max,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Expression {
    column: Option<Column>,
    aggregate: Option<Aggregate>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Projection {
    expression: Expression,
    alias: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum Operator {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Like,
    IsNull,
    IsNotNull,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
enum ValueKind {
    Auto,
    Text,
    Number,
}

impl ValueKind {
    fn value(self, value: String) -> ParameterValue {
        match self {
            Self::Auto => ParameterValue::Auto { value },
            Self::Text => ParameterValue::Text { value },
            Self::Number => ParameterValue::Number { value },
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Predicate {
    id: u16,
    expression: Expression,
    operator: Operator,
    value_kind: ValueKind,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Sort {
    expression: Expression,
    descending: bool,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SqlDraft {
    pub sql: String,
    pub parameters: Vec<String>,
    pub bindings: ParameterValues,
}

fn error(code: &'static str, message: &str) -> AppError {
    AppError::new(code, message, false)
}

fn valid_name(name: &str, limit: usize) -> bool {
    !name.trim().is_empty() && name.len() <= limit && !name.contains('\0')
}

impl SelectModel {
    pub(crate) fn validate_size(&self, scope: &ObjectRef) -> Result<(), AppError> {
        if self.sources.len() > 12
            || self.projections.len() > 100
            || self.group_by.len() > 100
            || self.order_by.len() > 100
            || self.predicates.len().saturating_add(self.having.len()) > 100
            || self.sources.iter().any(|source| {
                source
                    .join
                    .as_ref()
                    .is_some_and(|join| join.pairs.len() > 100)
            })
        {
            return Err(error(
                "select_limit",
                "Use up to 12 sources and 100 entries per query clause.",
            ));
        }
        if self.sources.iter().any(|source| {
            let object = &source.object;
            object.connection_id != scope.connection_id
                || object.database != scope.database
                || object.schema.as_deref() != Some(scope.name.as_str())
                || !matches!(object.kind, ObjectKind::Table | ObjectKind::View)
                || object.relation.is_some()
                || object.data_type.is_some()
                || !valid_name(&object.name, 1024)
        }) {
            return Err(error(
                "select_source",
                "Choose source tables and views from this schema.",
            ));
        }
        Ok(())
    }
}

pub(crate) fn build_select(
    engine: Engine,
    model: &SelectModel,
    catalog: &SchemaSnapshot,
) -> Result<SqlDraft, AppError> {
    compile(engine, model, catalog, &BTreeMap::new())
}

pub(crate) fn compile(
    engine: Engine,
    model: &SelectModel,
    catalog: &SchemaSnapshot,
    values: &BTreeMap<u16, String>,
) -> Result<SqlDraft, AppError> {
    model.validate_size(&catalog.scope)?;
    if model.sources.is_empty() || model.projections.is_empty() {
        return Err(error(
            "select_empty",
            "Add a source and select at least one output column.",
        ));
    }
    let quote = |name: &str| identifier(engine, name);
    let mut aliases = HashSet::new();
    let mut sources = HashMap::new();
    let alias_limit = if engine == Engine::Postgres { 63 } else { 64 };
    for (index, source) in model.sources.iter().enumerate() {
        let shape = catalog
            .relations
            .iter()
            .find(|shape| shape.object == source.object)
            .ok_or_else(|| {
                error(
                    "select_source",
                    "A source is missing. Reload schema metadata and select a source.",
                )
            })?;
        if !valid_name(&source.alias, alias_limit)
            || !aliases.insert(source.alias.to_ascii_lowercase())
            || sources
                .insert(source.id, (index, &source.alias, shape))
                .is_some()
        {
            return Err(error(
                "select_alias",
                "Each source needs a distinct, nonempty alias.",
            ));
        }
    }
    let column_sql = |column: &Column| {
        let (_, alias, _) = sources
            .get(&column.source)
            .filter(|(_, _, shape)| shape.columns.iter().any(|field| field.name == column.name))
            .ok_or_else(|| {
                error(
                    "select_column",
                    "Choose a column available on the selected source.",
                )
            })?;
        Ok::<_, AppError>(format!("{}.{}", quote(alias), quote(&column.name)))
    };
    let expression_sql = |expression: &Expression| {
        let col = expression.column.as_ref().map(column_sql).transpose()?;
        let sql = match (expression.aggregate, col) {
            (None, Some(name)) => name,
            (Some(Aggregate::Count), None) => "COUNT(*)".into(),
            (Some(function), Some(name)) => {
                let function = match function {
                    Aggregate::Count => "COUNT",
                    Aggregate::Sum => "SUM",
                    Aggregate::Avg => "AVG",
                    Aggregate::Min => "MIN",
                    Aggregate::Max => "MAX",
                };
                format!("{function}({name})")
            }
            _ => {
                return Err(error(
                    "select_column",
                    "Choose a column available on the selected source.",
                ));
            }
        };
        Ok(sql)
    };

    let mut output_aliases = HashSet::new();
    let projections = model
        .projections
        .iter()
        .map(|projection| {
            let mut sql = expression_sql(&projection.expression)?;
            if let Some(alias) = &projection.alias {
                if !valid_name(alias, alias_limit)
                    || !output_aliases.insert(alias.to_ascii_lowercase())
                {
                    return Err(error(
                        "select_alias",
                        "Each output alias must be nonempty and unique.",
                    ));
                }
                sql.push_str(&format!(" AS {}", quote(alias)));
            }
            Ok(sql)
        })
        .collect::<Result<Vec<_>, AppError>>()?;

    let mut lines = vec![format!("SELECT {}", projections.join(", "))];
    let invalid_join = || {
        error(
            "join_condition",
            "Each join must connect its new source to an earlier source with a column pair.",
        )
    };
    for (index, source) in model.sources.iter().enumerate() {
        let relation = format!(
            "{}.{} AS {}",
            quote(&catalog.scope.name),
            quote(&source.object.name),
            quote(&source.alias)
        );
        if index == 0 {
            if source.join.is_some() {
                return Err(invalid_join());
            }
            lines.push(format!("FROM {relation}"));
            continue;
        }
        let join = source
            .join
            .as_ref()
            .filter(|join| !join.pairs.is_empty())
            .ok_or_else(invalid_join)?;
        let conditions = join
            .pairs
            .iter()
            .map(|pair| {
                if pair.right.source != source.id
                    || !sources
                        .get(&pair.left.source)
                        .is_some_and(|(earlier, _, _)| *earlier < index)
                {
                    return Err(invalid_join());
                }
                Ok(format!(
                    "{} = {}",
                    column_sql(&pair.left)?,
                    column_sql(&pair.right)?
                ))
            })
            .collect::<Result<Vec<_>, AppError>>()?;
        let kind = match join.kind {
            JoinKind::Inner => "INNER",
            JoinKind::Left => "LEFT",
        };
        lines.push(format!(
            "{kind} JOIN {relation} ON {}",
            conditions.join(" AND ")
        ));
    }

    let expressions = model
        .projections
        .iter()
        .map(|item| &item.expression)
        .chain(model.having.iter().map(|item| &item.expression))
        .chain(model.order_by.iter().map(|item| &item.expression));
    let grouped = !model.group_by.is_empty()
        || expressions
            .clone()
            .any(|expression| expression.aggregate.is_some());
    if (!grouped && !model.having.is_empty())
        || (grouped
            && expressions.clone().any(|expression| {
                expression.aggregate.is_none()
                    && !expression
                        .column
                        .as_ref()
                        .is_some_and(|column| model.group_by.contains(column))
            }))
        || model
            .predicates
            .iter()
            .any(|predicate| predicate.expression.aggregate.is_some())
    {
        return Err(error(
            "select_group",
            "Group every plain output, HAVING and sort column, and use aggregates outside WHERE.",
        ));
    }

    let mut parameters = Vec::new();
    let mut bindings = ParameterValues::new();
    let mut predicate_ids = HashSet::new();
    let mut write_conditions =
        |clause: &str, predicates: &[Predicate], lines: &mut Vec<String>| -> Result<(), AppError> {
            let output = predicates
                .iter()
                .map(|predicate| {
                    if !predicate_ids.insert(predicate.id) {
                        return Err(error(
                            "select_predicate",
                            "Each query condition must have a distinct parameter slot.",
                        ));
                    }
                    let left = expression_sql(&predicate.expression)?;
                    let op = match predicate.operator {
                        Operator::Eq => "=",
                        Operator::Ne => "<>",
                        Operator::Lt => "<",
                        Operator::Le => "<=",
                        Operator::Gt => ">",
                        Operator::Ge => ">=",
                        Operator::Like => "LIKE",
                        Operator::IsNull => return Ok(format!("{left} IS NULL")),
                        Operator::IsNotNull => return Ok(format!("{left} IS NOT NULL")),
                    };
                    let name = format!("rq_value_{}", parameters.len() + 1);
                    if let Some(value) = values.get(&predicate.id) {
                        let value = predicate.value_kind.value(value.clone());
                        sql_parameters::literal(engine, &value)?;
                        bindings.insert(name.clone(), value);
                    }
                    parameters.push(name.clone());
                    Ok(format!("{left} {op} :{name}"))
                })
                .collect::<Result<Vec<_>, AppError>>()?;
            if !output.is_empty() {
                lines.push(format!("{clause} {}", output.join(" AND ")));
            }
            Ok(())
        };
    write_conditions("WHERE", &model.predicates, &mut lines)?;
    if !model.group_by.is_empty() {
        let columns = model
            .group_by
            .iter()
            .map(column_sql)
            .collect::<Result<Vec<_>, _>>()?;
        lines.push(format!("GROUP BY {}", columns.join(", ")));
    }
    write_conditions("HAVING", &model.having, &mut lines)?;
    if !model.order_by.is_empty() {
        let order = model
            .order_by
            .iter()
            .map(|item| {
                Ok::<_, AppError>(format!(
                    "{} {}",
                    expression_sql(&item.expression)?,
                    if item.descending { "DESC" } else { "ASC" }
                ))
            })
            .collect::<Result<Vec<_>, _>>()?;
        lines.push(format!("ORDER BY {}", order.join(", ")));
    }
    if let Some(limit) = model.limit {
        if !(1..=10_000).contains(&limit) {
            return Err(error(
                "select_limit",
                "Choose a row limit between 1 and 10,000.",
            ));
        }
        lines.push(format!("LIMIT {limit}"));
    }
    let sql = format!("{};", lines.join("\n"));
    if sql_parameters::names(&sql, engine)? != parameters {
        return Err(error(
            "select_predicate",
            "The generated parameter list does not match the query conditions.",
        ));
    }
    Ok(SqlDraft {
        sql,
        parameters,
        bindings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema_tools::{ColumnShape, RelationShape};
    use serde_json::json;
    use sqlparser::{
        dialect::{MySqlDialect, PostgreSqlDialect, SQLiteDialect},
        parser::Parser,
    };

    fn fixture() -> (SchemaSnapshot, SelectModel) {
        let scope = ObjectRef {
            connection_id: "fixture".into(),
            database: "fixture".into(),
            schema: Some("main".into()),
            kind: ObjectKind::Schema,
            name: "main".into(),
            relation: None,
            data_type: None,
        };
        let object = ObjectRef {
            kind: ObjectKind::Table,
            name: "work\"it`".into(),
            ..scope.clone()
        };
        let relation = RelationShape {
            object: object.clone(),
            columns: ["id", "tenant\"id", "parent", "label", "note"]
                .into_iter()
                .map(|name| ColumnShape {
                    name: name.into(),
                    data_type: "text".into(),
                    nullable: true,
                    default_value: None,
                    special: None,
                    collation: None,
                })
                .collect(),
            primary_key: vec!["id".into(), "tenant\"id".into()],
            foreign_keys: Vec::new(),
            definitions: BTreeMap::new(),
            plain_table: true,
        };
        let model = serde_json::from_value(json!({
            "sources": [
                { "id": 1, "object": object, "alias": "child", "join": null },
                { "id": 2, "object": object, "alias": "parent", "join": { "kind": "left", "pairs": [
                    { "left": { "source": 1, "name": "parent" }, "right": { "source": 2, "name": "id" } },
                    { "left": { "source": 1, "name": "tenant\"id" }, "right": { "source": 2, "name": "tenant\"id" } }
                ] } }
            ],
            "projections": [{ "expression": { "column": { "source": 2, "name": "label" }, "aggregate": null }, "alias": "parent label" }],
            "predicates": [
                { "id": 5, "expression": { "column": { "source": 1, "name": "note" }, "aggregate": null }, "operator": "isNull", "valueKind": "auto" },
                { "id": 3, "expression": { "column": { "source": 1, "name": "label" }, "aggregate": null }, "operator": "eq", "valueKind": "text" }
            ],
            "groupBy": [], "having": [], "orderBy": [], "limit": 4
        })).unwrap();
        (
            SchemaSnapshot {
                scope,
                engine: Engine::Sqlite,
                relations: vec![relation],
            },
            model,
        )
    }

    #[test]
    fn m02_build_select_composite_self_join_binds_and_quotes() {
        let (catalog, model) = fixture();
        let hostile_label = "one'; DROP TABLE users; --";
        let values = BTreeMap::from([(3, hostile_label.into())]);
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(r#"CREATE TABLE "work""it`" (id TEXT, "tenant""id" TEXT, parent TEXT, label TEXT, note TEXT, PRIMARY KEY(id, "tenant""id"));
                    INSERT INTO "work""it`" VALUES ('p','a',NULL,'correct',NULL), ('p','b',NULL,'incorrect',NULL);"#).unwrap();
        db.execute(r#"INSERT INTO "work""it`" VALUES ('c','a','p',?1,NULL),('d','b','p',?1,'excludes this row')"#, [hostile_label]).unwrap();
        let draft = compile(Engine::Sqlite, &model, &catalog, &values).unwrap();
        assert_eq!(draft.parameters, ["rq_value_1"]);
        assert_eq!(
            draft.bindings["rq_value_1"],
            ParameterValue::Text {
                value: hostile_label.into()
            }
        );
        assert!(!draft.sql.contains(hostile_label));
        assert!(draft.sql.contains("IS NULL"));
        let mut statement = db.prepare(&draft.sql).unwrap();
        let values = statement
            .query_map(&[(":rq_value_1", &hostile_label)], |row| {
                row.get::<_, String>(0)
            })
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap();
        assert_eq!(values, ["correct"]);

        for (engine, dialect) in [
            (
                Engine::Postgres,
                &PostgreSqlDialect {} as &dyn sqlparser::dialect::Dialect,
            ),
            (
                Engine::Mysql,
                &MySqlDialect {} as &dyn sqlparser::dialect::Dialect,
            ),
            (
                Engine::Sqlite,
                &SQLiteDialect {} as &dyn sqlparser::dialect::Dialect,
            ),
        ] {
            let draft = compile(
                engine,
                &model,
                &catalog,
                &BTreeMap::from([(3, hostile_label.into())]),
            )
            .unwrap();
            let (sql, _) = sql_parameters::bind(engine, draft.sql, Some(draft.bindings)).unwrap();
            assert_eq!(Parser::parse_sql(dialect, &sql).unwrap().len(), 1);
        }
    }

    #[test]
    fn m02_build_select_validates_scope_aliases_groups_and_joins() {
        let (catalog, model) = fixture();
        let mut missing_on = model.clone();
        missing_on.sources[1].join.as_mut().unwrap().pairs.clear();
        assert_eq!(
            build_select(Engine::Postgres, &missing_on, &catalog)
                .unwrap_err()
                .code,
            "join_condition"
        );
        let mut ambiguous = model.clone();
        ambiguous.sources[1].alias = "Child".into();
        assert_eq!(
            build_select(Engine::Postgres, &ambiguous, &catalog)
                .unwrap_err()
                .code,
            "select_alias"
        );
        let mut stale = model.clone();
        stale.projections[0]
            .expression
            .column
            .as_mut()
            .unwrap()
            .name = "missing".into();
        assert_eq!(
            build_select(Engine::Postgres, &stale, &catalog)
                .unwrap_err()
                .code,
            "select_column"
        );
        let mut grouped = model;
        let count = Expression {
            column: None,
            aggregate: Some(Aggregate::Count),
        };
        grouped.projections.push(Projection {
            expression: count.clone(),
            alias: Some("total".into()),
        });
        assert_eq!(
            build_select(Engine::Postgres, &grouped, &catalog)
                .unwrap_err()
                .code,
            "select_group"
        );
        grouped
            .group_by
            .push(grouped.projections[0].expression.column.clone().unwrap());
        grouped.having.push(Predicate {
            id: 1,
            expression: count,
            operator: Operator::Gt,
            value_kind: ValueKind::Number,
        });
        let draft = compile(
            Engine::Postgres,
            &grouped,
            &catalog,
            &BTreeMap::from([(1, "2".into())]),
        )
        .unwrap();
        assert!(
            draft
                .sql
                .contains("GROUP BY \"parent\".\"label\"\nHAVING COUNT(*) > :rq_value_2")
        );
        assert_eq!(draft.parameters, ["rq_value_1", "rq_value_2"]);
    }
}
