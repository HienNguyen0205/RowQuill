use crate::{
    console_safety::known_lexing,
    driver::identifier,
    profiles::Engine,
    sql_assist::{ResolvedColumns, dialect},
    sql_ide::{Diagnostic, Edit, Fix, Severity, Source},
};
use sqlparser::{
    ast::{
        Expr, Ident, LimitClause, Query, Select, SelectItem, SetExpr, Spanned, Statement,
        TableFactor, Visit, Visitor,
    },
    tokenizer::{Span, Token, Tokenizer},
};
use std::ops::ControlFlow;

pub(crate) fn findings(
    engine: Engine,
    statement: &Statement,
    source: &Source<'_>,
    relations: &[ResolvedColumns],
) -> Vec<Diagnostic> {
    let mut stars = Stars {
        source,
        issues: Vec::new(),
    };
    let _ = statement.visit(&mut stars);
    let mut issues = stars.issues;
    if !known_lexing(engine, source.sql) {
        return issues;
    }
    let Statement::Query(query) = statement else {
        return issues;
    };
    let SetExpr::Select(select) = query.body.as_ref() else {
        return issues;
    };
    if query.with.is_some()
        || select.into.is_some()
        || !query.locks.is_empty()
        || !query.pipe_operators.is_empty()
    {
        return issues;
    }
    if engine == Engine::Mysql
        && let Some((span, edit)) = canonical_limit(query, source)
        && let Some(mut issue) = source.issues(
            span,
            "limit_offset",
            "Use explicit LIMIT and OFFSET.".into(),
            vec![fix("Convert LIMIT syntax", edit)],
        )
    {
        issue.severity = Severity::Info;
        issues.push(issue);
    }
    if engine != Engine::Postgres {
        return issues;
    }
    let [from] = select.from.as_slice() else {
        return issues;
    };
    if !from.joins.is_empty() {
        return issues;
    }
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
        inheritance: None,
    } = &from.relation
    else {
        return issues;
    };
    if !with_hints.is_empty() || !partitions.is_empty() || !index_directives.is_empty() {
        return issues;
    }
    let Some(table) = name.0.last().and_then(|item| item.as_ident()) else {
        return issues;
    };
    let schema = match name.0.as_slice() {
        [_] => None,
        [schema, _] => schema.as_ident().map(normalized),
        _ => return issues,
    };
    let Some(resolved) = relations
        .iter()
        .find(|item| item.requested_schema == schema && item.relation.name == normalized(table))
    else {
        return issues;
    };
    let columns = &resolved.relation.columns;
    if columns.is_empty()
        || alias
            .as_ref()
            .is_some_and(|alias| !alias.columns.is_empty())
    {
        return issues;
    }
    let qualifier = alias
        .as_ref()
        .map_or_else(|| normalized(table), |alias| normalized(&alias.name));
    for item in &select.projection {
        let span = item.span();
        let Some(projection) = source.edit(span, String::new(), false) else {
            continue;
        };
        if !matches!(
            item,
            SelectItem::Wildcard(_) | SelectItem::QualifiedWildcard(_, _)
        ) {
            continue;
        }
        // Match the original tokens exactly so a wildcard modifier or comment cannot be dropped.
        let Ok(tokens) = Tokenizer::new(dialect(engine), &projection.original).tokenize() else {
            continue;
        };
        let tokens: Vec<_> = tokens
            .iter()
            .filter(|token| {
                !matches!(
                    token,
                    Token::Whitespace(
                        sqlparser::tokenizer::Whitespace::Space
                            | sqlparser::tokenizer::Whitespace::Tab
                            | sqlparser::tokenizer::Whitespace::Newline
                    )
                )
            })
            .collect();
        if !matches!(tokens.as_slice(), [Token::Mul])
            && !matches!(tokens.as_slice(), [Token::Word(word), Token::Period, Token::Mul] if normalized(&Ident { value: word.value.clone(), quote_style: word.quote_style, span: Span::empty() }) == qualifier)
        {
            continue;
        }
        let prefix = identifier(engine, &qualifier);
        let replacement = columns
            .iter()
            .map(|name| format!("{prefix}.{}", identifier(engine, name)))
            .collect::<Vec<_>>()
            .join(", ");
        if let Some(issue) = issues.iter_mut().find(|issue| {
            issue.code == "select_star" && issue.start_utf16 == projection.start_utf16
        }) {
            issue.fixes.push(fix(
                "Expand star",
                Edit {
                    replacement,
                    ..projection
                },
            ));
        }
    }
    if alias.is_none()
        && let Some(edit) = add_alias(source, table, engine, columns)
        && let Some(mut issue) = source.issues(
            table.span,
            "table_alias",
            "Add a table alias.".into(),
            vec![fix("Add table alias", edit)],
        )
    {
        issue.severity = Severity::Info;
        issues.push(issue);
    }
    issues
}

struct Stars<'a> {
    source: &'a Source<'a>,
    issues: Vec<Diagnostic>,
}

impl Visitor for Stars<'_> {
    type Break = ();

    fn pre_visit_select(&mut self, select: &Select) -> ControlFlow<()> {
        for item in &select.projection {
            if matches!(
                item,
                SelectItem::Wildcard(_) | SelectItem::QualifiedWildcard(_, _)
            ) && let Some(issue) = self.source.issues(
                item.span(),
                "select_star",
                "SELECT * includes every visible column.".into(),
                Vec::new(),
            ) {
                self.issues.push(issue);
            }
        }
        ControlFlow::Continue(())
    }
}

fn normalized(ident: &Ident) -> String {
    if ident.quote_style.is_some() {
        ident.value.clone()
    } else {
        ident.value.to_ascii_lowercase()
    }
}

fn fix(label: &str, edit: Edit) -> Fix {
    Fix {
        label: label.into(),
        edits: vec![edit],
    }
}

fn add_alias(
    source: &Source<'_>,
    table: &Ident,
    engine: Engine,
    columns: &[String],
) -> Option<Edit> {
    // Introducing an unused name can capture a whole-row reference. Avoid both names anywhere
    // outside the declaration, including nested queries, qualified wildcards, and lock clauses.
    let old = normalized(table);
    let alias = old
        .chars()
        .next()
        .filter(char::is_ascii_lowercase)
        .map_or_else(|| "t".to_owned(), |ch| ch.to_string());
    if old == alias || columns.contains(&alias) {
        return None;
    }
    let tokens = Tokenizer::new(dialect(engine), source.sql)
        .tokenize_with_location()
        .ok()?;
    if tokens.into_iter().any(|token| match token.token {
        Token::Word(word) if token.span != table.span => {
            word.value.eq_ignore_ascii_case(&old) || word.value.eq_ignore_ascii_case(&alias)
        }
        _ => false,
    }) {
        return None;
    }
    let mut edit = source.edit(table.span, String::new(), true)?;
    edit.replacement = format!("{} AS {}", edit.original, identifier(engine, &alias));
    Some(edit)
}

fn canonical_limit(query: &Query, source: &Source<'_>) -> Option<(Span, Edit)> {
    let LimitClause::OffsetCommaLimit { offset, limit } = query.limit_clause.as_ref()? else {
        return None;
    };
    let numeric = |expr: &Expr| -> Option<String> {
        let edit = source.edit(expr.span(), String::new(), false)?;
        edit.original
            .bytes()
            .all(|byte| byte.is_ascii_digit())
            .then_some(edit.original)
    };
    let first = numeric(offset)?;
    let count = numeric(limit)?;
    let span = offset.span().union(&limit.span());
    let edit = source.edit(span, format!("{count} OFFSET {first}"), false)?;
    let (left, right) = edit.original.split_once(',')?;
    (left.trim() == first && right.trim() == count).then_some((span, edit))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sql_assist::RelationColumns;

    #[test]
    fn e03_code_actions_preserve_count_and_comments_and_use_ordinal_columns() {
        let relations = [ResolvedColumns {
            requested_schema: None,
            relation: RelationColumns {
                schema: "public".into(),
                name: "orders".into(),
                columns: vec!["z".into(), "order".into()],
            },
        }];
        let find = |engine, sql| {
            findings(
                engine,
                &crate::sql_ide::parse(sql, engine).unwrap(),
                &Source::new(sql, 0),
                &relations,
            )
            .into_iter()
            .flat_map(|issue| issue.fixes)
            .collect::<Vec<_>>()
        };
        let limits = find(Engine::Mysql, "SELECT COUNT(*) FROM orders LIMIT 5,10;");
        assert_eq!(limits.len(), 1);
        assert_eq!(limits[0].edits[0].replacement, "10 OFFSET 5");
        assert!(
            find(
                Engine::Mysql,
                "SELECT * FROM orders LIMIT 5, /* keep */ 10;"
            )
            .is_empty()
        );
        let stars = find(Engine::Postgres, "SELECT * FROM orders;");
        assert_eq!(
            stars[0].edits[0].replacement,
            "\"orders\".\"z\", \"orders\".\"order\""
        );
        assert_eq!(stars[1].edits[0].replacement, "orders AS \"o\"");
        assert!(find(Engine::Postgres, "SELECT o./* keep */* FROM orders o;").is_empty());
        assert!(find(Engine::Postgres, "SELECT orders.z FROM orders;").is_empty());
    }
}
