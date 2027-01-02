use super::{importable, issue, qualified};
use crate::{
    catalog::ObjectRef,
    driver::identifier,
    error::AppError,
    profiles::Engine,
    schema_tools::{ColumnShape, RelationShape},
};
use serde::{Deserialize, Serialize};
use sqlparser::{
    dialect::SQLiteDialect,
    keywords::Keyword,
    tokenizer::{Token, Tokenizer},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

pub const VERSION: u8 = 1;
const MAX_ROWS: usize = 2_000;
const MAX_COLUMNS: usize = 128;
pub const MAX_TABLES: usize = 20;
const MAX_BYTES: usize = 8 * 1024 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum Rule {
    Integer { minimum: String, maximum: String },
    Text { prefix: String },
    Date { first: String, days: u32 },
    Uuid,
    Null,
    ForeignKey,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ColumnRule {
    pub column: String,
    pub rule: Rule,
    pub unique: bool,
    pub null_percent: u8,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TableRequest {
    pub object: ObjectRef,
    pub rows: usize,
    pub columns: Vec<ColumnRule>,
}

pub struct GeneratorPlan {
    pub engine: Engine,
    pub tables: Vec<(RelationShape, TableRequest)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GeneratedRow(pub Vec<Option<String>>);

#[derive(Debug)]
pub struct GeneratedTable {
    pub object: ObjectRef,
    pub columns: Vec<String>,
    pub rows: Vec<GeneratedRow>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TablePreview<'a> {
    object: &'a ObjectRef,
    columns: &'a [String],
    rows: usize,
    sample: Vec<&'a [Option<String>]>,
}

impl GeneratedTable {
    pub fn preview(&self) -> TablePreview<'_> {
        TablePreview {
            object: &self.object,
            columns: &self.columns,
            rows: self.rows.len(),
            sample: self
                .rows
                .iter()
                .take(20)
                .map(|row| row.0.as_slice())
                .collect(),
        }
    }
}

// SplitMix64 with fixed parameters. Keep this sequence stable for VERSION 1.
fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e3779b97f4a7c15);
    let mut bits = *state;
    bits = (bits ^ (bits >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    bits = (bits ^ (bits >> 27)).wrapping_mul(0x94d049bb133111eb);
    bits ^ (bits >> 31)
}

fn key(object: &ObjectRef) -> (Option<&str>, &str) {
    (object.schema.as_deref(), &object.name)
}

fn dependencies(plan: &GeneratorPlan) -> Result<Vec<usize>, AppError> {
    let mut pending: BTreeMap<_, _> = plan
        .tables
        .iter()
        .enumerate()
        .map(|(index, (table, _))| (key(&table.object), index))
        .collect();
    if pending.len() != plan.tables.len() {
        return Err(issue("generator_plan", "Select each table only once."));
    }
    let mut sorted = Vec::new();
    while !pending.is_empty() {
        let ready = pending.iter().find(|(_, index)| {
            let (table, request) = &plan.tables[**index];
            table.foreign_keys.iter().all(|foreign| {
                foreign.columns.iter().all(|column| {
                    request
                        .columns
                        .iter()
                        .any(|rule| rule.column == *column && matches!(rule.rule, Rule::Null))
                }) || !pending.contains_key(&key(&foreign.target))
            })
        });
        let Some((name, index)) = ready else {
            return Err(issue(
                "generator_cycle",
                "The selected foreign keys form a cycle. Use NULL for a nullable foreign key or revise the table selection.",
            ));
        };
        let (name, index) = (*name, *index);
        pending.remove(&name);
        sorted.push(index);
    }
    Ok(sorted)
}

fn unsupported_check(engine: Engine, table: &RelationShape) -> bool {
    table.definitions.iter().any(|(label, definition)| {
        (label.starts_with("Constraint · ")
            && (engine == Engine::Mysql || definition.starts_with("CHECK")))
            || (label == "Table declaration" && sqlite_check(definition))
    })
}

pub(super) fn sqlite_check(definition: &str) -> bool {
    Tokenizer::new(&SQLiteDialect {}, definition).tokenize().map_or(true, |tokens| {
        tokens.iter().any(|token| matches!(token, Token::Word(word) if word.quote_style.is_none() && word.keyword == Keyword::CHECK))
    })
}

fn invalid_rule() -> AppError {
    issue(
        "generator_rule",
        "Choose a supported rule and range for each required writable column.",
    )
}

fn unique_domain() -> AppError {
    issue(
        "generator_unique",
        "The unique value domain is smaller than the requested row count.",
    )
}

enum Domain<'a> {
    Integer {
        min: i64,
        size: u128,
    },
    Text {
        prefix: &'a str,
        width: usize,
        size: u128,
    },
    Date {
        first: u32,
        size: u128,
    },
    Uuid,
    Null,
    ForeignKey,
}

fn leap(year: u32) -> bool {
    year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400))
}

fn month_lengths(year: u32) -> [u32; 12] {
    [
        31,
        28 + u32::from(leap(year)),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ]
}

fn year_start(year: u32) -> u32 {
    let completed = year - 1;
    completed * 365 + completed / 4 - completed / 100 + completed / 400
}

fn day_number(date: &str) -> Option<u32> {
    let [a, b, c, d, b'-', e, f, b'-', g, h] = *date.as_bytes() else {
        return None;
    };
    if ![a, b, c, d, e, f, g, h].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let mut parts = date.split('-').map(str::parse::<u32>);
    let year = parts.next()?.ok()?;
    let month = parts.next()?.ok()?.checked_sub(1)? as usize;
    let day = parts.next()?.ok()?.checked_sub(1)?;
    if parts.next().is_some()
        || !(1..=9999).contains(&year)
        || day >= *month_lengths(year).get(month)?
    {
        return None;
    }
    Some(year_start(year) + month_lengths(year)[..month].iter().sum::<u32>() + day)
}

fn date_at(day: u32) -> String {
    let mut year = day / 366 + 1;
    while year_start(year + 1) <= day {
        year += 1;
    }
    let mut remaining = day - year_start(year);
    for (month, count) in month_lengths(year).into_iter().enumerate() {
        if remaining < count {
            return format!("{year:04}-{:02}-{:02}", month + 1, remaining + 1);
        }
        remaining -= count;
    }
    unreachable!("validated day number")
}

fn setup_domain<'a>(
    engine: Engine,
    column: &ColumnShape,
    rule: &'a ColumnRule,
    rows: usize,
) -> Result<Domain<'a>, AppError> {
    if rule.null_percent > 100
        || ((rule.null_percent > 0 || matches!(rule.rule, Rule::Null)) && !column.nullable)
    {
        return Err(invalid_rule());
    }
    let domain = match &rule.rule {
        Rule::Integer { minimum, maximum } => {
            let min = minimum.parse::<i64>().map_err(|_| invalid_rule())?;
            let max = maximum.parse::<i64>().map_err(|_| invalid_rule())?;
            if min > max
                || !super::transfer::integer_range(engine, &column.data_type)
                    .is_some_and(|(low, high)| i128::from(min) >= low && i128::from(max) <= high)
            {
                return Err(invalid_rule());
            }
            Domain::Integer {
                min,
                size: (i128::from(max) - i128::from(min) + 1) as u128,
            }
        }
        Rule::Text { prefix } => {
            if prefix.len() > 128 || prefix.contains('\0') {
                return Err(invalid_rule());
            }
            let width = super::transfer::text_width(engine, &column.data_type)
                .and_then(|limit| limit.checked_sub(prefix.len()))
                .ok_or_else(invalid_rule)?
                .min(16);
            Domain::Text {
                prefix,
                width,
                size: 1_u128 << (width * 4),
            }
        }
        Rule::Date { first, days } => {
            let first = day_number(first).ok_or_else(invalid_rule)?;
            if !super::transfer::accepts_date(engine, &column.data_type)
                || *days == 0
                || u64::from(first) + u64::from(*days) > u64::from(year_start(10_000))
                || (engine == Engine::Mysql && first < year_start(1_000))
            {
                return Err(invalid_rule());
            }
            Domain::Date {
                first,
                size: (*days).into(),
            }
        }
        Rule::Uuid => {
            if !(engine == Engine::Postgres && column.data_type == "uuid"
                || super::transfer::text_width(engine, &column.data_type)
                    .is_some_and(|width| width >= 36))
            {
                return Err(invalid_rule());
            }
            Domain::Uuid
        }
        Rule::Null => Domain::Null,
        Rule::ForeignKey if rule.null_percent == 0 => Domain::ForeignKey,
        Rule::ForeignKey => return Err(invalid_rule()),
    };
    let size = match domain {
        Domain::Integer { size, .. } | Domain::Date { size, .. } | Domain::Text { size, .. } => {
            size
        }
        _ => u128::MAX,
    };
    if rule.unique && size < rows as u128 {
        return Err(unique_domain());
    }
    Ok(domain)
}

fn generate_value(
    domain: &Domain<'_>,
    seed: &mut u64,
    offset: u64,
    row: usize,
    rule: &ColumnRule,
) -> Option<String> {
    let value = next(seed);
    if matches!(domain, Domain::Null | Domain::ForeignKey)
        || value % 100 < u64::from(rule.null_percent)
    {
        return None;
    }
    let sample = u128::from(if rule.unique { offset } else { next(seed) })
        + if rule.unique { row as u128 } else { 0 };
    Some(match domain {
        Domain::Integer { min, size } => (i128::from(*min) + (sample % size) as i128).to_string(),
        Domain::Text {
            prefix, width: 0, ..
        } => (*prefix).into(),
        Domain::Text {
            prefix,
            width,
            size,
        } => format!("{prefix}{:0width$x}", sample % size),
        Domain::Date { first, size } => date_at(first + (sample % size) as u32),
        Domain::Uuid => uuid::Builder::from_random_bytes(
            ((sample << 64) | u128::from(next(seed))).to_be_bytes(),
        )
        .into_uuid()
        .to_string(),
        Domain::Null | Domain::ForeignKey => unreachable!("empty domains were handled above"),
    })
}

fn missing_key() -> AppError {
    issue(
        "generator_foreign_key",
        "Generate the referenced parent columns first, or use NULL for every column of a nullable foreign key.",
    )
}

fn generate_table(
    engine: Engine,
    table: &RelationShape,
    request: &TableRequest,
    seed: &mut u64,
    generated: &[GeneratedTable],
) -> Result<GeneratedTable, AppError> {
    if unsupported_check(engine, table) {
        return Err(issue(
            "generator_check",
            "This table has a CHECK constraint that the generator cannot validate.",
        ));
    }
    if request.columns.is_empty() || request.columns.len() > MAX_COLUMNS {
        return Err(invalid_rule());
    }
    let mut domains = Vec::new();
    let mut columns = Vec::new();
    let mut rules = Vec::new();
    for column in &table.columns {
        let writable = importable(engine, column.special.as_deref());
        let configured = request
            .columns
            .iter()
            .find(|rule| rule.column == column.name);
        let primary = table.primary_key.contains(&column.name);
        if let Some(rule) = configured {
            if !writable || (primary && (rule.null_percent > 0 || matches!(rule.rule, Rule::Null)))
            {
                return Err(invalid_rule());
            }
            let mut rule = rule.clone();
            rule.unique |= primary && table.primary_key.len() == 1;
            rules.push((column, rule));
            columns.push(column.name.clone());
        } else if writable
            && (primary || !column.nullable)
            && column.default_value.is_none()
            && !column.special.as_deref().is_some_and(|special| {
                special.contains("identity=") || special.contains("auto_increment")
            })
            && !(engine == Engine::Sqlite
                && primary
                && table.primary_key.len() == 1
                && column.data_type.eq_ignore_ascii_case("integer"))
        {
            return Err(invalid_rule());
        }
    }
    if request.columns.len() != columns.len() {
        return Err(invalid_rule());
    }
    for (column, rule) in &rules {
        domains.push(setup_domain(engine, column, rule, request.rows)?);
    }
    let offsets = domains.iter().map(|_| next(seed)).collect::<Vec<_>>();
    let mut rows = (0..request.rows)
        .map(|row| {
            GeneratedRow(
                domains
                    .iter()
                    .zip(&rules)
                    .zip(&offsets)
                    .map(|((domain, (_, rule)), offset)| {
                        generate_value(domain, seed, *offset, row, rule)
                    })
                    .collect(),
            )
        })
        .collect::<Vec<_>>();

    let mut assigned = BTreeSet::new();
    for foreign in &table.foreign_keys {
        let positions = foreign
            .columns
            .iter()
            .map(|name| {
                columns
                    .iter()
                    .position(|column| column == name)
                    .ok_or_else(missing_key)
            })
            .collect::<Result<Vec<_>, _>>()?;
        if positions
            .iter()
            .all(|index| matches!(domains[*index], Domain::Null))
        {
            continue;
        }
        if positions
            .iter()
            .any(|index| !matches!(domains[*index], Domain::ForeignKey) || !assigned.insert(*index))
        {
            return Err(missing_key());
        }
        let parent = generated
            .iter()
            .find(|parent| key(&parent.object) == key(&foreign.target))
            .ok_or_else(missing_key)?;
        let targets = foreign
            .target_columns
            .iter()
            .map(|name| {
                parent
                    .columns
                    .iter()
                    .position(|column| column == name)
                    .ok_or_else(missing_key)
            })
            .collect::<Result<Vec<_>, _>>()?;
        if targets.len() != positions.len() || targets.is_empty() {
            return Err(missing_key());
        }
        let allowed = parent
            .rows
            .iter()
            .filter(|row| targets.iter().all(|index| row.0[*index].is_some()))
            .collect::<Vec<_>>();
        if allowed.is_empty() {
            return Err(missing_key());
        }
        let start = (next(seed) % allowed.len() as u64) as usize;
        for (row_index, row) in rows.iter_mut().enumerate() {
            let source = allowed[(start + row_index) % allowed.len()];
            for (index, target) in positions.iter().zip(&targets) {
                row.0[*index].clone_from(&source.0[*target]);
            }
        }
    }
    if domains
        .iter()
        .enumerate()
        .any(|(index, domain)| matches!(domain, Domain::ForeignKey) && !assigned.contains(&index))
    {
        return Err(missing_key());
    }
    for (index, _) in rules
        .iter()
        .enumerate()
        .filter(|(_, (_, rule))| rule.unique)
    {
        let mut seen = BTreeSet::new();
        if rows
            .iter()
            .filter_map(|row| row.0[index].as_ref())
            .any(|value| !seen.insert(value))
        {
            return Err(unique_domain());
        }
    }
    if table.primary_key.len() > 1 {
        let positions = table
            .primary_key
            .iter()
            .filter_map(|name| columns.iter().position(|column| column == name))
            .collect::<Vec<_>>();
        if positions.len() == table.primary_key.len() {
            let mut seen = BTreeSet::new();
            if rows.iter().any(|row| {
                !seen.insert(
                    positions
                        .iter()
                        .map(|index| &row.0[*index])
                        .collect::<Vec<_>>(),
                )
            }) {
                return Err(unique_domain());
            }
        }
    }
    Ok(GeneratedTable {
        object: table.object.clone(),
        columns,
        rows,
    })
}

pub fn generate_rows(plan: &GeneratorPlan, seed: u64) -> Result<Vec<GeneratedTable>, AppError> {
    if plan.tables.is_empty()
        || plan.tables.len() > MAX_TABLES
        || plan
            .tables
            .iter()
            .any(|(_, request)| request.rows == 0 || request.rows > MAX_ROWS)
        || plan
            .tables
            .iter()
            .map(|(_, request)| request.rows)
            .sum::<usize>()
            > MAX_ROWS
    {
        return Err(issue(
            "generator_limit",
            "Generate between 1 and 2,000 rows in total, across at most 20 tables.",
        ));
    }
    let mut rng = seed;
    let mut generated = Vec::new();
    let mut bytes = 0;
    for index in dependencies(plan)? {
        let (relation, request) = &plan.tables[index];
        let table = generate_table(plan.engine, relation, request, &mut rng, &generated)?;
        bytes += table
            .rows
            .iter()
            .flat_map(|row| &row.0)
            .flatten()
            .map(String::len)
            .sum::<usize>();
        if bytes > MAX_BYTES {
            return Err(issue(
                "generator_limit",
                "The generated values exceed 8 MiB.",
            ));
        }
        generated.push(table);
    }
    Ok(generated)
}

fn literal(engine: Engine, value: &str) -> String {
    match engine {
        Engine::Mysql => format!(
            "CONVERT(X'{}' USING utf8mb4)",
            &super::hex(value.as_bytes())[2..]
        ),
        Engine::Postgres => format!("E'{}'", value.replace('\\', "\\\\").replace('\'', "''")),
        Engine::Sqlite => format!("'{}'", value.replace('\'', "''")),
    }
}

pub fn script(engine: Engine, seed: u64, tables: &[GeneratedTable]) -> String {
    let mut sql = format!("-- RowQuill synthetic data, generator version {VERSION}, seed {seed}\n");
    if engine == Engine::Sqlite {
        sql.push_str("PRAGMA foreign_keys = ON;\n");
    }
    for table in tables {
        let columns = table
            .columns
            .iter()
            .map(|name| identifier(engine, name))
            .collect::<Vec<_>>()
            .join(", ");
        let name = qualified(engine, &table.object);
        sql.push_str("\nBEGIN;\n");
        for row in &table.rows {
            let values = row
                .0
                .iter()
                .map(|value| {
                    value
                        .as_ref()
                        .map_or_else(|| "NULL".into(), |value| literal(engine, value))
                })
                .collect::<Vec<_>>()
                .join(", ");
            let _ = writeln!(sql, "INSERT INTO {name} ({columns}) VALUES ({values});");
        }
        sql.push_str("COMMIT;\n");
    }
    sql
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{catalog::ObjectKind, schema_tools::ForeignKeyShape};

    fn table(name: &str, columns: &[&str]) -> RelationShape {
        RelationShape {
            object: ObjectRef {
                connection_id: "test".into(),
                database: "main".into(),
                schema: Some("main".into()),
                kind: ObjectKind::Table,
                name: name.into(),
                relation: None,
                data_type: None,
            },
            columns: columns
                .iter()
                .map(|name| ColumnShape {
                    name: (*name).into(),
                    data_type: "INTEGER".into(),
                    nullable: false,
                    default_value: None,
                    special: None,
                    collation: None,
                })
                .collect(),
            primary_key: vec![columns[0].into()],
            foreign_keys: Vec::new(),
            definitions: BTreeMap::new(),
            plain_table: true,
        }
    }

    fn request(table: &RelationShape, rows: usize, columns: &[(&str, Rule)]) -> TableRequest {
        TableRequest {
            object: table.object.clone(),
            rows,
            columns: columns
                .iter()
                .map(|(column, rule)| ColumnRule {
                    column: (*column).into(),
                    rule: rule.clone(),
                    unique: false,
                    null_percent: 0,
                })
                .collect(),
        }
    }

    #[test]
    fn m06_generate_rows() {
        assert_eq!(next(&mut 42), 13_679_457_532_755_275_413);
        assert_eq!(date_at(day_number("2024-02-29").unwrap() + 1), "2024-03-01");
        assert!(day_number("2100-02-29").is_none());
        let parent = table("parent", &["id"]);
        let mut child = table("child", &["id", "parent_id"]);
        let range = Rule::Integer {
            minimum: "1".into(),
            maximum: "10".into(),
        };
        child.foreign_keys.push(ForeignKeyShape {
            name: "fk".into(),
            columns: vec!["parent_id".into()],
            target: parent.object.clone(),
            target_columns: vec!["id".into()],
            rules: String::new(),
        });
        let parent_request = request(&parent, 10, &[("id", range.clone())]);
        let child_request = request(
            &child,
            10,
            &[("id", range), ("parent_id", Rule::ForeignKey)],
        );
        let mut plan = GeneratorPlan {
            engine: Engine::Sqlite,
            tables: vec![(child, child_request), (parent, parent_request)],
        };
        let first = generate_rows(&plan, 42).unwrap();
        let second = generate_rows(&plan, 42).unwrap();
        assert_eq!(
            script(plan.engine, 42, &first),
            script(plan.engine, 42, &second)
        );
        assert_eq!(first[0].object.name, "parent");
        assert!(
            first[1]
                .rows
                .iter()
                .all(|row| first[0].rows.iter().any(|parent| row.0[1] == parent.0[0]))
        );
        let database = rusqlite::Connection::open_in_memory().unwrap();
        database.execute_batch("CREATE TABLE parent(id INTEGER PRIMARY KEY); CREATE TABLE child(id INTEGER PRIMARY KEY, parent_id INTEGER REFERENCES parent(id));").unwrap();
        database
            .execute_batch(&script(plan.engine, 42, &first))
            .unwrap();
        assert_eq!(
            database
                .query_row(
                    "SELECT COUNT(*) FROM child JOIN parent ON parent.id=child.parent_id",
                    [],
                    |row| row.get::<_, u32>(0)
                )
                .unwrap(),
            10
        );
        plan.tables[1].1.rows = 11;
        assert_eq!(
            generate_rows(&plan, 42).unwrap_err().code,
            "generator_unique"
        );
        plan.tables[1].1.rows = 10;
        let child = plan.tables[0].0.object.clone();
        plan.tables[1].0.foreign_keys.push(ForeignKeyShape {
            name: "cycle".into(),
            columns: vec!["id".into()],
            target: child,
            target_columns: vec!["id".into()],
            rules: String::new(),
        });
        assert_eq!(
            generate_rows(&plan, 42).unwrap_err().code,
            "generator_cycle"
        );
    }
}
