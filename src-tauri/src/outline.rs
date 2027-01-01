use crate::{
    profiles::Engine,
    sql_assist::dialect,
    sql_ide::{Source, parse},
    sql_span::{editor_statement_ranges, utf16_offset},
};
use serde::Serialize;
use sqlparser::{
    ast::{Query, Spanned, Statement, Visit, Visitor},
    keywords::Keyword,
    tokenizer::{Span, Token, TokenWithSpan, Tokenizer},
};
use std::ops::ControlFlow;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutlineEntry {
    pub parent: Option<usize>,
    pub kind: &'static str,
    pub label: String,
    pub line: u32,
    pub start_utf16: u32,
    pub end_utf16: u32,
}

pub fn outline(engine: Engine, sql: &str) -> Vec<OutlineEntry> {
    let mut result = Vec::new();
    let mut end = 0;
    let mut utf16 = 0;
    let mut line = 1;
    for range in editor_statement_ranges(sql, engine) {
        let gap = &sql[end..range.start];
        utf16 += utf16_offset(gap);
        line += line_breaks(gap);
        let statement = &sql[range.clone()];
        let statement_end = utf16 + utf16_offset(statement);
        let root = result.len();
        let parsed = (statement.len() <= 256 * 1024)
            .then(|| parse(statement, engine).ok())
            .flatten();
        let (kind, label) = label(statement, engine, parsed.as_ref());
        result.push(OutlineEntry {
            parent: None,
            kind,
            label,
            line,
            start_utf16: utf16,
            end_utf16: statement_end,
        });

        let mut ctes = Ctes::default();
        if let Some(statement) = parsed {
            let _ = statement.visit(&mut ctes);
        } else if let Some(cte) = draft_cte(statement, engine) {
            ctes.0.push(cte);
        }
        if !ctes.0.is_empty() {
            ctes.0.sort_by_key(|(span, _)| span.start);
            let source = Source::new(statement, utf16);
            let mut parents = vec![(root, statement_end)];
            for (span, label) in ctes.0 {
                let Some((_, start_utf16)) = source.point(span.start) else {
                    continue;
                };
                let end_utf16 = source
                    .point(span.end)
                    .map_or(statement_end, |(_, offset)| offset);
                while parents.last().is_some_and(|(_, end)| start_utf16 >= *end) {
                    parents.pop();
                }
                let parent = parents.last().map_or(root, |(id, _)| *id);
                parents.push((result.len(), end_utf16));
                result.push(OutlineEntry {
                    parent: Some(parent),
                    kind: "cte",
                    label,
                    line: line + span.start.line.saturating_sub(1) as u32,
                    start_utf16,
                    end_utf16,
                });
            }
        }
        line += line_breaks(statement);
        end = range.end;
        utf16 = statement_end;
    }
    result
}

fn line_breaks(text: &str) -> u32 {
    text.bytes()
        .enumerate()
        .filter(|&(index, byte)| {
            byte == b'\n' || (byte == b'\r' && text.as_bytes().get(index + 1) != Some(&b'\n'))
        })
        .count() as u32
}

#[derive(Default)]
struct Ctes(Vec<(Span, String)>);

impl Visitor for Ctes {
    type Break = ();

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
        if let Some(with) = &query.with {
            self.0.extend(
                with.cte_tables
                    .iter()
                    .map(|cte| (cte.span(), cte.alias.name.to_string())),
            );
        }
        ControlFlow::Continue(())
    }
}

fn prefix_tokens(sql: &str, engine: Engine) -> Vec<TokenWithSpan> {
    let sample = &sql[..sql.floor_char_boundary(sql.len().min(4096))];
    let mut tokens = Vec::new();
    // The tokenizer preserves complete tokens in the output buffer on error.
    let _ = Tokenizer::new(dialect(engine), sample).tokenize_with_location_into_buf(&mut tokens);
    tokens.retain(|token| !matches!(token.token, Token::Whitespace(_)));
    tokens
}

fn keyword(token: &TokenWithSpan) -> Keyword {
    match &token.token {
        Token::Word(word) if word.quote_style.is_none() => word.keyword,
        _ => Keyword::NoKeyword,
    }
}

fn draft_cte(sql: &str, engine: Engine) -> Option<(Span, String)> {
    let tokens = prefix_tokens(sql, engine);
    let (first, tail) = tokens.split_first()?;
    if keyword(first) != Keyword::WITH {
        return None;
    }
    let tail = if tail
        .first()
        .is_some_and(|token| keyword(token) == Keyword::RECURSIVE)
    {
        &tail[1..]
    } else {
        tail
    };
    let (name, body) = tail.split_first()?;
    if !matches!(name.token, Token::Word(_))
        || !body.iter().any(|token| keyword(token) == Keyword::AS)
    {
        return None;
    }
    Some((
        Span::new(name.span.start, sqlparser::tokenizer::Location::empty()),
        name.token.to_string(),
    ))
}

fn label(sql: &str, engine: Engine, parsed: Option<&Statement>) -> (&'static str, String) {
    match parsed {
        Some(Statement::CreateFunction(function)) => return ("routine", function.name.to_string()),
        Some(Statement::CreateProcedure { name, .. }) => return ("routine", name.to_string()),
        _ => {}
    }
    let tokens = prefix_tokens(sql, engine);
    if let [first, rest @ ..] = tokens.as_slice()
        && keyword(first) == Keyword::CREATE
    {
        let rest = match rest {
            [or, replace, rest @ ..]
                if keyword(or) == Keyword::OR && keyword(replace) == Keyword::REPLACE =>
            {
                rest
            }
            _ => rest,
        };
        if let [kind, name, rest @ ..] = rest
            && matches!(keyword(kind), Keyword::FUNCTION | Keyword::PROCEDURE)
            && matches!(name.token, Token::Word(_))
        {
            let mut label = name.token.to_string();
            for [dot, part] in rest.as_chunks().0 {
                if !matches!(dot.token, Token::Period) || !matches!(part.token, Token::Word(_)) {
                    break;
                }
                label.push('.');
                label.push_str(&part.token.to_string());
            }
            return ("routine", label);
        }
    }
    let label = sql
        .split_whitespace()
        .map(|part| part.chars().take(82).collect::<String>())
        .scan(0, |count, part| {
            if *count >= 82 {
                return None;
            }
            *count += part.chars().count() + 1;
            Some(part)
        })
        .collect::<Vec<_>>()
        .join(" ");
    let label = if label.chars().count() > 82 {
        format!("{}…", label.chars().take(81).collect::<String>())
    } else {
        label
    };
    ("statement", label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn e04_outline_preserves_routine_boundaries_and_has_no_script_limit() {
        let document = format!(
            "SELECT '🪶;';\r\nCREATE FUNCTION n.f() RETURNS void LANGUAGE plpgsql AS $body$ BEGIN PERFORM 1; PERFORM 2; END; $body$;\r\n{}",
            "SELECT 1;\r\n".repeat(498)
        );
        let entries = outline(Engine::Postgres, &document);
        assert_eq!(entries.len(), 500);
        assert_eq!(entries[1].label, "n.f");
        assert_eq!(
            entries[1].start_utf16,
            "SELECT '🪶;';\r\n".encode_utf16().count() as u32
        );
        assert_eq!(entries[2].line, 3);
    }

    #[test]
    fn e04_outline_nests_ctes_and_keeps_incomplete_sql() {
        let entries = outline(
            Engine::Postgres,
            "WITH outer_name AS (WITH inner_name AS (SELECT 1) SELECT * FROM inner_name) SELECT * FROM outer_name; SELECT 'broken",
        );
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[1].parent, Some(0));
        assert_eq!(entries[2].parent, Some(1));
        assert_eq!(entries[3].parent, None);
        let draft = outline(Engine::Postgres, "WITH pending AS (SELECT '");
        assert_eq!(draft[1].label, "pending");
    }
}
