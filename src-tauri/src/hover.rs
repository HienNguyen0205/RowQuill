use crate::{
    editor_catalog::{Documentation, truncate_comment},
    join_completion::{RelationReference, SqlScope, relation_for, same_identifier, scope_at},
    profiles::Engine,
    schema_tools::{ColumnShape, RelationShape, SchemaSnapshot},
    sql_assist::{Analysis, CompletionRequest, Source, cursor_position},
    sql_span::utf16_offset,
};
use serde::Serialize;
use sqlparser::{keywords::Keyword, tokenizer::Token};
use std::{collections::BTreeSet, ops::Range};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HoverInfo {
    pub start_utf16: u32,
    pub end_utf16: u32,
    pub status: &'static str,
    pub title: String,
    pub data_type: Option<String>,
    pub nullable: Option<bool>,
    pub default_value: Option<String>,
    pub comment: Option<String>,
    pub entries: Vec<HoverEntry>,
    pub restricted: bool,
}

#[derive(Serialize)]
pub struct HoverEntry {
    pub kind: &'static str,
    pub name: String,
    pub text: String,
}

pub(crate) struct HoverContext {
    scope: SqlScope,
    symbol: Symbol,
    range: Range<u32>,
    engine: Engine,
}

enum Symbol {
    Declaration(usize, usize),
    Column(Vec<String>, String),
    Bare(String, bool),
}

pub(crate) fn hover_context(request: &CompletionRequest, engine: Engine) -> Option<HoverContext> {
    let cursor = cursor_position(request).ok()?;
    let text = &request.text;
    let analysis = Analysis::new(text, engine).ok()?;
    if analysis.in_comment(cursor) {
        return None;
    }
    let index = analysis
        .tokens
        .iter()
        .position(|token| token.range.contains(&cursor))
        .filter(|index| analysis.name(*index).is_some())
        .or_else(|| {
            analysis
                .tokens
                .iter()
                .position(|token| token.range.end == cursor)
        })?;
    let token = &analysis.tokens[index];
    let name = analysis.name(index)?;
    let scope = scope_at(&analysis, text, cursor);
    if scope.sources.is_empty() {
        return None;
    }
    let declaration = scope
        .sources
        .iter()
        .enumerate()
        .find_map(|(level, sources)| {
            sources
                .iter()
                .position(|source| source.name_token == index || source.alias_token == Some(index))
                .map(|source| Symbol::Declaration(level, source))
        });
    let symbol = if let Some(declaration) = declaration {
        declaration
    } else {
        let dot = |index: usize| {
            analysis
                .tokens
                .get(index)
                .is_some_and(|token| token.token == Token::Period)
        };
        let mut qualifiers = Vec::new();
        let mut prior = index;
        while prior >= 2 && dot(prior - 1) {
            prior -= 2;
            qualifiers.push(analysis.name(prior)?);
        }
        qualifiers.reverse();
        if !qualifiers.is_empty() {
            Symbol::Column(qualifiers, name)
        } else if !dot(index + 1)
            && (analysis
                .tokens
                .get(index + 1)
                .is_some_and(|token| token.token == Token::LParen)
                || matches!(&token.token, Token::Word(word) if word.quote_style.is_none()
                && [Keyword::SELECT, Keyword::FROM, Keyword::JOIN, Keyword::ON, Keyword::USING, Keyword::AS, Keyword::WHERE,
                    Keyword::AND, Keyword::OR, Keyword::NOT, Keyword::NULL, Keyword::GROUP, Keyword::ORDER, Keyword::BY,
                    Keyword::HAVING, Keyword::LIMIT, Keyword::OFFSET, Keyword::UNION, Keyword::WITH].contains(&word.keyword)))
        {
            return None;
        } else {
            Symbol::Bare(name, dot(index + 1))
        }
    };
    Some(HoverContext {
        scope,
        symbol,
        engine,
        range: utf16_offset(&text[..token.range.start])..utf16_offset(&text[..token.range.end]),
    })
}

impl HoverContext {
    fn matches<'a>(&self, sources: &'a [Source], qualifiers: &[String]) -> Vec<&'a Source> {
        sources
            .iter()
            .filter(|source| match qualifiers {
                [qualifier] => same_identifier(self.engine, &source.alias, qualifier),
                [schema, name] => {
                    source.alias_token.is_none()
                        && same_identifier(self.engine, &source.name, name)
                        && source
                            .schema
                            .as_deref()
                            .is_none_or(|candidate| same_identifier(self.engine, candidate, schema))
                }
                _ => false,
            })
            .collect()
    }

    pub(crate) fn references(&self) -> BTreeSet<RelationReference> {
        let sources = match &self.symbol {
            Symbol::Declaration(level, source) => vec![&self.scope.sources[*level][*source]],
            Symbol::Column(qualifiers, _) => self
                .scope
                .sources
                .iter()
                .map(|sources| self.matches(sources, qualifiers))
                .find(|matching| !matching.is_empty())
                .unwrap_or_default(),
            Symbol::Bare(name, true) => self
                .scope
                .sources
                .iter()
                .map(|sources| self.matches(sources, std::slice::from_ref(name)))
                .find(|matching| !matching.is_empty())
                .unwrap_or_default(),
            Symbol::Bare(_, false) => return self.scope.references(),
        };
        sources
            .into_iter()
            .filter_map(Source::reference)
            .take(32)
            .collect()
    }

    fn info(&self, status: &'static str) -> HoverInfo {
        HoverInfo {
            start_utf16: self.range.start,
            end_utf16: self.range.end,
            status,
            title: String::new(),
            data_type: None,
            nullable: None,
            default_value: None,
            comment: None,
            entries: Vec::new(),
            restricted: false,
        }
    }

    pub(crate) fn unavailable(&self) -> HoverInfo {
        self.info("unavailable")
    }

    pub(crate) fn describe<'a>(
        &self,
        get: impl Fn(&Source) -> Option<(&'a RelationShape, Option<&'a Documentation>)>,
    ) -> Option<HoverInfo> {
        let describe = |source: &Source, field: Option<&str>| {
            let Some((relation, doc)) = get(source) else {
                return self.unavailable();
            };
            let mut info = self.info("resolved");
            let schema = relation.object.schema.as_deref().unwrap_or_default();
            info.title = format!("{schema}.{}", relation.object.name);
            if let Some(field) = field {
                let Some(column) = self.column(source, relation, field) else {
                    return self.unavailable();
                };
                info.title.push_str(&format!(".{}", column.name));
                info.data_type = Some(column.data_type.clone());
                info.nullable = Some(column.nullable);
                info.default_value.clone_from(&column.default_value);
                if let Some(doc) = doc {
                    info.comment = doc
                        .column_comments
                        .get(&column.name)
                        .cloned()
                        .map(truncate_comment);
                }
                self.entries(&mut info, relation, doc, Some(&column.name));
            } else {
                info.comment = doc
                    .and_then(|doc| doc.comment.clone())
                    .map(truncate_comment);
                self.entries(&mut info, relation, doc, None);
            }
            if source.alias_token.is_some() {
                info.title.push_str(&format!(" ({})", source.alias));
            }
            info.restricted = doc.is_some_and(|doc| doc.restricted);
            info
        };
        let qualified = |qualifiers: &[String], field: Option<&str>| {
            for sources in &self.scope.sources {
                let matching = self.matches(sources, qualifiers);
                match matching.as_slice() {
                    [] => continue,
                    [source] => {
                        if let [schema, _] = qualifiers
                            && !get(source).is_some_and(|(relation, _)| {
                                relation.object.schema.as_deref().is_some_and(|candidate| {
                                    same_identifier(self.engine, candidate, schema)
                                })
                            })
                        {
                            return Some(self.unavailable());
                        }
                        return Some(describe(source, field));
                    }
                    _ => return Some(self.info("ambiguous")),
                }
            }
            None
        };
        match &self.symbol {
            Symbol::Declaration(level, source) => {
                Some(describe(&self.scope.sources[*level][*source], None))
            }
            Symbol::Column(qualifiers, field) => qualified(qualifiers, Some(field)),
            Symbol::Bare(alias, true) => qualified(std::slice::from_ref(alias), None),
            Symbol::Bare(field, false) => {
                for sources in &self.scope.sources {
                    let mut matches = Vec::new();
                    let mut unknown = false;
                    for source in sources {
                        if let Some(columns) = &source.derived {
                            // A projected column can shadow a base column without supplying its metadata.
                            unknown |= columns.is_empty()
                                || columns
                                    .iter()
                                    .any(|name| same_identifier(self.engine, name, field));
                        } else if let Some((relation, documentation)) = get(source) {
                            if self.column(source, relation, field).is_some() {
                                matches.push(source);
                            } else if documentation.is_some_and(|doc| doc.restricted) {
                                unknown = true;
                            }
                        } else {
                            unknown = true;
                        }
                    }
                    match matches.as_slice() {
                        [source] if !unknown => return Some(describe(source, Some(field))),
                        [_, _, ..] => return Some(self.info("ambiguous")),
                        _ if unknown => return Some(self.unavailable()),
                        _ => {}
                    }
                }
                None
            }
        }
    }

    fn column<'a>(
        &self,
        source: &Source,
        relation: &'a RelationShape,
        name: &str,
    ) -> Option<&'a ColumnShape> {
        let mut matches = relation
            .columns
            .iter()
            .enumerate()
            .filter(|(index, column)| {
                let visible = source.aliases.get(*index).unwrap_or(&column.name);
                same_identifier(self.engine, visible, name)
            });
        let (_, column) = matches.next()?;
        matches.next().is_none().then_some(column)
    }

    fn entries(
        &self,
        info: &mut HoverInfo,
        relation: &RelationShape,
        doc: Option<&Documentation>,
        field: Option<&str>,
    ) {
        let contains = |columns: &[String]| {
            field.is_none_or(|name| {
                columns
                    .iter()
                    .any(|column| same_identifier(self.engine, column, name))
            })
        };
        if !relation.primary_key.is_empty() && contains(&relation.primary_key) {
            info.entries.push(HoverEntry {
                kind: "primaryKey",
                name: String::new(),
                text: relation.primary_key.join(", "),
            });
        }
        for fk in relation
            .foreign_keys
            .iter()
            .filter(|fk| contains(&fk.columns))
        {
            info.entries.push(HoverEntry {
                kind: "foreignKey",
                name: fk.name.clone(),
                text: format!(
                    "({}) → {}.{} ({})",
                    fk.columns.join(", "),
                    fk.target.schema.as_deref().unwrap_or_default(),
                    fk.target.name,
                    fk.target_columns.join(", ")
                ),
            });
        }
        if let Some(doc) = doc {
            info.entries.extend(
                doc.entries
                    .iter()
                    .filter(|entry| contains(&entry.columns))
                    .take(24)
                    .map(|entry| HoverEntry {
                        kind: entry.kind,
                        name: entry.name.clone(),
                        text: truncate_comment(entry.text.clone()),
                    }),
            );
        }
    }
}

pub fn describe_symbol(scope: &SchemaSnapshot, request: &CompletionRequest) -> Option<HoverInfo> {
    hover_context(request, scope.engine)?
        .describe(|source| relation_for(scope, source).map(|relation| (relation, None)))
        .filter(|info| info.status == "resolved")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::join_completion::tests::{catalog, request};

    #[test]
    fn e07_describe_symbol() {
        let catalog = catalog();
        let sql = "SELECT '💡', o.id, c.id, id FROM orders o JOIN customers c ON c.id = o.billing";
        for (needle, data_type) in [("o.id", "bigint"), ("c.id", "text")] {
            let start = sql.find(needle).unwrap() + 2;
            let info = describe_symbol(&catalog, &request(sql, start + 1)).unwrap();
            assert_eq!(info.data_type.as_deref(), Some(data_type));
            assert_eq!(info.start_utf16, utf16_offset(&sql[..start]));
            assert!(info.entries.iter().any(|entry| entry.kind == "primaryKey"));
        }
        let bare = request(sql, sql.find(", id").unwrap() + 3);
        assert!(describe_symbol(&catalog, &bare).is_none());
        let context = hover_context(&bare, Engine::Postgres).unwrap();
        let describe = |source: &Source| relation_for(&catalog, source).map(|shape| (shape, None));
        assert_eq!(context.describe(describe).unwrap().status, "ambiguous");

        // The caret after a name still points at it, whatever punctuation follows.
        let list = "SELECT (o.id), o.id, 1 FROM orders o;";
        for (needle, title) in [
            ("o.id)", "public.orders.id (o)"),
            ("o.id,", "public.orders.id (o)"),
            ("o;", "public.orders (o)"),
        ] {
            let cursor = list.find(needle).unwrap() + needle.len() - 1;
            let info = describe_symbol(&catalog, &request(list, cursor)).expect(needle);
            assert_eq!(info.title, title);
        }

        let sql = "SELECT o.id FROM orders o";
        let qualified = request(sql, sql.find("id").unwrap());
        let context = hover_context(&qualified, Engine::Postgres).unwrap();
        let mut doc = Documentation::default();
        let comment = format!("<script>literal</script>{}é", "a".repeat(4096 - 25));
        doc.column_comments.insert("id".into(), comment);
        let info = context
            .describe(|source| relation_for(&catalog, source).map(|shape| (shape, Some(&doc))))
            .unwrap();
        assert!(
            info.comment
                .as_ref()
                .unwrap()
                .starts_with("<script>literal</script>")
        );
        assert!(info.comment.unwrap().len() <= 4096);
        assert_eq!(context.describe(|_| None).unwrap().status, "unavailable");
    }
}
