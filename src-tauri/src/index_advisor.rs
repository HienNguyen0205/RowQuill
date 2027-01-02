use crate::{
    catalog::{ObjectKind, ObjectRef},
    profiles::Engine,
    schema_tools::RelationShape,
    sql_assist::dialect,
    table_designer::{index_sql, safe_name},
};
use serde::{Deserialize, Serialize};
use sqlparser::{
    ast::{
        BinaryOperator, Expr, Ident, JoinConstraint, JoinOperator, SetExpr, Statement, TableFactor,
        Value,
    },
    parser::Parser,
};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexShape {
    pub name: String,
    pub columns: Vec<String>,
    pub unique: bool,
    pub primary: bool,
    pub constraint: bool,
    pub simple: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdviceRequest {
    pub connection_id: String,
    pub engine: Engine,
    pub sql: String,
    pub plan: AdvicePlan,
}

#[derive(Debug, Deserialize)]
pub struct AdvicePlan {
    pub root: AdviceNode,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdviceNode {
    node_type: String,
    relation_name: Option<String>,
    schema_name: Option<String>,
    alias: Option<String>,
    scan_relation: Option<String>,
    index_name: Option<String>,
    total_cost: Option<f64>,
    #[serde(default)]
    children: Vec<AdviceNode>,
}

#[derive(Debug, Default, Serialize)]
pub struct AdviceReport {
    pub candidates: Vec<IndexAdvice>,
    pub limitations: Vec<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexAdvice {
    pub table: ObjectRef,
    pub columns: Vec<String>,
    pub predicate_columns: Vec<Predicate>,
    pub scan: String,
    pub total_cost: Option<f64>,
    pub indexes: Vec<IndexShape>,
    pub benefit: &'static str,
    pub write_cost: &'static str,
    pub sql: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Predicate {
    pub column: String,
    pub kind: &'static str,
}

#[derive(Debug)]
struct Source {
    schema: Option<String>,
    table: String,
    alias: String,
}

#[derive(Debug)]
pub struct PlanEvidence {
    pub schema: String,
    pub table: String,
    pub scan: String,
    pub total_cost: Option<f64>,
    pub predicates: Vec<Predicate>,
}

fn sql_ident(engine: Engine, ident: &Ident) -> String {
    if engine == Engine::Postgres && ident.quote_style.is_none() {
        ident.value.to_ascii_lowercase()
    } else {
        ident.value.clone()
    }
}

fn matches(engine: Engine, a: &str, b: &str) -> bool {
    a == b || (engine == Engine::Sqlite && a.eq_ignore_ascii_case(b))
}

fn table_source(engine: Engine, factor: &TableFactor) -> Option<Source> {
    let TableFactor::Table {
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
        ..
    } = factor
    else {
        return None;
    };
    if !(with_hints.is_empty() && partitions.is_empty() && index_directives.is_empty()) {
        return None;
    }
    if alias
        .as_ref()
        .is_some_and(|alias| !alias.columns.is_empty())
    {
        return None;
    }
    let parts = name
        .0
        .iter()
        .map(|part| part.as_ident().map(|ident| sql_ident(engine, ident)))
        .collect::<Option<Vec<_>>>()?;
    let (schema, table) = match parts.as_slice() {
        [table] => (None, table.clone()),
        [schema, table] => (Some(schema.clone()), table.clone()),
        _ => return None,
    };
    let alias = alias
        .as_ref()
        .map_or_else(|| table.clone(), |alias| sql_ident(engine, &alias.name));
    Some(Source {
        schema,
        table,
        alias,
    })
}

fn simple_select(engine: Engine, sql: &str) -> Option<(Vec<Source>, Vec<Expr>)> {
    if sql.len() > 1024 * 1024 {
        return None;
    }
    let mut statements = Parser::parse_sql(dialect(engine), sql).ok()?;
    if statements.len() != 1 {
        return None;
    }
    let Statement::Query(query) = statements.pop()? else {
        return None;
    };
    if query.with.is_some() {
        return None;
    }
    let SetExpr::Select(select) = *query.body else {
        return None;
    };
    if select.into.is_some() || select.from.len() != 1 {
        return None;
    }
    let mut from = select.from.into_iter().next()?;
    if from.joins.len() > 11 {
        return None;
    }
    let mut sources = vec![table_source(engine, &from.relation)?];
    let mut conditions: Vec<_> = select.selection.into_iter().collect();
    for join in from.joins.drain(..) {
        let constraint = match join.join_operator {
            JoinOperator::Join(constraint)
            | JoinOperator::Inner(constraint)
            | JoinOperator::Left(constraint)
            | JoinOperator::LeftOuter(constraint) => constraint,
            _ => return None,
        };
        let JoinConstraint::On(condition) = constraint else {
            return None;
        };
        sources.push(table_source(engine, &join.relation)?);
        conditions.push(condition);
    }
    Some((sources, conditions))
}

fn predicate_column(expr: &Expr, engine: Engine, sources: &[Source]) -> Option<(usize, String)> {
    match expr {
        Expr::Nested(inner) => predicate_column(inner, engine, sources),
        Expr::Identifier(ident) if sources.len() == 1 => Some((0, sql_ident(engine, ident))),
        Expr::CompoundIdentifier(parts) => {
            let [alias, column] = parts.as_slice() else {
                return None;
            };
            let alias = sql_ident(engine, alias);
            let mut matching = sources
                .iter()
                .enumerate()
                .filter(|(_, source)| matches(engine, &source.alias, &alias));
            let (index, _) = matching.next()?;
            if matching.next().is_some() {
                return None;
            }
            Some((index, sql_ident(engine, column)))
        }
        _ => None,
    }
}

fn predicates(
    expr: &Expr,
    engine: Engine,
    sources: &[Source],
    found: &mut Vec<(usize, Predicate)>,
) {
    let literal =
        |expr: &Expr| matches!(expr, Expr::Value(value) if !matches!(value.value, Value::Null));
    let item = |expr| predicate_column(expr, engine, sources);
    match expr {
        Expr::Nested(inner) => predicates(inner, engine, sources, found),
        Expr::BinaryOp {
            left,
            op: BinaryOperator::And,
            right,
        } => {
            predicates(left, engine, sources, found);
            predicates(right, engine, sources, found);
        }
        Expr::BinaryOp { left, op, right } => {
            let kind = match op {
                BinaryOperator::Eq => "Equality",
                BinaryOperator::Lt
                | BinaryOperator::LtEq
                | BinaryOperator::Gt
                | BinaryOperator::GtEq => "Range",
                _ => return,
            };
            let left_col = item(left);
            let right_col = item(right);
            let mut push = |(index, column), kind| found.push((index, Predicate { column, kind }));
            match (left_col, right_col) {
                (Some(column), None) if literal(right) => push(column, kind),
                (None, Some(column)) if literal(left) => push(column, kind),
                (Some(a), Some(b)) if a.0 != b.0 && *op == BinaryOperator::Eq => {
                    push(a, "Join equality");
                    push(b, "Join equality");
                }
                _ => (),
            }
        }
        Expr::IsNull(inner) => {
            if let Some((index, column)) = item(inner) {
                found.push((
                    index,
                    Predicate {
                        column,
                        kind: "Equality",
                    },
                ));
            }
        }
        _ => (),
    }
}

fn scans<'a>(node: &'a AdviceNode, engine: Engine, output: &mut Vec<&'a AdviceNode>) {
    let full_scan = match engine {
        Engine::Postgres => node.node_type == "Seq Scan" && node.relation_name.is_some(),
        _ => node.scan_relation.is_some(),
    };
    if full_scan && node.index_name.is_none() {
        output.push(node);
    }
    for child in &node.children {
        scans(child, engine, output);
    }
}

pub fn extract(request: &AdviceRequest, database: &str) -> Result<Vec<PlanEvidence>, &'static str> {
    let engine = request.engine;
    let Some((sources, conditions)) = simple_select(engine, &request.sql) else {
        return Err("Advice requires a SELECT with directly resolvable tables and predicates.");
    };
    let mut scan_nodes = Vec::new();
    scans(&request.plan.root, engine, &mut scan_nodes);
    if scan_nodes.is_empty() {
        return Err("The selected plan contains no supported full table scan.");
    }
    let mut found = Vec::new();
    for condition in conditions {
        predicates(&condition, engine, &sources, &mut found);
    }
    let mut evidence = Vec::new();
    for (index, source) in sources.iter().enumerate() {
        let matching: Vec<_> = scan_nodes
            .iter()
            .copied()
            .filter(|node| {
                if engine == Engine::Postgres {
                    node.relation_name.as_deref() == Some(&source.table)
                        && node
                            .alias
                            .as_deref()
                            .is_none_or(|alias| matches(engine, alias, &source.alias))
                } else {
                    node.scan_relation
                        .as_deref()
                        .is_some_and(|alias| matches(engine, alias, &source.alias))
                }
            })
            .collect();
        let [node] = matching.as_slice() else {
            continue;
        };
        let engine_schema = match engine {
            Engine::Postgres => match node.schema_name.as_deref() {
                Some(schema) => schema,
                None => continue,
            },
            Engine::Mysql => database,
            Engine::Sqlite => "main",
        };
        if source
            .schema
            .as_deref()
            .is_some_and(|schema| !matches(engine, engine_schema, schema))
            || !safe_name(engine, engine_schema)
            || !safe_name(engine, &source.table)
        {
            continue;
        }
        let selected: Vec<_> = found
            .iter()
            .filter(|(source, _)| *source == index)
            .map(|(_, predicate)| predicate.clone())
            .collect();
        if selected.is_empty() {
            continue;
        }
        evidence.push(PlanEvidence {
            schema: engine_schema.to_owned(),
            table: source.table.clone(),
            scan: node.node_type.clone(),
            total_cost: (engine != Engine::Sqlite)
                .then_some(node.total_cost)
                .flatten(),
            predicates: selected,
        });
    }
    if evidence.is_empty() {
        return Err("The selected scan could not be matched to a table and a simple predicate.");
    }
    Ok(evidence)
}

pub fn advise_indexes(
    plan: &PlanEvidence,
    relation: &RelationShape,
    indexes: &[IndexShape],
    engine: Engine,
) -> Result<Option<IndexAdvice>, &'static str> {
    if relation.object.kind != ObjectKind::Table || !relation.plain_table {
        return Err("The scanned relation is not a supported table.");
    }
    let mut predicates = plan.predicates.clone();
    predicates.sort_by_key(|predicate| predicate.kind == "Range");
    let mut names = BTreeSet::new();
    let mut columns = Vec::new();
    let mut selected = Vec::new();
    for predicate in predicates {
        let Some(column) = relation
            .columns
            .iter()
            .find(|column| matches(engine, &column.name, &predicate.column))
        else {
            return Err("The catalog no longer has a column used by the selected plan.");
        };
        if column.collation.is_some() && engine != Engine::Mysql {
            return Err("A predicate uses a column with a nondefault collation.");
        }
        if names.insert(column.name.clone()) {
            columns.push(column.name.clone());
            selected.push(predicate);
            if selected.last().is_some_and(|item| item.kind == "Range") || columns.len() == 4 {
                break;
            }
        }
    }
    if columns.is_empty() {
        return Ok(None);
    }
    let primary_covers = relation.primary_key.starts_with(&columns)
        && (engine != Engine::Postgres
            || indexes.iter().any(|index| index.primary && index.simple));
    let equality_count = selected
        .iter()
        .take_while(|predicate| predicate.kind != "Range")
        .count();
    let covers = |existing: &[String]| {
        existing.get(..columns.len()).is_some_and(|prefix| {
            // The equality columns can be used in any order before the range.
            prefix[..equality_count]
                .iter()
                .all(|column| columns[..equality_count].contains(column))
                && prefix[equality_count..] == columns[equality_count..]
        })
    };
    if primary_covers
        || indexes
            .iter()
            .any(|index| index.simple && covers(&index.columns))
    {
        return Ok(None);
    }
    if indexes.iter().any(|index| {
        !index.simple
            && (index.columns.first().is_none_or(String::is_empty) || covers(&index.columns))
    }) {
        return Err(
            "A partial, expression, or other nonstandard index could overlap this candidate.",
        );
    }
    let cleaned = |value: &str| {
        value
            .chars()
            .filter(|ch| ch.is_ascii_alphanumeric() || *ch == '_')
            .take(20)
            .collect::<String>()
    };
    let base = format!("rq_{}_{}_idx", cleaned(&plan.table), cleaned(&columns[0]));
    let name = (0..257)
        .map(|index| {
            if index == 0 {
                base.clone()
            } else {
                format!("{base}_{index}")
            }
        })
        .find(|name| {
            !indexes
                .iter()
                .any(|index| index.name.eq_ignore_ascii_case(name))
        })
        .ok_or("No unused index name was found.")?;
    Ok(Some(IndexAdvice {
        table: relation.object.clone(),
        sql: index_sql(engine, &plan.schema, &relation.object.name, &name, &columns),
        columns,
        predicate_columns: selected,
        scan: plan.scan.clone(),
        total_cost: plan.total_cost,
        indexes: indexes.to_vec(),
        benefit: "An index could let the planner look up matching rows without scanning the full table.",
        write_cost: "The index uses storage and adds maintenance to inserts, deletes, and updates.",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema_tools::ColumnShape;
    use serde_json::json;
    use std::collections::BTreeMap;

    fn request(sql: &str, engine: Engine) -> AdviceRequest {
        let root = match engine {
            Engine::Postgres => {
                json!({ "nodeType": "Seq Scan", "relationName": "orders", "schemaName": "sales", "alias": "o", "totalCost": 42 })
            }
            Engine::Sqlite => json!({ "nodeType": "SCAN o", "scanRelation": "o" }),
            Engine::Mysql => {
                json!({ "nodeType": "Table scan on o", "scanRelation": "o", "totalCost": 30 })
            }
        };
        serde_json::from_value(json!({ "connectionId": "fixture", "engine": engine, "sql": sql, "plan": { "root": root } })).unwrap()
    }

    fn relation(schema: &str) -> RelationShape {
        RelationShape {
            object: ObjectRef {
                kind: ObjectKind::Table,
                connection_id: "fixture".into(),
                database: "sales".into(),
                schema: Some(schema.into()),
                name: "orders".into(),
                relation: None,
                data_type: None,
            },
            columns: ["customer_id", "created_at"]
                .into_iter()
                .map(|name| ColumnShape {
                    name: name.into(),
                    data_type: "INTEGER".into(),
                    nullable: false,
                    default_value: None,
                    collation: None,
                    special: None,
                })
                .collect(),
            primary_key: vec![],
            foreign_keys: vec![],
            definitions: BTreeMap::new(),
            plain_table: true,
        }
    }

    #[test]
    fn m04_advise_indexes_requires_a_resolved_predicate_and_suppresses_covering_prefix() {
        let request = request(
            "SELECT * FROM sales.orders AS o WHERE o.customer_id = 7",
            Engine::Postgres,
        );
        let evidence = extract(&request, "sales").unwrap();
        let table = relation("sales");
        let advice = advise_indexes(&evidence[0], &table, &[], Engine::Postgres)
            .unwrap()
            .unwrap();
        assert_eq!(advice.columns, ["customer_id"]);
        assert_eq!(advice.total_cost, Some(42.));
        assert_eq!(
            advice.sql,
            "CREATE INDEX \"rq_orders_customer_id_idx\" ON \"sales\".\"orders\" (\"customer_id\");"
        );

        let mut existing = IndexShape {
            name: "covering".into(),
            columns: vec!["customer_id".into(), "created_at".into()],
            simple: true,
            unique: false,
            constraint: false,
            primary: false,
        };
        assert!(
            advise_indexes(&evidence[0], &table, &[existing.clone()], Engine::Postgres)
                .unwrap()
                .is_none()
        );
        existing.simple = false;
        assert!(
            advise_indexes(&evidence[0], &table, &[existing], Engine::Postgres)
                .unwrap_err()
                .contains("partial")
        );
    }

    #[test]
    fn m04_advise_indexes_puts_equality_before_range_and_keeps_sqlite_cost_absent() {
        let engine = Engine::Sqlite;
        let request = request(
            "SELECT * FROM orders AS o WHERE o.created_at > 100 AND o.customer_id = 7",
            engine,
        );
        let evidence = extract(&request, "database").unwrap();
        let advice = advise_indexes(&evidence[0], &relation("main"), &[], engine)
            .unwrap()
            .unwrap();
        assert_eq!(advice.columns, ["customer_id", "created_at"]);
        assert_eq!(advice.total_cost, None);
        assert!(advice.sql.starts_with("CREATE INDEX \"main\".\"rq_"));
    }

    #[test]
    fn m04_advise_indexes_rejects_unmatched_sources_and_expression_predicates() {
        for query in [
            "SELECT * FROM sales.clients AS o WHERE o.customer_id = 7",
            "SELECT * FROM sales.orders AS o WHERE o.customer_id + 1 = 7",
            "SELECT * FROM sales.orders AS o WHERE o.customer_id = 7 OR o.created_at > 100",
        ] {
            assert!(
                extract(&request(query, Engine::Postgres), "sales").is_err(),
                "{query}"
            );
        }
    }
}
