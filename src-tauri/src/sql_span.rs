use crate::error::AppError;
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

fn utf16_offset(text: &str) -> u32 {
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

fn byte_offset(text: &str, offset: u32) -> Result<usize, AppError> {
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

fn statements(
    text: &str,
    through: Option<usize>,
    legacy_strings: bool,
) -> Result<Vec<Range<usize>>, AppError> {
    let bytes = text.as_bytes();
    let mut ranges = Vec::new();
    let mut start = None;
    let mut i = 0;
    while let Some(byte) = bytes.get(i).copied() {
        if start.is_none()
            && !ranges.is_empty()
            && through.is_some_and(|caret| i > caret || (i == caret && byte.is_ascii_whitespace()))
        {
            break;
        }
        match byte {
            value if value.is_ascii_whitespace() => i += 1,
            b'-' if bytes.get(i + 1) == Some(&b'-') => {
                i += 2;
                while bytes
                    .get(i)
                    .is_some_and(|byte| !matches!(byte, b'\n' | b'\r'))
                {
                    i += 1;
                }
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => i = block_comment_end(bytes, i + 2)?,
            b';' => {
                i += 1;
                if let Some(start) = start.take() {
                    ranges.push(start..i);
                }
            }
            _ => {
                start.get_or_insert(i);
                i = match byte {
                    b'\'' | b'"' => quote_end(bytes, i + 1, byte, byte == b'\'' && legacy_strings)?,
                    b'e' | b'E' if bytes.get(i + 1) == Some(&b'\'') => {
                        quote_end(bytes, i + 2, b'\'', true)?
                    }
                    b'$' => dollar_end(text, i)?.unwrap_or(i + 1),
                    value if identifier_start(value) => {
                        i += 1;
                        while bytes
                            .get(i)
                            .is_some_and(|byte| identifier_byte(*byte) || *byte == b'$')
                        {
                            i += 1;
                        }
                        i
                    }
                    _ => i + 1,
                };
            }
        }
    }
    if let Some(start) = start {
        ranges.push(start..text.trim_end().len());
    }
    Ok(ranges)
}

fn empty() -> AppError {
    AppError::new(
        "no_statement",
        "Place the cursor in a SQL statement or select one.",
        false,
    )
}

pub fn resolve_statement(text: &str, selection: TextSelection) -> Result<StatementSpan, AppError> {
    let start_utf16 = selection.anchor_utf16.min(selection.focus_utf16);
    let end_utf16 = selection.anchor_utf16.max(selection.focus_utf16);
    let start = byte_offset(text, start_utf16)?;
    let end = byte_offset(text, end_utf16)?;
    if start != end {
        return match statements(&text[start..end], None, false)?.len() {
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
    let spans = statements(text, Some(start), false)?;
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
    if sql.contains('\\') && statements(sql, None, true).is_ok_and(|ranges| ranges.len() > 1) {
        return Err(AppError::new(
            "ambiguous_statement",
            "This SQL may contain multiple statements when backslash escapes are enabled. Use an explicit E-prefixed or dollar-quoted string.",
            false,
        ));
    }
    Ok(())
}

pub(crate) fn script_ranges(sql: &str) -> Result<Vec<Range<usize>>, AppError> {
    let ranges = statements(sql, None, false)?;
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
    if sql.contains('\\') && statements(sql, None, true).is_ok_and(|legacy| legacy != ranges) {
        return Err(AppError::new(
            "ambiguous_statement",
            "Use explicit E-prefixed or dollar-quoted strings to disambiguate script boundaries.",
            false,
        ));
    }
    Ok(ranges)
}
