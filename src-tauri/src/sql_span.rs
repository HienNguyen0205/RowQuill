use crate::{error::AppError, profiles::Engine};
use serde::{Deserialize, Serialize};
use std::ops::Range;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TextSelection {
    pub anchor_utf16: u32,
    pub focus_utf16: u32,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatementSpan {
    pub start_utf16: u32,
    pub end_utf16: u32,
}

pub(crate) fn utf16_offset(text: &str) -> u32 {
    text.encode_utf16().count() as u32
}

pub fn editor_position(sql: &str, statement_start_utf16: u32, server_position: u32) -> u32 {
    statement_start_utf16.saturating_add(
        sql.chars()
            .take(server_position.saturating_sub(1) as usize)
            .map(|character| character.len_utf16() as u32)
            .sum::<u32>(),
    )
}

pub(crate) fn byte_offset(text: &str, offset: u32) -> Result<usize, AppError> {
    let mut total = 0;
    for (index, character) in text.char_indices() {
        if total == offset {
            return Ok(index);
        }
        total += character.len_utf16() as u32;
        if total > offset {
            break;
        }
    }
    if total == offset {
        return Ok(text.len());
    }
    Err(AppError::new(
        "invalid_selection",
        "The SQL selection is no longer valid.",
        true,
    ))
}

fn incomplete() -> AppError {
    AppError::new(
        "incomplete_statement",
        "Close the SQL string, quoted identifier or comment before running.",
        false,
    )
}

fn identifier_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_' || !byte.is_ascii()
}
fn identifier_byte(byte: u8) -> bool {
    identifier_start(byte) || byte.is_ascii_digit()
}

fn quote_end(bytes: &[u8], mut i: usize, quote: u8, escapes: bool) -> Result<usize, AppError> {
    while let Some(byte) = bytes.get(i).copied() {
        i += 1;
        if escapes && byte == b'\\' {
            i += 1;
        } else if byte == quote {
            if bytes.get(i) != Some(&quote) {
                return Ok(i);
            }
            i += 1;
        }
    }
    Err(incomplete())
}

fn block_comment_end(bytes: &[u8], mut i: usize) -> Result<usize, AppError> {
    let mut depth = 1u32;
    while let Some(pair) = bytes.get(i..i + 2) {
        match pair {
            b"/*" => {
                depth += 1;
                i += 2;
            }
            b"*/" => {
                depth -= 1;
                i += 2;
                if depth == 0 {
                    return Ok(i);
                }
            }
            _ => i += 1,
        }
    }
    Err(incomplete())
}

pub(crate) fn starts_commit(mut sql: &str) -> bool {
    loop {
        sql = sql.trim_start_matches(|character: char| {
            character == ';' || character.is_ascii_whitespace()
        });
        if let Some(comment) = sql.strip_prefix("--") {
            sql = comment.find(['\r', '\n']).map_or("", |end| &comment[end..]);
        } else if sql.starts_with("/*") {
            let Ok(end) = block_comment_end(sql.as_bytes(), 2) else {
                return false;
            };
            sql = &sql[end..];
        } else {
            let keyword = sql
                .split(|character: char| {
                    character.is_ascii() && !identifier_byte(character as u8) && character != '$'
                })
                .next()
                .unwrap_or_default();
            return keyword.eq_ignore_ascii_case("commit") || keyword.eq_ignore_ascii_case("end");
        }
    }
}

fn dollar_end(text: &str, start: usize) -> Result<Option<usize>, AppError> {
    let bytes = text.as_bytes();
    let mut end = start + 1;
    if bytes.get(end).is_some_and(|byte| identifier_start(*byte)) {
        while bytes.get(end).is_some_and(|byte| identifier_byte(*byte)) {
            end += 1;
        }
    }
    if bytes.get(end) != Some(&b'$') {
        return Ok(None);
    }
    end += 1;
    let delimiter = &text[start..end];
    let close = text[end..].find(delimiter).ok_or_else(incomplete)?;
    Ok(Some(end + close + delimiter.len()))
}

fn word_end(bytes: &[u8], mut i: usize) -> usize {
    while bytes
        .get(i)
        .is_some_and(|byte| identifier_byte(*byte) || *byte == b'$')
    {
        i += 1;
    }
    i
}

fn line_comment(bytes: &[u8], i: usize, engine: Engine) -> bool {
    (engine == Engine::Mysql && bytes[i] == b'#')
        || (bytes[i..].starts_with(b"--")
            && (engine != Engine::Mysql || bytes.get(i + 2).is_none_or(|byte| *byte <= b' ')))
}

fn comment_end(text: &str, i: usize, engine: Engine) -> Result<usize, AppError> {
    if engine == Engine::Postgres {
        block_comment_end(text.as_bytes(), i + 2)
    } else {
        Ok(i + text[i + 2..].find("*/").ok_or_else(incomplete)? + 4)
    }
}

pub(crate) fn leading_keywords(mut sql: &str, engine: Engine) -> [String; 3] {
    sql = sql.trim_start_matches(|ch: char| ch == ';' || ch.is_ascii_whitespace());
    std::array::from_fn(|_| {
        loop {
            sql = sql.trim_start_matches(|ch: char| ch.is_ascii_whitespace());
            if sql.is_empty() {
                return String::new();
            }
            if line_comment(sql.as_bytes(), 0, engine) {
                sql = sql.find(['\r', '\n']).map_or("", |end| &sql[end..]);
            } else if sql.starts_with("/*") {
                let Ok(end) = comment_end(sql, 0, engine) else {
                    sql = "";
                    return String::new();
                };
                if engine == Engine::Mysql && sql.starts_with("/*!") {
                    let code = sql[3..end - 2].trim_start_matches(|ch: char| {
                        ch.is_ascii_digit() || ch.is_ascii_whitespace()
                    });
                    if !code.is_empty() {
                        sql = code;
                        continue;
                    }
                }
                sql = &sql[end..];
            } else {
                let end = word_end(sql.as_bytes(), 0);
                let word = sql[..end].to_ascii_uppercase();
                sql = if end == 0 { "" } else { &sql[end..] };
                return word;
            }
        }
    })
}

fn quoted_end(
    text: &str,
    i: usize,
    engine: Engine,
    legacy: bool,
) -> Result<Option<usize>, AppError> {
    let bytes = text.as_bytes();
    let end = match bytes[i] {
        quote @ (b'\'' | b'"') => quote_end(
            bytes,
            i + 1,
            quote,
            (quote == b'\'' || engine == Engine::Mysql) && legacy,
        )?,
        b'`' if engine != Engine::Postgres => quote_end(bytes, i + 1, b'`', false)?,
        b'[' if engine == Engine::Sqlite => i + text[i + 1..].find(']').ok_or_else(incomplete)? + 2,
        b'e' | b'E' if engine == Engine::Postgres && bytes.get(i + 1) == Some(&b'\'') => {
            quote_end(bytes, i + 2, b'\'', true)?
        }
        b'$' if engine == Engine::Postgres => return dollar_end(text, i),
        _ => return Ok(None),
    };
    Ok(Some(end))
}

fn expects_value(word: &str) -> bool {
    // PostgreSQL keywords that a value can follow, so a ? after them is a parameter.
    const WORDS: &str = " all and as between by case date default distinct else escape first for from having ilike in \
         interval like limit next not offset on or password returning select set symmetric then time \
         timestamp timestamptz to until using when where zone ";
    WORDS.contains(&format!(" {} ", word.to_ascii_lowercase()))
}

pub(crate) fn parameter_ranges(
    sql: &str,
    engine: Engine,
    legacy: bool,
) -> Result<Vec<Range<usize>>, AppError> {
    let bytes = sql.as_bytes();
    let mut ranges = Vec::new();
    let mut i = 0;
    // Whether the last token was a value. PostgreSQL reads a ? after one as an operator.
    let mut value = false;
    while i < bytes.len() {
        if line_comment(bytes, i, engine) {
            i = sql[i..]
                .find(|ch| line_end(ch, engine))
                .map_or(bytes.len(), |end| i + end);
        } else if bytes[i..].starts_with(b"/*") {
            i = comment_end(sql, i, engine).unwrap_or(bytes.len());
        } else if bytes[i] == b'?' {
            // shortcut: the prefix operators ?- and ?| count as parameters, write OPERATOR(pg_catalog.?-) for them.
            if engine == Engine::Postgres && (value || (i > 0 && bytes[i - 1] == b'@')) {
                i += bytes[i..].iter().take_while(|byte| **byte == b'?').count();
                value = false;
            } else {
                if !bytes.get(i + 1).is_some_and(u8::is_ascii_digit) {
                    ranges.push(i..i + 1);
                }
                i += 1;
                value = true;
            }
        } else if bytes[i] == b':'
            && (i == 0 || (!identifier_byte(bytes[i - 1]) && !matches!(bytes[i - 1], b':' | b'$')))
            && bytes
                .get(i + 1)
                .is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_')
        {
            let end = word_end(bytes, i + 1);
            if bytes[i + 1..end]
                .iter()
                .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
            {
                ranges.push(i..end);
            }
            i = end;
            value = true;
        } else {
            i = match quoted_end(sql, i, engine, legacy) {
                Ok(Some(end)) => {
                    value = true;
                    end
                }
                Err(_) => bytes.len(),
                Ok(None) if identifier_start(bytes[i]) => {
                    let end = word_end(bytes, i + 1);
                    value = (i > 0 && bytes[i - 1] == b'.') || !expects_value(&sql[i..end]);
                    end
                }
                Ok(None) => {
                    if !bytes[i].is_ascii_whitespace() {
                        value = matches!(bytes[i], b'0'..=b'9' | b')' | b']' | b'.');
                    }
                    i + 1
                }
            };
        }
        if ranges.len() > 16_384 {
            return Err(AppError::new(
                "query_parameters",
                "The query has too many parameter references.",
                false,
            ));
        }
    }
    Ok(ranges)
}

fn line_end(ch: char, engine: Engine) -> bool {
    ch == '\n' || (ch == '\r' && engine == Engine::Postgres)
}

pub(crate) fn sqlite_word(mut text: &str) -> (&str, &str) {
    loop {
        text = text.trim_start_matches(|character: char| {
            character.is_ascii_whitespace() || character == '\u{feff}'
        });
        if let Some(line) = text.strip_prefix("--") {
            text = line.find('\n').map_or("", |end| &line[end..]);
        } else if let Some(comment) = text.strip_prefix("/*") {
            text = comment.find("*/").map_or("", |end| &comment[end + 2..]);
        } else {
            let end = text
                .bytes()
                .take_while(|byte| identifier_byte(*byte) || *byte == b'$')
                .count();
            return text.split_at(end);
        }
    }
}

fn starts_sqlite_trigger(text: &str) -> bool {
    let (mut keyword, mut tail) = sqlite_word(text);
    if keyword.eq_ignore_ascii_case("explain") {
        (keyword, tail) = sqlite_word(tail);
        if keyword.eq_ignore_ascii_case("query") {
            let (plan, rest) = sqlite_word(tail);
            if !plan.eq_ignore_ascii_case("plan") {
                return false;
            }
            (keyword, tail) = sqlite_word(rest);
        }
    }
    if !keyword.eq_ignore_ascii_case("create") {
        return false;
    }
    (keyword, tail) = sqlite_word(tail);
    if keyword.eq_ignore_ascii_case("temp") || keyword.eq_ignore_ascii_case("temporary") {
        (keyword, _) = sqlite_word(tail);
    }
    keyword.eq_ignore_ascii_case("trigger")
}

#[derive(PartialEq)]
enum Block {
    Body,
    Case,
}

#[derive(Default)]
struct Compound {
    enabled: bool,
    mysql_routine: bool,
    postgres_routine: bool,
    blocks: Vec<Block>,
    parens: usize,
    fresh: bool,
}

impl Compound {
    fn token(
        &mut self,
        engine: Engine,
        first: bool,
        token: &str,
        tail: &str,
    ) -> Result<usize, AppError> {
        if first {
            if engine == Engine::Mysql && token.eq_ignore_ascii_case("delimiter") {
                return Err(compound_statement());
            }
            self.enabled = engine != Engine::Sqlite
                && (token.eq_ignore_ascii_case("create")
                    || (engine == Engine::Mysql && token.eq_ignore_ascii_case("alter")));
            if self.enabled && engine == Engine::Postgres {
                self.postgres_routine = postgres_creates_routine(tail)?;
            }
        }
        if !self.enabled {
            return Ok(0);
        }
        let word = |name| token.eq_ignore_ascii_case(name);
        let mut skip = 0;
        let fresh = std::mem::take(&mut self.fresh);
        if engine == Engine::Postgres {
            match token {
                "(" => self.parens += 1,
                ")" => self.parens = self.parens.saturating_sub(1),
                _ => (),
            }
        } else if ["procedure", "function", "trigger", "event"]
            .into_iter()
            .any(word)
        {
            self.mysql_routine = true;
        }
        if word("begin") {
            let (next, rest) = if self.postgres_routine && self.parens == 0 {
                compound_word(tail, Engine::Postgres)?
            } else {
                ("", tail)
            };
            if self.mysql_routine || next.eq_ignore_ascii_case("atomic") {
                self.blocks.push(Block::Body);
                self.fresh = true;
                if engine == Engine::Postgres {
                    skip = tail.len() - rest.len();
                }
            }
        } else if word("case") && !self.blocks.is_empty() {
            self.blocks.push(Block::Case);
        } else if word("end") {
            let (next, rest) = if engine == Engine::Mysql {
                compound_word(tail, Engine::Mysql)?
            } else {
                ("", tail)
            };
            if engine == Engine::Mysql
                && ["if", "loop", "while", "repeat"]
                    .iter()
                    .any(|name| next.eq_ignore_ascii_case(name))
            {
                return Ok(tail.len() - rest.len());
            }
            match self.blocks.last() {
                Some(Block::Case) => {
                    self.blocks.pop();
                    if engine == Engine::Mysql && next.eq_ignore_ascii_case("case") {
                        skip = tail.len() - rest.len();
                    }
                }
                Some(Block::Body)
                    if fresh && !(engine == Engine::Mysql && next.eq_ignore_ascii_case("case")) =>
                {
                    self.blocks.pop();
                }
                _ => (),
            }
        } else if self.mysql_routine
            && self.blocks.is_empty()
            && ["then", "while", "loop", "repeat"].into_iter().any(word)
        {
            return Err(compound_statement());
        }
        Ok(skip)
    }

    fn inside(&self) -> bool {
        self.parens > 0 || !self.blocks.is_empty()
    }
}

fn postgres_creates_routine(text: &str) -> Result<bool, AppError> {
    let (mut kind, tail) = compound_word(text, Engine::Postgres)?;
    if kind.eq_ignore_ascii_case("or") {
        let (replace, tail) = compound_word(tail, Engine::Postgres)?;
        if !replace.eq_ignore_ascii_case("replace") {
            return Ok(false);
        }
        (kind, _) = compound_word(tail, Engine::Postgres)?;
    }
    Ok(kind.eq_ignore_ascii_case("function") || kind.eq_ignore_ascii_case("procedure"))
}

fn compound_word(mut text: &str, engine: Engine) -> Result<(&str, &str), AppError> {
    loop {
        text = text.trim_start_matches(|character: char| character.is_ascii_whitespace());
        if let Some(comment) = text.strip_prefix("/*") {
            if engine == Engine::Postgres {
                text = &text[block_comment_end(text.as_bytes(), 2)?..];
            } else if comment.starts_with('!') {
                return Err(compound_statement());
            } else {
                text = &comment[comment.find("*/").ok_or_else(incomplete)? + 2..];
            }
        } else if (engine == Engine::Mysql && text.starts_with('#'))
            || text.strip_prefix("--").is_some_and(|tail| {
                engine != Engine::Mysql || tail.as_bytes().first().is_none_or(|byte| *byte <= b' ')
            })
        {
            text = text
                .find(|ch| line_end(ch, engine))
                .map_or("", |newline| &text[newline..]);
        } else {
            let end = text
                .bytes()
                .take_while(|&byte| identifier_byte(byte) || byte == b'$')
                .count();
            return Ok(text.split_at(end));
        }
    }
}

fn compound_statement() -> AppError {
    AppError::new(
        "compound_statement",
        "Select the whole routine definition to run it. RowQuill cannot tell where this statement ends.",
        false,
    )
}

fn statements(
    text: &str,
    through: Option<usize>,
    legacy_strings: bool,
    engine: Engine,
) -> Result<Vec<Range<usize>>, AppError> {
    let mut ranges = Vec::new();
    scan_statements(text, through, legacy_strings, engine, &mut ranges, false)?;
    Ok(ranges)
}

/// Editor features retain the completed statements and the recognizable tail of a draft.
pub(crate) fn editor_statement_ranges(text: &str, engine: Engine) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let _ = scan_statements(
        text,
        None,
        engine == Engine::Mysql,
        engine,
        &mut ranges,
        true,
    );
    ranges
}

fn scan_statements(
    text: &str,
    through: Option<usize>,
    legacy_strings: bool,
    engine: Engine,
    ranges: &mut Vec<Range<usize>>,
    tolerant: bool,
) -> Result<(), AppError> {
    let bytes = text.as_bytes();
    let mut start = None;
    let mut sqlite_trigger_segment = None;
    let mut compound = Compound::default();
    let mut i = 0;
    while let Some(byte) = bytes.get(i).copied() {
        if start.is_none()
            && !ranges.is_empty()
            && through.is_some_and(|caret| i > caret || (i == caret && byte.is_ascii_whitespace()))
        {
            break;
        }
        if start.is_none()
            && !byte.is_ascii()
            && let Some(character) = text[i..].chars().next()
            && character.is_whitespace()
        {
            i += character.len_utf8();
            continue;
        }
        match byte {
            value if value.is_ascii_whitespace() => i += 1,
            0xef if engine == Engine::Sqlite && bytes[i..].starts_with(&[0xef, 0xbb, 0xbf]) => {
                i += 3
            }
            b'#' | b'-' if line_comment(bytes, i, engine) => {
                i += 1;
                while bytes
                    .get(i)
                    .is_some_and(|byte| !line_end(char::from(*byte), engine))
                {
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                // An executable comment may supply a routine keyword or part of its body.
                if engine == Engine::Mysql
                    && bytes.get(i + 2) == Some(&b'!')
                    && (start.is_none() || compound.enabled)
                {
                    if tolerant {
                        start.get_or_insert(i);
                        break;
                    }
                    return Err(compound_statement());
                }
                match comment_end(text, i, engine) {
                    Ok(end) => i = end,
                    Err(_) if tolerant => break,
                    Err(error) => return Err(error),
                }
            }
            b';' => {
                i += 1;
                if let Some(segment) = sqlite_trigger_segment {
                    // Only an END token after the preceding body delimiter ends a trigger.
                    let (word, rest) = sqlite_word(&text[segment..i - 1]);
                    if !word.eq_ignore_ascii_case("end") || sqlite_word(rest) != ("", "") {
                        sqlite_trigger_segment = Some(i);
                        continue;
                    }
                    sqlite_trigger_segment = None;
                }
                if compound.inside() {
                    compound.fresh = true;
                    continue;
                }
                compound = Compound::default();
                if let Some(start) = start.take() {
                    ranges.push(start..i);
                }
            }
            _ => {
                if engine == Engine::Sqlite && start.is_none() && starts_sqlite_trigger(&text[i..])
                {
                    sqlite_trigger_segment = Some(i);
                }
                let token_start = i;
                let first = start.is_none();
                start.get_or_insert(i);
                let quoted = match quoted_end(text, i, engine, legacy_strings) {
                    Ok(quoted) => quoted,
                    Err(_) if tolerant => break,
                    Err(error) => return Err(error),
                };
                let word = quoted.is_none() && identifier_start(byte);
                i = match quoted {
                    Some(end) => end,
                    None if word => word_end(bytes, i + 1),
                    None => i + 1,
                };
                if word || matches!(byte, b'(' | b')') {
                    match compound.token(engine, first, &text[token_start..i], &text[i..]) {
                        Ok(skip) => i += skip,
                        Err(_) if tolerant => break,
                        Err(error) => return Err(error),
                    }
                } else {
                    compound.fresh = false;
                }
            }
        }
    }
    if !tolerant && !compound.blocks.is_empty() {
        return Err(compound_statement());
    }
    if !tolerant && let Some(segment) = sqlite_trigger_segment {
        let (word, rest) = sqlite_word(&text[segment..]);
        if !word.eq_ignore_ascii_case("end") || sqlite_word(rest) != ("", "") {
            return Err(incomplete());
        }
    }
    if let Some(start) = start {
        ranges.push(start..text.trim_end().len());
    }
    Ok(())
}

fn empty() -> AppError {
    AppError::new(
        "no_statement",
        "Place the cursor in a SQL statement or select one.",
        false,
    )
}

pub fn resolve_statement(text: &str, selection: TextSelection) -> Result<StatementSpan, AppError> {
    resolve_for_engine(text, selection, Engine::Postgres)
}

pub fn resolve_for_engine(
    text: &str,
    selection: TextSelection,
    engine: Engine,
) -> Result<StatementSpan, AppError> {
    resolve_with_escapes(text, selection, engine, None)
}

/// `escapes` says whether the MySQL session reads a backslash as an escape, if that is known.
pub(crate) fn resolve_with_escapes(
    text: &str,
    selection: TextSelection,
    engine: Engine,
    escapes: Option<bool>,
) -> Result<StatementSpan, AppError> {
    let start_utf16 = selection.anchor_utf16.min(selection.focus_utf16);
    let end_utf16 = selection.anchor_utf16.max(selection.focus_utf16);
    let start = byte_offset(text, start_utf16)?;
    let end = byte_offset(text, end_utf16)?;
    if start != end {
        // Non-PostgreSQL engines validate the selected text with their own prepare protocol.
        if engine != Engine::Postgres && !text[start..end].trim().is_empty() {
            return Ok(StatementSpan {
                start_utf16,
                end_utf16,
            });
        }
        return match statements(&text[start..end], None, false, engine)?.len() {
            0 => Err(empty()),
            1 => Ok(StatementSpan {
                start_utf16,
                end_utf16,
            }),
            _ => Err(AppError::new(
                "multiple_statements",
                "Select one statement or place the cursor in the statement to run.",
                false,
            )),
        };
    }
    let legacy = escapes.unwrap_or(engine == Engine::Mysql);
    let spans = statements(text, Some(start), legacy, engine)?;
    if engine == Engine::Mysql
        && escapes.is_none()
        && text.contains('\\')
        && statements(text, Some(start), false, engine)
            .is_ok_and(|alternative| alternative != spans)
    {
        return Err(AppError::new(
            "ambiguous_statement",
            "Select the statement explicitly when MySQL backslash escaping changes its boundary.",
            false,
        ));
    }
    let range = spans
        .iter()
        .find(|range| range.contains(&start))
        .or_else(|| spans.iter().rev().find(|range| range.start <= start))
        .or_else(|| spans.first())
        .ok_or_else(empty)?;
    Ok(StatementSpan {
        start_utf16: utf16_offset(&text[..range.start]),
        end_utf16: utf16_offset(&text[..range.end]),
    })
}

pub fn validate_single_query(sql: &str) -> Result<(), AppError> {
    resolve_statement(
        sql,
        TextSelection {
            anchor_utf16: 0,
            focus_utf16: utf16_offset(sql),
        },
    )?;
    // A session can change standard_conforming_strings between runs. Keep the
    // single-statement guarantee under either interpretation of backslashes.
    if sql.contains('\\')
        && statements(sql, None, true, Engine::Postgres).is_ok_and(|ranges| ranges.len() > 1)
    {
        return Err(AppError::new(
            "ambiguous_statement",
            "This SQL may contain multiple statements when backslash escapes are enabled. Use an explicit E-prefixed or dollar-quoted string.",
            false,
        ));
    }
    Ok(())
}

pub(crate) fn sqlite_query_span(sql: &str) -> Result<Range<usize>, AppError> {
    match statements(sql, None, false, Engine::Sqlite)?.as_slice() {
        [] => Err(empty()),
        [span] => Ok(span.clone()),
        _ => Err(AppError::new(
            "multiple_statements",
            "Select one statement or place the cursor in the statement to run.",
            false,
        )),
    }
}

fn checked_script(sql: &str, engine: Engine, escapes: bool) -> Result<Vec<Range<usize>>, AppError> {
    let ranges = statements(sql, None, escapes, engine)?;
    if ranges.is_empty() {
        return Err(empty());
    }
    if ranges.len() > 200 {
        return Err(AppError::new(
            "script_size",
            "Run up to 200 SQL statements at a time.",
            false,
        ));
    }
    Ok(ranges)
}

pub(crate) fn script_ranges(sql: &str, engine: Engine) -> Result<Vec<Range<usize>>, AppError> {
    let ranges = checked_script(sql, engine, engine == Engine::Mysql)?;
    if engine == Engine::Postgres
        && sql.contains('\\')
        && statements(sql, None, true, engine).is_ok_and(|alternative| alternative != ranges)
    {
        return Err(AppError::new(
            "ambiguous_statement",
            "Use explicit E-prefixed or dollar-quoted strings to disambiguate script boundaries.",
            false,
        ));
    }
    Ok(ranges)
}

/// `escapes` is false when the session runs with NO_BACKSLASH_ESCAPES.
pub(crate) fn mysql_script_ranges(sql: &str, escapes: bool) -> Result<Vec<Range<usize>>, AppError> {
    let ranges = checked_script(sql, Engine::Mysql, escapes)?;
    // The script can switch the mode before it reaches a later string.
    if sql.to_ascii_lowercase().contains("sql_mode")
        && !statements(sql, None, !escapes, Engine::Mysql)
            .is_ok_and(|alternative| alternative == ranges)
    {
        return Err(AppError::new(
            "ambiguous_statement",
            "Run the statements one at a time when a script that sets sql_mode also uses backslashes in strings.",
            false,
        ));
    }
    Ok(ranges)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_split_by_engine_rules() {
        let split = |engine, sql: &str| {
            script_ranges(sql, engine).map(|ranges| {
                ranges
                    .into_iter()
                    .map(|range| sql[range].to_owned())
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(
            split(Engine::Mysql, "SELECT 'a;b'; # x;\nSELECT `c;d`; -- end").unwrap(),
            ["SELECT 'a;b';", "SELECT `c;d`;"]
        );
        let trigger = "CREATE TRIGGER t AFTER INSERT ON a BEGIN DELETE FROM b; DELETE FROM c; END;";
        assert!(split(Engine::Sqlite, trigger.trim_end_matches(';')).is_ok());
        assert!(
            split(
                Engine::Sqlite,
                &format!(
                    "INSERT INTO t VALUES(1); {}",
                    trigger.trim_end_matches("END;")
                )
            )
            .is_err()
        );
        for engine in [Engine::Mysql, Engine::Sqlite] {
            assert_eq!(
                split(engine, "SELECT 1; -- comment\rDELETE FROM t;\r\nSELECT 2;").unwrap(),
                ["SELECT 1;", "SELECT 2;"]
            );
        }
        assert_eq!(
            split(Engine::Sqlite, &format!("{trigger}\nSELECT 1;")).unwrap(),
            [trigger, "SELECT 1;"]
        );
        for (engine, sql, code) in [
            (
                Engine::Mysql,
                "DELIMITER //\nSELECT 1//",
                "compound_statement",
            ),
            (
                Engine::Mysql,
                "SELECT 1;\n/*!40101 SET NAMES utf8mb4 */;",
                "compound_statement",
            ),
            (Engine::Sqlite, " -- nothing\n", "no_statement"),
        ] {
            assert_eq!(split(engine, sql).unwrap_err().code, code, "{sql}");
        }
        assert_eq!(
            split(Engine::Sqlite, &"SELECT 1;".repeat(201))
                .unwrap_err()
                .code,
            "script_size"
        );
    }

    #[test]
    fn mysql_scripts_follow_the_escape_mode() {
        let split = |sql: &str, escapes| {
            mysql_script_ranges(sql, escapes)
                .map(|ranges| {
                    ranges
                        .into_iter()
                        .map(|range| sql[range].to_owned())
                        .collect::<Vec<_>>()
                })
                .map_err(|error| error.code)
        };
        let sql = r"INSERT INTO t VALUES(1); SELECT 'a\'b'";
        assert_eq!(
            split(sql, true).unwrap(),
            ["INSERT INTO t VALUES(1);", r"SELECT 'a\'b'"]
        );
        assert_eq!(split(sql, false), Err("incomplete_statement"));
        let sql = r"SELECT 'a\'; SELECT 2; -- '";
        assert_eq!(split(sql, true).unwrap(), [sql]);
        assert_eq!(split(sql, false).unwrap(), [r"SELECT 'a\';", "SELECT 2;"]);
        // The script can change the mode itself, so its later boundaries are unknown.
        for escapes in [true, false] {
            assert_eq!(
                split(&format!("SET SQL_MODE = ''; {sql}"), escapes),
                Err("ambiguous_statement")
            );
        }
        assert_eq!(
            split(r"SET sql_mode = ''; SELECT 'a\\b';", true)
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn script_keeps_an_atomic_body_whole() {
        let routine =
            "CREATE FUNCTION f() RETURNS void BEGIN ATOMIC DELETE FROM a; DELETE FROM b; END;";
        let script = format!("{routine}\nSELECT 2;");
        let spans = script_ranges(&script, Engine::Postgres).unwrap();
        assert_eq!(
            [&script[spans[0].clone()], &script[spans[1].clone()]],
            [routine, "SELECT 2;"]
        );
        assert_eq!(spans.len(), 2);
    }

    #[test]
    fn script_does_not_run_trailing_unicode_whitespace() {
        let ranges = script_ranges("SELECT 1; \u{a0}", Engine::Postgres).unwrap();
        assert_eq!(ranges.len(), 1);
        assert_eq!(ranges[0], 0..9);
    }
}
