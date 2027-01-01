use crate::{
    driver::identifier,
    profiles::Engine,
    schema_tools::{RelationShape, SchemaSnapshot},
    sql_assist::{Analysis, CompletionItem, CompletionRequest, Source, cursor_position},
};
use sqlparser::{keywords::Keyword, tokenizer::Token};
use std::collections::{BTreeSet, HashSet};

pub(crate) type RelationReference = (Option<String>, String);

pub struct SqlScope {
    pub(crate) sources: Vec<Vec<Source>>,
}

impl SqlScope {
    pub(crate) fn references(&self) -> BTreeSet<RelationReference> {
        self.sources
            .iter()
            .flatten()
            .filter_map(Source::reference)
            .take(32)
            .collect()
    }
}

impl Source {
    pub(crate) fn reference(&self) -> Option<RelationReference> {
        (self.derived.is_none() && !self.table_function && !self.name.is_empty())
            .then(|| (self.schema.clone(), self.name.clone()))
    }
}

pub(crate) fn scope_at(analysis: &Analysis, text: &str, cursor: usize) -> SqlScope {
    let chain: Vec<_> = analysis.query_scopes(cursor).collect();
    let mut sources = Vec::new();
    let mut ctes = HashSet::new();
    for scope in chain.into_iter().rev() {
        ctes.extend(
            analysis
                .ctes(scope, cursor, text)
                .into_iter()
                .map(|(name, _)| name),
        );
        let mut level = analysis.sources(scope, cursor, text);
        for source in &mut level {
            if source.schema.is_none() && ctes.contains(&source.name) {
                source.derived.get_or_insert_with(Vec::new);
            }
        }
        sources.push(level);
    }
    sources.reverse();
    SqlScope { sources }
}

pub(crate) fn same_identifier(engine: Engine, a: &str, b: &str) -> bool {
    if engine == Engine::Sqlite {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

pub(crate) fn relation_for<'a>(
    catalog: &'a SchemaSnapshot,
    source: &Source,
) -> Option<&'a RelationShape> {
    source.reference()?;
    let mut matches = catalog.relations.iter().filter(|relation| {
        let object = &relation.object;
        same_identifier(catalog.engine, &object.name, &source.name)
            && source.schema.as_deref().is_none_or(|schema| {
                object
                    .schema
                    .as_deref()
                    .is_some_and(|name| same_identifier(catalog.engine, name, schema))
            })
    });
    let relation = matches.next()?;
    matches.next().is_none().then_some(relation)
}

pub(crate) fn join_scope(request: &CompletionRequest, engine: Engine) -> Option<SqlScope> {
    let cursor = cursor_position(request).ok()?;
    let analysis = Analysis::new(&request.text, engine).ok()?;
    if analysis.in_comment(cursor) {
        return None;
    }
    let local = analysis.query_scopes(cursor).next()?;
    let mut scope = scope_at(&analysis, &request.text, cursor);
    let sources = scope.sources.first_mut()?;
    let joined = sources
        .iter()
        .rposition(|source| analysis.tokens[source.marker_token].range.end <= cursor)?;
    let source = &sources[joined];
    if !analysis.keyword(source.marker_token, Keyword::JOIN)
        || source.reference().is_none()
        || source.incomplete_alias
        || !source.aliases.is_empty()
    {
        return None;
    }
    let end_token = source.alias_token.unwrap_or(source.name_token);
    let end = analysis.tokens[end_token].range.end;
    if end > cursor || !request.text.get(end..cursor)?.trim().is_empty() {
        return None;
    }
    let tokens = &analysis.scopes[local].tokens;
    let marker = tokens.iter().position(|&id| id == source.marker_token)?;
    if tokens[..marker]
        .iter()
        .rev()
        .take_while(|&&id| {
            [
                Keyword::CROSS,
                Keyword::NATURAL,
                Keyword::INNER,
                Keyword::LEFT,
                Keyword::RIGHT,
                Keyword::FULL,
                Keyword::OUTER,
            ]
            .into_iter()
            .any(|keyword| analysis.keyword(id, keyword))
        })
        .any(|&id| analysis.keyword(id, Keyword::CROSS) || analysis.keyword(id, Keyword::NATURAL))
    {
        return None;
    }
    let next = tokens.iter().skip_while(|&&id| id != end_token).nth(1);
    if next.is_some_and(|&id| {
        let token = &analysis.tokens[id].token;
        matches!(token, Token::Period | Token::LParen)
            || matches!(token, Token::Word(word) if word.quote_style.is_some() || word.keyword == Keyword::NoKeyword)
            || analysis.keyword(id, Keyword::ON) || analysis.keyword(id, Keyword::USING)
    }) {
        return None;
    }
    // An ON expression can reference only the relations in its own join tree.
    let last_comma = tokens[..marker]
        .iter()
        .rev()
        .copied()
        .find(|&id| analysis.tokens[id].token == Token::Comma);
    sources.truncate(joined + 1);
    if let Some(comma) = last_comma {
        sources.retain(|source| source.marker_token >= comma);
    }
    let mut aliases = HashSet::new();
    if sources.len() < 2
        || !sources
            .iter()
            .all(|source| aliases.insert(source.alias.as_str()))
    {
        return None;
    }
    scope.sources.truncate(1);
    Some(scope)
}

pub fn join_candidates(
    request: &CompletionRequest,
    catalog: &SchemaSnapshot,
) -> Vec<CompletionItem> {
    candidates_with(request, catalog.engine, |source| {
        relation_for(catalog, source)
    })
}

pub(crate) fn candidates_with<'a>(
    request: &CompletionRequest,
    engine: Engine,
    relation: impl Fn(&Source) -> Option<&'a RelationShape>,
) -> Vec<CompletionItem> {
    let Some(scope) = join_scope(request, engine) else {
        return Vec::new();
    };
    let Some((joined, prior)) = scope.sources[0].split_last() else {
        return Vec::new();
    };
    let Some(right) = relation(joined) else {
        return Vec::new();
    };
    let quote = |name| identifier(engine, name);
    let cursor = cursor_position(request).unwrap();
    let space = if request.text[..cursor].ends_with(char::is_whitespace) {
        ""
    } else {
        " "
    };
    let after = if request.text[cursor..].starts_with(|ch: char| ch.is_alphabetic()) {
        " "
    } else {
        ""
    };
    let mut candidates = Vec::new();
    for source in prior {
        let Some(left) = relation(source) else {
            continue;
        };
        if !source.aliases.is_empty() {
            continue;
        }
        for (child, child_source, parent, parent_source) in
            [(left, source, right, joined), (right, joined, left, source)]
        {
            for fk in &child.foreign_keys {
                if fk.target.schema != parent.object.schema
                    || !same_identifier(engine, &fk.target.name, &parent.object.name)
                {
                    continue;
                }
                let target = if fk.target_columns.is_empty() && engine == Engine::Sqlite {
                    &parent.primary_key
                } else {
                    &fk.target_columns
                };
                if fk.columns.is_empty() || fk.columns.len() != target.len() {
                    continue;
                }
                let mut predicates = Vec::new();
                for (col, dest) in fk.columns.iter().zip(target) {
                    if !child
                        .columns
                        .iter()
                        .any(|column| same_identifier(engine, &column.name, col))
                        || !parent
                            .columns
                            .iter()
                            .any(|column| same_identifier(engine, &column.name, dest))
                    {
                        break;
                    }
                    predicates.push(format!(
                        "{}.{} = {}.{}",
                        quote(&parent_source.alias),
                        quote(dest),
                        quote(&child_source.alias),
                        quote(col)
                    ));
                }
                if predicates.len() != target.len() {
                    continue;
                }
                let condition = format!("ON {}", predicates.join(" AND "));
                candidates.push(CompletionItem {
                    label: format!(
                        "{} · {} → {}",
                        fk.name, child_source.alias, parent_source.alias
                    ),
                    kind: "join",
                    start_utf16: request.cursor_utf16,
                    end_utf16: request.cursor_utf16,
                    insert_text: format!("{space}{condition}{after}"),
                    detail: Some(condition),
                });
            }
        }
    }
    candidates.sort_by(|a, b| (&a.label, &a.insert_text).cmp(&(&b.label, &b.insert_text)));
    candidates.dedup_by(|a, b| a.label == b.label && a.insert_text == b.insert_text);
    candidates.truncate(150);
    candidates
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::{
        catalog::{ObjectKind, ObjectRef},
        schema_tools::{ColumnShape, ForeignKeyShape},
    };

    pub(crate) fn request(text: &str, cursor: usize) -> CompletionRequest {
        CompletionRequest {
            text: text.into(),
            cursor_utf16: text[..cursor].encode_utf16().count() as u32,
            connection_id: "local".into(),
            catalog_generation: 1,
        }
    }

    pub(crate) fn catalog() -> SchemaSnapshot {
        let scope = ObjectRef {
            connection_id: "local".into(),
            database: "local".into(),
            schema: Some("public".into()),
            name: "public".into(),
            kind: ObjectKind::Schema,
            relation: None,
            data_type: None,
        };
        let table = |name: &str, columns: &[(&str, &str)]| RelationShape {
            object: ObjectRef {
                name: name.into(),
                kind: ObjectKind::Table,
                ..scope.clone()
            },
            columns: columns
                .iter()
                .map(|(name, data_type)| ColumnShape {
                    name: (*name).into(),
                    data_type: (*data_type).into(),
                    nullable: false,
                    default_value: None,
                    special: None,
                    collation: None,
                })
                .collect(),
            primary_key: vec!["id".into()],
            foreign_keys: Vec::new(),
            definitions: Default::default(),
            plain_table: true,
        };
        let customers = table("customers", &[("id", "text"), ("region", "text")]);
        let mut orders = table(
            "orders",
            &[
                ("id", "bigint"),
                ("billing", "text"),
                ("shipping", "text"),
                ("region", "text"),
                ("parent_id", "bigint"),
            ],
        );
        orders.foreign_keys = [
            ("billing_fk", vec!["billing"], &customers.object, vec!["id"]),
            (
                "shipping_fk",
                vec!["shipping", "region"],
                &customers.object,
                vec!["id", "region"],
            ),
            ("parent_fk", vec!["parent_id"], &orders.object, vec!["id"]),
        ]
        .into_iter()
        .map(|(name, columns, target, target_columns)| ForeignKeyShape {
            name: name.into(),
            columns: columns.into_iter().map(String::from).collect(),
            target: target.clone(),
            target_columns: target_columns.into_iter().map(String::from).collect(),
            rules: String::new(),
        })
        .collect();
        SchemaSnapshot {
            scope,
            engine: Engine::Postgres,
            relations: vec![orders, customers],
        }
    }

    #[test]
    fn e01_join_candidates() {
        let catalog = catalog();
        let sql = "SELECT '💡' FROM orders o JOIN customers c ";
        let result = join_candidates(&request(sql, sql.len()), &catalog);
        assert_eq!(result.len(), 2);
        assert_eq!(result[0].label, "billing_fk · o → c");
        assert_eq!(result[0].insert_text, "ON \"c\".\"id\" = \"o\".\"billing\"");
        assert_eq!(
            result[1].insert_text,
            "ON \"c\".\"id\" = \"o\".\"shipping\" AND \"c\".\"region\" = \"o\".\"region\""
        );
        assert_eq!(result[0].start_utf16 as usize, sql.encode_utf16().count());
        assert_eq!(result[0].start_utf16, result[0].end_utf16);

        let reverse = "SELECT * FROM customers c LEFT JOIN orders AS o";
        let actual = join_candidates(&request(reverse, reverse.len()), &catalog);
        assert_eq!(actual.len(), 2);
        assert_eq!(actual[0].label, "billing_fk · o → c");
        assert!(actual[0].insert_text.starts_with(" ON "));

        let self_join = "SELECT * FROM orders \"older o\" JOIN orders \"newer o\" ";
        let actual = join_candidates(&request(self_join, self_join.len()), &catalog);
        assert_eq!(actual.len(), 2);
        assert_eq!(actual[0].label, "parent_fk · newer o → older o");
        assert_eq!(
            actual[0].insert_text,
            "ON \"older o\".\"id\" = \"newer o\".\"parent_id\""
        );

        let mut mysql = catalog;
        mysql.engine = Engine::Mysql;
        let input = "SELECT * FROM orders `o``x` JOIN customers c ";
        let actual = join_candidates(&request(input, input.len()), &mysql);
        assert_eq!(actual[0].insert_text, "ON `c`.`id` = `o``x`.`billing`");
    }

    #[test]
    fn e01_join_candidates_skip_unsafe_scopes() {
        let catalog = catalog();
        for text in [
            "SELECT * FROM orders o CROSS JOIN customers c ",
            "SELECT * FROM orders o NATURAL LEFT JOIN customers c ",
            "WITH orders AS (SELECT 1 AS billing) SELECT * FROM orders o JOIN customers c ",
            "SELECT * FROM orders o JOIN customers o ",
            "SELECT * FROM orders o JOIN customers c -- skip ",
            "SELECT * FROM orders o JOIN customers c 'skip ",
            "SELECT * FROM orders o, (SELECT 1) q JOIN customers c ",
            "SELECT * FROM orders o JOIN customers c(foo) ",
            "SELECT * FROM orders o JOIN customers c ON ",
            "SELECT * FROM orders o JOIN customers AS ",
            "SELECT * FROM orders o JOIN customers.table. ",
        ] {
            assert!(
                join_candidates(&request(text, text.len()), &catalog).is_empty(),
                "{text}"
            );
        }
        for tail in ["ON c.id = o.billing", "USING (id)"] {
            let base = "SELECT * FROM orders o JOIN customers c ";
            let text = format!("{base}{tail}");
            assert!(
                join_candidates(&request(&text, base.len()), &catalog).is_empty(),
                "{text}"
            );
        }
    }
}
