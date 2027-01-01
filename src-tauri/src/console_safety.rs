use crate::{error::AppError, profiles::Engine, sql_assist::dialect};
use sqlparser::{
    ast::{Expr, Query, Select, Statement, Value, Visit, Visitor},
    parser::Parser,
};
use std::ops::ControlFlow;

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Risk {
    UpdateWithoutWhere,
    DeleteWithoutWhere,
    Drop,
    Truncate,
    Unverified,
}

fn parse(engine: Engine, sql: &str) -> Option<Vec<Statement>> {
    if !known_lexing(engine, sql) {
        return None;
    }
    Parser::parse_sql(dialect(engine), sql).ok()
}

pub(crate) fn known_lexing(engine: Engine, sql: &str) -> bool {
    // The live string mode can differ from the parser's dialect defaults.
    if engine != Engine::Sqlite && (sql.contains("\\'") || sql.contains("\\\"")) {
        return false;
    }
    // MySQL's parser can expand executable comments regardless of server version.
    // A WHERE inside one may be skipped by the actual server.
    if engine == Engine::Mysql && sql.contains("/*!") {
        return false;
    }
    true
}

fn executes_explain(statement: &Statement) -> bool {
    let Statement::Explain {
        analyze, options, ..
    } = statement
    else {
        return false;
    };
    *analyze || options.iter().flatten().any(|option| {
        option.name.value.eq_ignore_ascii_case("analyze")
            && !matches!(&option.arg, Some(Expr::Value(value)) if value.value == Value::Boolean(false))
    })
}

#[cfg(any(feature = "desktop", test))]
pub(crate) fn risks(engine: Engine, sql: &str) -> Vec<Risk> {
    let Some(statements) = parse(engine, sql) else {
        return vec![Risk::Unverified];
    };
    let mut visitor = ProductionRisks::default();
    let _ = statements.visit(&mut visitor);
    visitor.risks
}

pub(crate) fn parsed_risks(engine: Engine, sql: &str, statement: &Statement) -> Vec<Risk> {
    if !known_lexing(engine, sql) {
        return vec![Risk::Unverified];
    }
    let mut visitor = ProductionRisks::default();
    let _ = statement.visit(&mut visitor);
    visitor.risks
}

#[cfg(any(feature = "desktop", test))]
pub(crate) fn require_production_confirmation(
    engine: Engine,
    environment: crate::profiles::Environment,
    sql: &str,
    confirmed: bool,
) -> Result<(), AppError> {
    if !confirmed
        && environment == crate::profiles::Environment::Production
        && !risks(engine, sql).is_empty()
    {
        return Err(AppError::new(
            "production_confirmation_required",
            "Confirm this potentially destructive SQL before running it on production.",
            false,
        ));
    }
    Ok(())
}

#[derive(Default)]
struct ProductionRisks {
    risks: Vec<Risk>,
    plan_depth: usize,
}

impl Visitor for ProductionRisks {
    type Break = ();

    fn pre_visit_statement(&mut self, statement: &Statement) -> ControlFlow<()> {
        if self.plan_depth > 0
            || (matches!(statement, Statement::Explain { .. }) && !executes_explain(statement))
        {
            self.plan_depth += 1;
            return ControlFlow::Continue(());
        }
        let risk = match statement {
            Statement::Update(update) if update.selection.is_none() => Risk::UpdateWithoutWhere,
            Statement::Delete(delete) if delete.selection.is_none() => Risk::DeleteWithoutWhere,
            Statement::Truncate(_) => Risk::Truncate,
            Statement::AlterTable(table)
                if table.operations.iter().any(|operation| {
                    use sqlparser::ast::AlterTableOperation::{DropColumn, DropPartitions};
                    matches!(operation, DropColumn { .. } | DropPartitions { .. })
                }) =>
            {
                Risk::Drop
            }
            Statement::Drop { .. }
            | Statement::DropFunction(_)
            | Statement::DropDomain(_)
            | Statement::DropProcedure { .. }
            | Statement::DropSecret { .. }
            | Statement::DropPolicy(_)
            | Statement::DropRule(_)
            | Statement::DropConnector { .. }
            | Statement::DropExtension(_)
            | Statement::DropOperator(_)
            | Statement::DropOperatorFamily(_)
            | Statement::DropOperatorClass(_)
            | Statement::DropTrigger(_) => Risk::Drop,
            _ => return ControlFlow::Continue(()),
        };
        if !self.risks.contains(&risk) {
            self.risks.push(risk);
        }
        ControlFlow::Continue(())
    }

    fn post_visit_statement(&mut self, _: &Statement) -> ControlFlow<()> {
        self.plan_depth = self.plan_depth.saturating_sub(1);
        ControlFlow::Continue(())
    }
}

pub(crate) fn read_only_error() -> AppError {
    AppError::new(
        "console_read_only",
        "This console is read-only. RowQuill cannot confirm that this statement only reads data, so it did not run.",
        false,
    )
}

pub(crate) fn read_only_session_error() -> AppError {
    AppError::new(
        "read_only_session",
        "The read-only transaction could not be maintained. The session was closed.",
        true,
    )
}

pub(crate) fn require_read_only(engine: Engine, sql: &str) -> Result<(), AppError> {
    let statements = parse(engine, sql).ok_or_else(read_only_error)?;
    match statements.visit(&mut ReadOnly) {
        ControlFlow::Continue(()) => Ok(()),
        ControlFlow::Break(()) => Err(read_only_error()),
    }
}

struct ReadOnly;

impl Visitor for ReadOnly {
    type Break = ();

    fn pre_visit_statement(&mut self, statement: &Statement) -> ControlFlow<()> {
        match statement {
            Statement::Query(_)
            | Statement::ExplainTable { .. }
            | Statement::ShowFunctions { .. }
            | Statement::ShowVariable { .. }
            | Statement::ShowStatus { .. }
            | Statement::ShowVariables { .. }
            | Statement::ShowCreate { .. }
            | Statement::ShowColumns { .. }
            | Statement::ShowDatabases { .. }
            | Statement::ShowSchemas { .. }
            | Statement::ShowTables { .. }
            | Statement::ShowViews { .. }
            | Statement::ShowCollation { .. } => ControlFlow::Continue(()),
            Statement::Explain { .. } if !executes_explain(statement) => ControlFlow::Continue(()),
            _ => ControlFlow::Break(()),
        }
    }

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
        if query.locks.is_empty() {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        }
    }

    fn pre_visit_select(&mut self, select: &Select) -> ControlFlow<()> {
        if select.into.is_none() {
            ControlFlow::Continue(())
        } else {
            ControlFlow::Break(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn production_limits_checks_to_the_actual_statements_and_outer_where() {
        use Risk::*;
        let pg = Engine::Postgres;
        assert_eq!(risks(pg, "SELECT 'DROP TABLE x'; /* DELETE FROM x */"), []);
        assert_eq!(
            risks(pg, "UPDATE items SET n = 1 -- WHERE n = 2"),
            [UpdateWithoutWhere]
        );
        assert_eq!(
            risks(pg, "UPDATE items SET n = (SELECT 1 WHERE true)"),
            [UpdateWithoutWhere]
        );
        assert_eq!(risks(pg, "UPDATE items SET n = 1 WHERE id = 2"), []);
        assert_eq!(
            risks(
                pg,
                "WITH gone AS (DELETE FROM items RETURNING *) SELECT * FROM gone"
            ),
            [DeleteWithoutWhere]
        );
        assert_eq!(
            risks(pg, "SELECT 1; DROP FUNCTION work(); TRUNCATE items"),
            [Drop, Truncate]
        );
        assert_eq!(
            risks(
                pg,
                "ALTER TABLE items ADD COLUMN a int, DROP COLUMN IF EXISTS note"
            ),
            [Drop]
        );
        assert_eq!(risks(pg, "ALTER TABLE items ADD COLUMN a int"), []);
        assert_eq!(risks(Engine::Mysql, "ALTER TABLE items DROP note"), [Drop]);
        assert_eq!(risks(pg, "EXPLAIN DELETE FROM items"), []);
        assert_eq!(
            risks(pg, "EXPLAIN (ANALYZE) DELETE FROM items"),
            [DeleteWithoutWhere]
        );
        assert_eq!(
            risks(Engine::Mysql, "DELETE a FROM a JOIN b ON a.id = b.id"),
            [DeleteWithoutWhere]
        );
        assert_eq!(
            risks(Engine::Mysql, "/*!80000 DROP TABLE x */"),
            [Unverified]
        );
        assert_eq!(
            risks(Engine::Mysql, "UPDATE x SET n = 0 /*!99999 WHERE n = 2 */"),
            [Unverified]
        );
    }

    #[test]
    fn writes_require_confirmation_only_when_the_target_is_production() {
        use crate::profiles::Environment::{Production, Staging};
        let sql = "TRUNCATE items";
        assert!(require_production_confirmation(Engine::Postgres, Staging, sql, false).is_ok());
        assert_eq!(
            require_production_confirmation(Engine::Postgres, Production, sql, false)
                .unwrap_err()
                .code,
            "production_confirmation_required"
        );
        assert!(require_production_confirmation(Engine::Postgres, Production, sql, true).is_ok());
        assert!(
            require_production_confirmation(
                Engine::Postgres,
                Production,
                "DELETE FROM items WHERE id = 1",
                false
            )
            .is_ok()
        );
    }

    #[test]
    fn read_only_rejects_nested_writes_and_session_control() {
        for sql in [
            "UPDATE items SET id = 2 WHERE id = 1",
            "WITH gone AS (DELETE FROM items RETURNING *) SELECT * FROM gone",
            "SELECT 1 INTO new_table",
            "SET default_transaction_read_only = off",
            "BEGIN READ WRITE",
            "COMMIT",
            "SELECT 1; DELETE FROM items",
            "EXPLAIN ANALYZE SELECT 1",
        ] {
            assert_eq!(
                require_read_only(Engine::Postgres, sql).unwrap_err().code,
                "console_read_only",
                "{sql}"
            );
        }
        assert!(
            require_read_only(
                Engine::Postgres,
                "WITH x AS (SELECT 1) SELECT * FROM x; VALUES (2)"
            )
            .is_ok()
        );
        // A valid read that RowQuill cannot check must not be described as a write.
        for (engine, sql) in [
            (Engine::Postgres, "TABLE orders"),
            (
                Engine::Postgres,
                r"SELECT replace(path, '\', '/') FROM files",
            ),
            (Engine::Sqlite, "PRAGMA table_info(items)"),
        ] {
            let error = require_read_only(engine, sql).unwrap_err();
            assert!(error.message.contains("cannot confirm"), "{sql}");
        }
        assert!(require_read_only(Engine::Mysql, "SHOW TABLES").is_ok());
        assert!(
            require_read_only(Engine::Mysql, "SELECT 1 INTO OUTFILE '/tmp/report.txt'").is_err()
        );
        assert!(require_read_only(Engine::Sqlite, "ATTACH DATABASE 'other.db' AS other").is_err());
    }
}
