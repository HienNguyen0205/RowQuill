use crate::{catalog::quote_identifier, error::AppError};
use serde::{Deserialize, Serialize};
use sqlparser::{
    ast::{Expr, SelectItem, SetExpr, Statement},
    dialect::PostgreSqlDialect,
    keywords::Keyword,
    parser::Parser,
    tokenizer::{Location, Token, Tokenizer, Whitespace},
};
use std::{
    collections::{BTreeSet, HashMap},
    ops::Range,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionRequest {
    pub text: String,
    pub cursor_utf16: u32,
    pub connection_id: String,
    pub catalog_generation: u64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompletionItem {
    pub label: String,
    pub kind: &'static str,
    pub start_utf16: u32,
    pub end_utf16: u32,
    pub insert_text: String,
}

pub struct RelationColumns {
    pub schema: String,
    pub name: String,
    pub columns: Vec<String>,
}

struct Lexeme {
    token: Token,
    range: Range<usize>,
}

fn lex(sql: &str, tolerate_incomplete: bool) -> Result<Vec<Lexeme>, AppError> {
    if sql.len() > 2 * 1024 * 1024 {
        return Err(AppError::new(
            "sql_assist_size",
            "SQL assistance supports documents up to 2 MiB.",
            false,
        ));
    }
    let mut raw = Vec::new();
    let parsed =
        Tokenizer::new(&PostgreSqlDialect {}, sql).tokenize_with_location_into_buf(&mut raw);
    if let Err(error) = parsed
        && !tolerate_incomplete
    {
        return Err(AppError::new("format_sql", error.to_string(), false));
    }
    let mut lines = vec![vec![]];
    for (offset, ch) in sql.char_indices() {
        lines.last_mut().unwrap().push(offset);
        if ch == '\n' {
            lines.push(Vec::new());
        }
    }
    lines.last_mut().unwrap().push(sql.len());
    let offset = |position: Location| {
        lines
            .get(position.line.saturating_sub(1) as usize)
            .and_then(|line| line.get(position.column.saturating_sub(1) as usize))
            .copied()
            .unwrap_or(sql.len())
    };
    Ok(raw
        .into_iter()
        .filter_map(|item| {
            let range = offset(item.span.start)..offset(item.span.end);
            (range.start < range.end).then_some(Lexeme {
                token: item.token,
                range,
            })
        })
        .collect())
}

#[derive(Default)]
struct Scope {
    parent: Option<usize>,
    start: usize,
    end: usize,
    tokens: Vec<usize>,
}

struct Analysis {
    tokens: Vec<Lexeme>,
    scopes: Vec<Scope>,
    children: HashMap<usize, usize>,
}

impl Analysis {
    fn new(sql: &str) -> Result<Self, AppError> {
        let tokens: Vec<_> = lex(sql, true)?
            .into_iter()
            .filter(|token| !matches!(token.token, Token::Whitespace(_)))
            .collect();
        let mut scopes = vec![Scope {
            end: sql.len(),
            ..Scope::default()
        }];
        let mut children = HashMap::new();
        let mut scope = 0;
        for (index, token) in tokens.iter().enumerate() {
            match token.token {
                Token::LParen => {
                    scopes[scope].tokens.push(index);
                    let child = scopes.len();
                    children.insert(index, child);
                    scopes.push(Scope {
                        parent: Some(scope),
                        start: token.range.end,
                        end: sql.len(),
                        tokens: Vec::new(),
                    });
                    scope = child;
                }
                Token::RParen if scopes[scope].parent.is_some() => {
                    scopes[scope].end = token.range.start;
                    scope = scopes[scope].parent.unwrap();
                    scopes[scope].tokens.push(index);
                }
                Token::SemiColon if scopes[scope].parent.is_none() => {
                    scopes[scope].end = token.range.start;
                    scope = scopes.len();
                    scopes.push(Scope {
                        start: token.range.end,
                        end: sql.len(),
                        ..Scope::default()
                    });
                }
                _ => scopes[scope].tokens.push(index),
            }
        }
        Ok(Self {
            tokens,
            scopes,
            children,
        })
    }

    fn name(&self, index: usize) -> Option<String> {
        match &self.tokens.get(index)?.token {
            Token::Word(word) => Some(if word.quote_style.is_some() {
                word.value.clone()
            } else {
                word.value.to_ascii_lowercase()
            }),
            _ => None,
        }
    }

    fn keyword(&self, index: usize, keyword: Keyword) -> bool {
        matches!(&self.tokens[index].token, Token::Word(word) if word.keyword == keyword && word.quote_style.is_none())
    }

    fn sources(&self, scope: usize, cursor: usize) -> Vec<Source> {
        let scope_tokens = &self.scopes[scope].tokens;
        let set_operator = |index| {
            [Keyword::UNION, Keyword::INTERSECT, Keyword::EXCEPT]
                .iter()
                .any(|keyword| self.keyword(index, *keyword))
        };
        let mut start = 0;
        let mut end = scope_tokens.len();
        for (position, index) in scope_tokens
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, index)| set_operator(*index))
        {
            if self.tokens[index].range.start >= cursor {
                end = position;
                break;
            }
            start = position + 1;
        }
        let tokens = &scope_tokens[start..end];
        let mut sources = Vec::new();
        let mut from_list = false;
        for (index, token) in tokens.iter().copied().enumerate() {
            if [
                Keyword::WHERE,
                Keyword::GROUP,
                Keyword::HAVING,
                Keyword::ORDER,
                Keyword::LIMIT,
                Keyword::UNION,
            ]
            .iter()
            .any(|keyword| self.keyword(token, *keyword))
            {
                from_list = false;
            }
            let from = self.keyword(token, Keyword::FROM);
            let begins_source = from
                || [Keyword::JOIN, Keyword::UPDATE, Keyword::INTO]
                    .iter()
                    .any(|keyword| self.keyword(token, *keyword))
                || (from_list && self.tokens[token].token == Token::Comma);
            if !begins_source {
                continue;
            }
            if from {
                from_list = true;
            }
            let mut end = index + 1;
            if tokens
                .get(end)
                .is_some_and(|&id| self.keyword(id, Keyword::ONLY))
            {
                end += 1;
            }
            let Some(&first) = tokens.get(end) else {
                continue;
            };
            let Some(mut name) = self.name(first) else {
                continue;
            };
            end += 1;
            let mut schema = None;
            if tokens
                .get(end)
                .is_some_and(|&id| self.tokens[id].token == Token::Period)
                && let Some(second) = tokens.get(end + 1).and_then(|&id| self.name(id))
            {
                schema = Some(name);
                name = second;
                end += 2;
            }
            let explicit = tokens
                .get(end)
                .is_some_and(|&id| self.keyword(id, Keyword::AS));
            if explicit {
                end += 1;
            }
            let alias = tokens
                .get(end)
                .and_then(|&id| {
                    let Token::Word(word) = &self.tokens[id].token else {
                        return None;
                    };
                    (explicit || word.quote_style.is_some() || word.keyword == Keyword::NoKeyword)
                        .then(|| self.name(id))
                        .flatten()
                })
                .unwrap_or_else(|| name.clone());
            sources.push(Source {
                alias,
                schema,
                name,
            });
        }
        sources
    }

    fn ctes(&self, scope: usize, cursor: usize, text: &str) -> Vec<(String, Vec<String>)> {
        let tokens = &self.scopes[scope].tokens;
        if !tokens
            .first()
            .is_some_and(|&id| self.keyword(id, Keyword::WITH))
        {
            return Vec::new();
        }
        let mut declarations = Vec::new();
        let mut position = if tokens
            .get(1)
            .is_some_and(|&id| self.keyword(id, Keyword::RECURSIVE))
        {
            2
        } else {
            1
        };
        while let Some(name) = tokens.get(position).and_then(|&id| self.name(id)) {
            position += 1;
            let mut columns = Vec::new();
            if let Some(column_scope) = tokens.get(position).and_then(|id| self.children.get(id)) {
                columns.extend(
                    self.scopes[*column_scope]
                        .tokens
                        .iter()
                        .filter_map(|&id| self.name(id)),
                );
                position += 2;
            }
            if !tokens
                .get(position)
                .is_some_and(|&id| self.keyword(id, Keyword::AS))
            {
                break;
            }
            position += 1;
            while tokens.get(position).is_some_and(|&id| {
                self.keyword(id, Keyword::NOT) || self.keyword(id, Keyword::MATERIALIZED)
            }) {
                position += 1;
            }
            let Some(child) = tokens.get(position).and_then(|id| self.children.get(id)) else {
                break;
            };
            let child = &self.scopes[*child];
            if child.start > cursor {
                break;
            }
            if columns.is_empty() {
                columns = projection(&text[child.start..child.end]);
            }
            declarations.push((name, columns));
            position += 2;
            if !tokens
                .get(position)
                .is_some_and(|&id| self.tokens[id].token == Token::Comma)
            {
                break;
            }
            position += 1;
        }
        declarations
    }
}

struct Source {
    alias: String,
    schema: Option<String>,
    name: String,
}

fn projection(sql: &str) -> Vec<String> {
    let Ok(statements) = Parser::parse_sql(&PostgreSqlDialect {}, sql) else {
        return Vec::new();
    };
    let Some(Statement::Query(query)) = statements.first() else {
        return Vec::new();
    };
    let mut body = query.body.as_ref();
    while let SetExpr::SetOperation { left, .. } = body {
        body = left.as_ref();
    }
    let SetExpr::Select(select) = body else {
        return Vec::new();
    };
    select
        .projection
        .iter()
        .filter_map(|item| match item {
            SelectItem::ExprWithAlias { alias, .. }
            | SelectItem::UnnamedExpr(Expr::Identifier(alias)) => Some(alias),
            SelectItem::UnnamedExpr(Expr::CompoundIdentifier(parts)) => parts.last(),
            _ => None,
        })
        .map(|alias| {
            if alias.quote_style.is_some() {
                alias.value.clone()
            } else {
                alias.value.to_ascii_lowercase()
            }
        })
        .collect()
}

fn cursor_position(request: &CompletionRequest) -> Result<usize, AppError> {
    let mut offset = 0;
    for (byte, ch) in request.text.char_indices() {
        if offset == request.cursor_utf16 {
            return Ok(byte);
        }
        offset += ch.len_utf16() as u32;
    }
    if offset == request.cursor_utf16 {
        return Ok(request.text.len());
    }
    Err(AppError::new(
        "completion_cursor",
        "The editor cursor is outside the SQL document.",
        false,
    ))
}

pub fn relation_references(
    request: &CompletionRequest,
) -> Result<BTreeSet<(Option<String>, String)>, AppError> {
    let analysis = Analysis::new(&request.text)?;
    let cursor = cursor_position(request)?;
    Ok(analysis
        .scopes
        .iter()
        .enumerate()
        .filter(|(_, scope)| scope.start <= cursor && cursor <= scope.end)
        .flat_map(|(index, _)| analysis.sources(index, cursor))
        .map(|source| (source.schema, source.name))
        .take(32)
        .collect())
}

pub fn complete(
    request: &CompletionRequest,
    relations: &[RelationColumns],
) -> Result<Vec<CompletionItem>, AppError> {
    let text = &request.text;
    let cursor = cursor_position(request)?;
    let analysis = Analysis::new(text)?;
    let token = analysis.tokens.iter().position(|token| {
        token.range.contains(&cursor)
            || token.range.end == cursor && matches!(token.token, Token::Word(_))
    });
    if token.is_some_and(|index| {
        !matches!(
            analysis.tokens[index].token,
            Token::Word(_) | Token::Period | Token::RParen | Token::Comma | Token::LParen
        )
    }) {
        return Ok(Vec::new());
    }
    let range = token
        .filter(|&index| matches!(analysis.tokens[index].token, Token::Word(_)))
        .map_or(cursor..cursor, |index| analysis.tokens[index].range.clone());
    let before: Vec<_> = analysis
        .tokens
        .iter()
        .enumerate()
        .take_while(|(_, token)| token.range.end <= range.start)
        .collect();
    let qualifier = before
        .last()
        .filter(|(_, token)| token.token == Token::Period)
        .and_then(|_| before.iter().rev().nth(1))
        .and_then(|(index, _)| analysis.name(*index));
    let Some(mut scope) = analysis
        .scopes
        .iter()
        .rposition(|scope| scope.start <= cursor && cursor <= scope.end)
    else {
        return Ok(Vec::new());
    };
    let mut chain = vec![scope];
    while let Some(parent) = analysis.scopes[scope].parent {
        chain.push(parent);
        scope = parent;
    }
    let mut ctes = HashMap::new();
    for scope in chain.iter().rev() {
        ctes.extend(analysis.ctes(*scope, cursor, text));
    }
    let relation = |source: &Source| {
        if source.schema.is_none()
            && let Some(columns) = ctes.get(&source.name)
        {
            return columns.clone();
        }
        relations
            .iter()
            .find(|relation| {
                relation.name == source.name
                    && source
                        .schema
                        .as_ref()
                        .is_none_or(|schema| schema == &relation.schema)
            })
            .map_or_else(Vec::new, |relation| relation.columns.clone())
    };
    let mut candidates = BTreeSet::new();
    if let Some(qualifier) = qualifier {
        if let Some(source) = chain
            .iter()
            .flat_map(|scope| analysis.sources(*scope, cursor))
            .find(|source| source.alias == qualifier)
        {
            candidates.extend(relation(&source).into_iter().map(|name| (name, "column")));
        } else {
            candidates.extend(
                relations
                    .iter()
                    .filter(|relation| relation.schema == qualifier)
                    .map(|relation| (relation.name.clone(), "table")),
            );
        }
    } else {
        candidates.extend(ctes.keys().cloned().map(|name| (name, "table")));
        candidates.extend(
            relations
                .iter()
                .map(|relation| (relation.name.clone(), "table")),
        );
        candidates.extend(
            chain
                .iter()
                .flat_map(|scope| analysis.sources(*scope, cursor))
                .flat_map(|source| relation(&source))
                .map(|name| (name, "column")),
        );
    }
    let prefix = text[range.start..cursor]
        .trim_start_matches('"')
        .to_ascii_lowercase();
    let start_utf16 = text[..range.start].encode_utf16().count() as u32;
    let end_utf16 = text[..range.end].encode_utf16().count() as u32;
    Ok(candidates
        .into_iter()
        .filter(|(name, _)| name.to_ascii_lowercase().starts_with(&prefix))
        .take(150)
        .map(|(label, kind)| CompletionItem {
            insert_text: quote_identifier(&label),
            label,
            kind,
            start_utf16,
            end_utf16,
        })
        .collect())
}

pub fn format_sql(sql: &str) -> Result<String, AppError> {
    let tokens = lex(sql, false)?;
    let mut result = String::with_capacity(sql.len());
    let mut last = 0;
    let mut whitespace = 0;
    let mut depth = 0usize;
    for item in tokens {
        match &item.token {
            Token::Whitespace(Whitespace::Space | Whitespace::Tab | Whitespace::Newline) => {
                continue;
            }
            Token::LParen => depth += 1,
            Token::RParen => depth = depth.saturating_sub(1),
            _ => (),
        }
        if let Token::Word(word) = &item.token
            && word.quote_style.is_none()
            && word.keyword != Keyword::NoKeyword
        {
            let gap = &sql[whitespace..item.range.start];
            let clause = matches!(
                word.keyword,
                Keyword::FROM
                    | Keyword::WHERE
                    | Keyword::GROUP
                    | Keyword::ORDER
                    | Keyword::HAVING
                    | Keyword::LIMIT
                    | Keyword::OFFSET
                    | Keyword::RETURNING
                    | Keyword::UNION
            );
            if depth == 0
                && clause
                && !gap.is_empty()
                && gap.chars().all(|ch| ch == ' ' || ch == '\t')
            {
                result.push_str(&sql[last..whitespace]);
                result.push('\n');
            } else {
                result.push_str(&sql[last..item.range.start]);
            }
            result.push_str(&sql[item.range.clone()].to_ascii_uppercase());
            last = item.range.end;
        }
        whitespace = item.range.end;
    }
    result.push_str(&sql[last..]);
    Ok(result)
}
