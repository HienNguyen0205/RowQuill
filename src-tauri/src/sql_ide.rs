use crate::{
    catalog::quote_identifier,
    error::AppError,
    profiles::Engine,
    sql_assist::{ResolvedColumns, dialect},
    sql_span::{
        TextSelection, byte_offset, editor_statement_ranges, resolve_for_engine, utf16_offset,
    },
};
use serde::Serialize;
use sqlparser::{
    ast::{
        Expr, FunctionArg, FunctionArgExpr, FunctionArguments, Ident, JoinConstraint, JoinOperator,
        ObjectName, Query, Select, SelectItem, SelectItemQualifiedWildcardKind, SetExpr, Spanned,
        Statement, TableAlias, TableFactor, Visit, Visitor,
    },
    keywords::ALL_KEYWORDS,
    parser::{Parser, ParserError},
    tokenizer::{Location, Span},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::{ControlFlow, Range},
};

const MAX_STATEMENT: usize = 256 * 1024;
const POSTGRES_IDENTIFIER_LIMIT: usize = 63;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Edit {
    pub start_utf16: u32,
    pub end_utf16: u32,
    pub original: String,
    pub replacement: String,
    pub declaration: bool,
}

#[derive(Debug, Serialize)]
pub struct Fix {
    pub label: String,
    pub edits: Vec<Edit>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostic {
    pub code: &'static str,
    pub message: String,
    pub start_utf16: u32,
    pub end_utf16: u32,
    pub fixes: Vec<Fix>,
    pub severity: Severity,
    pub statement: usize,
}

#[derive(Clone, Copy, Debug, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Error,
    Warning,
    Info,
}

#[derive(Debug, Serialize)]
pub struct Inspection {
    pub semantic: bool,
    pub partial: bool,
    pub issues: Vec<Diagnostic>,
}

#[derive(Debug, Serialize)]
pub struct Rename {
    pub name: String,
    pub edits: Vec<Edit>,
}

fn error(code: &'static str, message: impl Into<String>) -> AppError {
    AppError::new(code, message, false)
}

pub(crate) struct Source<'a> {
    pub(crate) sql: &'a str,
    start: u32,
    statement: usize,
    lines: Vec<Vec<(usize, u32)>>,
}

impl<'a> Source<'a> {
    fn at(text: &'a str, cursor: u32, engine: Engine) -> Result<Self, AppError> {
        if text.len() > 2 * 1024 * 1024 {
            return Err(error(
                "sql_ide_size",
                "SQL inspection supports documents up to 2 MiB.",
            ));
        }
        let span = resolve_for_engine(
            text,
            TextSelection {
                anchor_utf16: cursor,
                focus_utf16: cursor,
            },
            engine,
        )?;
        let sql = &text[byte_offset(text, span.start_utf16)?..byte_offset(text, span.end_utf16)?];
        if sql.len() > MAX_STATEMENT {
            return Err(error(
                "sql_ide_size",
                "SQL inspection supports statements up to 256 KiB.",
            ));
        }
        Ok(Self::new(sql, span.start_utf16))
    }

    pub(crate) fn new(sql: &'a str, start: u32) -> Self {
        let mut lines = vec![Vec::new()];
        let mut utf16 = start;
        for (byte, ch) in sql.char_indices() {
            lines.last_mut().unwrap().push((byte, utf16));
            utf16 += ch.len_utf16() as u32;
            if ch == '\n' {
                lines.push(Vec::new());
            }
        }
        lines.last_mut().unwrap().push((sql.len(), utf16));
        Self {
            sql,
            start,
            statement: 1,
            lines,
        }
    }

    pub(crate) fn point(&self, location: Location) -> Option<(usize, u32)> {
        self.lines
            .get(location.line.checked_sub(1)? as usize)?
            .get(location.column.checked_sub(1)? as usize)
            .copied()
    }

    pub(crate) fn edit(&self, span: Span, replacement: String, declaration: bool) -> Option<Edit> {
        let (start_byte, start_utf16) = self.point(span.start)?;
        let (end_byte, end_utf16) = self.point(span.end)?;
        let original = self.sql.get(start_byte..end_byte)?;
        (!original.is_empty()).then(|| Edit {
            start_utf16,
            end_utf16,
            original: original.into(),
            replacement,
            declaration,
        })
    }

    pub(crate) fn issues(
        &self,
        span: Span,
        code: &'static str,
        message: String,
        fixes: Vec<Fix>,
    ) -> Option<Diagnostic> {
        let (_, start_utf16) = self.point(span.start)?;
        let (_, end_utf16) = self.point(span.end)?;
        Some(Diagnostic {
            code,
            message,
            start_utf16,
            end_utf16,
            fixes,
            severity: Severity::Warning,
            statement: self.statement,
        })
    }
}

fn name(ident: &Ident) -> String {
    if ident.quote_style.is_some() {
        ident.value.clone()
    } else {
        ident.value.to_ascii_lowercase()
    }
}

fn one(object: &ObjectName) -> Option<&Ident> {
    let [part] = object.0.as_slice() else {
        return None;
    };
    part.as_ident()
}

fn spelling(value: &str) -> String {
    let bare = value
        .as_bytes()
        .first()
        .is_some_and(|ch| ch.is_ascii_lowercase() || *ch == b'_')
        && value
            .bytes()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, b'_' | b'$'))
        && ALL_KEYWORDS
            .binary_search(&value.to_ascii_uppercase().as_str())
            .is_err();
    if bare {
        value.into()
    } else {
        quote_identifier(value)
    }
}

#[derive(Clone, Default)]
struct Columns {
    names: Vec<String>,
    complete: bool,
}

fn column_aliases(columns: &mut Columns, alias: &TableAlias) {
    for (index, column) in alias.columns.iter().enumerate() {
        if let Some(existing) = columns.names.get_mut(index) {
            *existing = name(&column.name);
        } else {
            columns.names.push(name(&column.name));
        }
    }
}

fn outputs(values: &[SelectItem]) -> Columns {
    let mut complete = true;
    let names = values
        .iter()
        .filter_map(|item| match item {
            SelectItem::ExprWithAlias { alias, .. }
            | SelectItem::UnnamedExpr(Expr::Identifier(alias)) => Some(name(alias)),
            SelectItem::UnnamedExpr(Expr::CompoundIdentifier(parts)) => parts.last().map(name),
            _ => {
                complete = false;
                None
            }
        })
        .collect();
    Columns { names, complete }
}

fn projection(query: &Query) -> Columns {
    let mut body = query.body.as_ref();
    while let SetExpr::SetOperation { left, .. } = body {
        body = left.as_ref();
    }
    match body {
        SetExpr::Select(select) => outputs(&select.projection),
        SetExpr::Query(query) => projection(query),
        _ => Columns::default(),
    }
}

fn supported_body(body: &SetExpr) -> bool {
    match body {
        SetExpr::Select(_) | SetExpr::Query(_) | SetExpr::Values(_) => true,
        SetExpr::SetOperation { left, right, .. } => supported_body(left) && supported_body(right),
        _ => false,
    }
}

#[derive(Clone)]
struct Symbol {
    name: String,
    span: Span,
}

#[derive(Clone)]
struct Binding {
    name: String,
    symbol: Option<usize>,
    columns: Columns,
}

struct Reference {
    span: Span,
    target: Option<usize>,
    bare: bool,
}

#[derive(Default)]
struct Scope {
    sources: Vec<Binding>,
    joins: Vec<(Span, Range<usize>)>,
    merged_columns: bool,
    outputs: Vec<String>,
}

impl Scope {
    fn at(&self, location: Location) -> &[Binding] {
        self.joins
            .iter()
            .find(|(span, _)| span.start <= location && location <= span.end)
            .map_or(&self.sources, |(_, range)| &self.sources[range.clone()])
    }
}

struct Frame {
    inherited_ctes: BTreeMap<String, Binding>,
    ctes: Vec<(*const Query, Binding)>,
    recursive: bool,
    outer: Vec<Binding>,
    scope: Option<Scope>,
    keep_scope: bool,
}

impl Frame {
    fn ctes_for(&self, child: Option<*const Query>) -> BTreeMap<String, Binding> {
        let mut ctes = self.inherited_ctes.clone();
        let limit = if self.recursive {
            self.ctes.len()
        } else {
            child
                .and_then(|query| self.ctes.iter().position(|(ptr, _)| *ptr == query))
                .unwrap_or(self.ctes.len())
        };
        ctes.extend(
            self.ctes
                .iter()
                .take(limit)
                .map(|(_, cte)| (cte.name.clone(), cte.clone())),
        );
        ctes
    }

    fn cte(&self, name: &str) -> Option<&Binding> {
        self.ctes
            .iter()
            .rev()
            .find_map(|(_, entry)| (entry.name == name).then_some(entry))
            .or_else(|| self.inherited_ctes.get(name))
    }

    fn binding(&self, name: &str, location: Location) -> Option<&Binding> {
        self.scope
            .as_ref()
            .into_iter()
            .flat_map(|scope| scope.at(location))
            .chain(&self.outer)
            .find(|entry| entry.name == name)
    }
}

struct Graph<'a> {
    source: &'a Source<'a>,
    relations: &'a [ResolvedColumns],
    symbols: Vec<Symbol>,
    refs: Vec<Reference>,
    frames: Vec<Frame>,
    isolated: Vec<*const Query>,
    lookups: BTreeSet<(Option<String>, String)>,
    issues: Vec<Diagnostic>,
    supported: bool,
    duplicate: bool,
}

impl<'a> Graph<'a> {
    fn build(
        statement: &Statement,
        source: &'a Source<'a>,
        relations: &'a [ResolvedColumns],
    ) -> Self {
        let mut graph = Self {
            source,
            relations,
            symbols: Vec::new(),
            refs: Vec::new(),
            frames: Vec::new(),
            isolated: Vec::new(),
            lookups: BTreeSet::new(),
            issues: Vec::new(),
            supported: true,
            duplicate: false,
        };
        let _ = statement.visit(&mut graph);
        graph
    }

    fn declare(&mut self, ident: &Ident) -> usize {
        self.supported &= ident.value.len() <= POSTGRES_IDENTIFIER_LIMIT;
        let id = self.symbols.len();
        self.symbols.push(Symbol {
            name: name(ident),
            span: ident.span,
        });
        id
    }

    fn table(&mut self, factor: &TableFactor) -> Option<Binding> {
        let (alias, implicit, symbol, mut columns) = match factor {
            TableFactor::Table {
                name: object,
                alias,
                args: None,
                sample: None,
                ..
            } => {
                self.supported &= object
                    .0
                    .iter()
                    .filter_map(|part| part.as_ident())
                    .all(|ident| ident.value.len() <= POSTGRES_IDENTIFIER_LIMIT);
                let table = name(object.0.last()?.as_ident()?);
                if let Some(cte) = one(object).and_then(|_| self.frames.last()?.cte(&table)) {
                    (alias, table, cte.symbol, cte.columns.clone())
                } else {
                    let schema = (object.0.len() >= 2)
                        .then(|| object.0[object.0.len() - 2].as_ident().map(name))
                        .flatten();
                    self.lookups.insert((schema.clone(), table.clone()));
                    let columns = self
                        .relations
                        .iter()
                        .find(|item| item.relation.name == table && item.requested_schema == schema)
                        .map(|item| Columns {
                            names: item.relation.columns.clone(),
                            complete: true,
                        })
                        .unwrap_or_default();
                    (alias, table, None, columns)
                }
            }
            TableFactor::Derived {
                lateral: false,
                alias,
                subquery,
                sample: None,
            } => {
                self.isolated.push(subquery.as_ref());
                (alias, String::new(), None, projection(subquery))
            }
            _ => {
                self.supported = false;
                return None;
            }
        };
        let (name, symbol) = if let Some(alias) = alias {
            if !columns.complete && !alias.columns.is_empty() {
                columns.names.clear();
            }
            column_aliases(&mut columns, alias);
            (name(&alias.name), Some(self.declare(&alias.name)))
        } else {
            (implicit, symbol)
        };
        (!name.is_empty()).then_some(Binding {
            name,
            symbol,
            columns,
        })
    }

    fn reference(&mut self, ident: &Ident, bare: bool) {
        self.supported &= ident.value.len() <= POSTGRES_IDENTIFIER_LIMIT;
        let target = self
            .frames
            .last()
            .and_then(|frame| frame.binding(&name(ident), ident.span.start))
            .and_then(|entry| entry.symbol);
        self.refs.push(Reference {
            span: ident.span,
            target,
            bare,
        });
    }

    fn column(&mut self, qualifier: &Ident, column: &Ident) {
        self.reference(qualifier, false);
        if self.issues.len() >= 100 {
            return;
        }
        let Some(frame) = self.frames.last() else {
            return;
        };
        let key = name(column);
        let qualifier_name = name(qualifier);
        let Some(binding) = frame.binding(&qualifier_name, qualifier.span.start) else {
            if let Some(issue) = self.source.issues(
                qualifier.span,
                "unknown_qualifier",
                format!("{qualifier_name} is outside the scope of this query."),
                Vec::new(),
            ) {
                self.issues.push(issue);
            }
            return;
        };
        if !binding.columns.complete
            || binding.columns.names.contains(&key)
            || matches!(
                key.as_str(),
                "ctid" | "tableoid" | "xmin" | "xmax" | "cmin" | "cmax"
            )
        {
            return;
        }
        let mut fixes = Vec::new();
        for candidate in binding
            .columns
            .names
            .iter()
            .filter(|candidate| near(candidate, &key))
            .take(3)
        {
            if let Some(edit) = self.source.edit(column.span, spelling(candidate), false) {
                fixes.push(Fix {
                    label: format!("Use {candidate}"),
                    edits: vec![edit],
                });
            }
        }
        if let Some(issue) = self.source.issues(
            column.span,
            "unknown_column",
            format!("{qualifier_name} has no column named {key}."),
            fixes,
        ) {
            self.issues.push(issue);
        }
    }

    fn bare_column(&mut self, ident: &Ident) {
        self.reference(ident, true);
        if self.issues.len() >= 100 {
            return;
        }
        let Some(scope) = self.frames.last().and_then(|frame| frame.scope.as_ref()) else {
            return;
        };
        let key = name(ident);
        if scope.merged_columns || scope.outputs.contains(&key) {
            return;
        }
        let sources = scope.at(ident.span.start);
        if sources.iter().any(|entry| !entry.columns.complete) {
            return;
        }
        let matched = sources
            .iter()
            .filter(|entry| entry.columns.names.contains(&key))
            .collect::<Vec<_>>();
        if matched.len() < 2 {
            return;
        }
        let fixes = matched
            .iter()
            .filter_map(|entry| {
                let value = format!("{}.{}", spelling(&entry.name), spelling(&key));
                let edit = self.source.edit(ident.span, value.clone(), false)?;
                Some(Fix {
                    label: format!("Use {value}"),
                    edits: vec![edit],
                })
            })
            .collect();
        if let Some(issue) = self.source.issues(
            ident.span,
            "ambiguous_column",
            format!("More than one source provides column {key}."),
            fixes,
        ) {
            self.issues.push(issue);
        }
    }
}

impl Visitor for Graph<'_> {
    type Break = ();

    fn pre_visit_statement(&mut self, statement: &Statement) -> ControlFlow<()> {
        self.supported &= matches!(statement, Statement::Query(_));
        ControlFlow::Continue(())
    }

    fn pre_visit_query(&mut self, query: &Query) -> ControlFlow<()> {
        self.supported &= query.locks.is_empty()
            && query.pipe_operators.is_empty()
            && supported_body(&query.body);
        let parent = self.frames.last();
        let inherited_ctes = parent
            .map(|frame| frame.ctes_for(Some(query)))
            .unwrap_or_default();
        let mut outer = Vec::new();
        if let Some(parent) = parent {
            if !self.isolated.contains(&(query as *const Query))
                && let Some(scope) = &parent.scope
            {
                outer.extend_from_slice(scope.at(query.span().start));
            }
            outer.extend_from_slice(&parent.outer);
        }
        let mut ctes = Vec::new();
        let recursive = query.with.as_ref().is_some_and(|with| with.recursive);
        if let Some(with) = &query.with {
            let mut names = BTreeSet::new();
            for cte in &with.cte_tables {
                let symbol = self.declare(&cte.alias.name);
                let name = name(&cte.alias.name);
                self.duplicate |= !names.insert(name.clone());
                let mut columns = projection(&cte.query);
                if !columns.complete && !cte.alias.columns.is_empty() {
                    columns.names.clear();
                }
                column_aliases(&mut columns, &cte.alias);
                ctes.push((
                    cte.query.as_ref() as *const Query,
                    Binding {
                        name,
                        symbol: Some(symbol),
                        columns,
                    },
                ));
            }
        }
        self.frames.push(Frame {
            inherited_ctes,
            ctes,
            recursive,
            outer,
            scope: None,
            keep_scope: matches!(query.body.as_ref(), SetExpr::Select(_)),
        });
        ControlFlow::Continue(())
    }

    fn post_visit_query(&mut self, _: &Query) -> ControlFlow<()> {
        self.frames.pop();
        ControlFlow::Continue(())
    }

    fn pre_visit_select(&mut self, select: &Select) -> ControlFlow<()> {
        let mut scope = Scope {
            outputs: select
                .projection
                .iter()
                .filter_map(|entry| match entry {
                    SelectItem::ExprWithAlias { alias, .. } => Some(name(alias)),
                    _ => None,
                })
                .collect(),
            ..Default::default()
        };
        for group in &select.from {
            let start = scope.sources.len();
            scope.sources.extend(self.table(&group.relation));
            for join in &group.joins {
                scope.sources.extend(self.table(&join.relation));
                match &join.join_operator {
                    JoinOperator::Join(constraint)
                    | JoinOperator::Inner(constraint)
                    | JoinOperator::Left(constraint)
                    | JoinOperator::LeftOuter(constraint)
                    | JoinOperator::Right(constraint)
                    | JoinOperator::RightOuter(constraint)
                    | JoinOperator::FullOuter(constraint)
                    | JoinOperator::CrossJoin(constraint) => match constraint {
                        JoinConstraint::On(expr) => {
                            scope.joins.push((expr.span(), start..scope.sources.len()))
                        }
                        JoinConstraint::Using(_) | JoinConstraint::Natural => {
                            scope.merged_columns = true
                        }
                        JoinConstraint::UsingAlias(..) => self.supported = false,
                        JoinConstraint::None => (),
                    },
                    _ => self.supported = false,
                }
            }
        }
        let mut names = BTreeSet::new();
        // Repeated base names in separate schemas have no unique short qualifier.
        self.duplicate |= scope.sources.iter().any(|entry| !names.insert(&entry.name));
        if let Some(frame) = self.frames.last_mut() {
            frame.scope = Some(scope);
        }
        for value in &select.projection {
            if let SelectItem::QualifiedWildcard(
                SelectItemQualifiedWildcardKind::ObjectName(target),
                _,
            ) = value
                && let Some(ident) = one(target)
            {
                self.reference(ident, false);
            }
        }
        ControlFlow::Continue(())
    }

    fn post_visit_select(&mut self, _: &Select) -> ControlFlow<()> {
        if let Some(frame) = self.frames.last_mut()
            && !frame.keep_scope
        {
            frame.scope = None;
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_table_factor(&mut self, factor: &TableFactor) -> ControlFlow<()> {
        if let TableFactor::Table {
            name: object,
            args: None,
            ..
        } = factor
            && let Some(ident) = one(object)
        {
            let target = self
                .frames
                .last()
                .and_then(|frame| frame.cte(&name(ident)))
                .and_then(|cte| cte.symbol);
            self.refs.push(Reference {
                span: ident.span,
                target,
                bare: false,
            });
        }
        ControlFlow::Continue(())
    }

    fn pre_visit_expr(&mut self, expr: &Expr) -> ControlFlow<()> {
        match expr {
            Expr::CompoundIdentifier(parts) => {
                if let [qualifier, column] = parts.as_slice() {
                    self.column(qualifier, column);
                }
            }
            Expr::Identifier(ident) => self.bare_column(ident),
            Expr::QualifiedWildcard(target, _) => {
                if let Some(ident) = one(target) {
                    self.reference(ident, false);
                }
            }
            Expr::Function(function) => {
                for list in [&function.args, &function.parameters] {
                    if let FunctionArguments::List(list) = list {
                        for arg in &list.args {
                            let value = match arg {
                                FunctionArg::Named { arg, .. }
                                | FunctionArg::ExprNamed { arg, .. }
                                | FunctionArg::Unnamed(arg) => arg,
                            };
                            if let FunctionArgExpr::QualifiedWildcard(target) = value
                                && let Some(ident) = one(target)
                            {
                                self.reference(ident, false);
                            }
                        }
                    }
                }
            }
            _ => (),
        }
        ControlFlow::Continue(())
    }
}

fn near(left: &str, right: &str) -> bool {
    let (left, right) = if left.len() <= right.len() {
        (left, right)
    } else {
        (right, left)
    };
    if !left.is_ascii() || !right.is_ascii() || left.len() < 3 || right.len() - left.len() > 1 {
        return false;
    }
    let a = left.as_bytes();
    let b = right.as_bytes();
    let Some(index) = a.iter().zip(b).position(|(a, b)| a != b) else {
        return true;
    };
    if a.len() < b.len() {
        return a[index..] == b[index + 1..];
    }
    a[index + 1..] == b[index + 1..]
        || (index + 1 < a.len()
            && a[index] == b[index + 1]
            && a[index + 1] == b[index]
            && a[index + 2..] == b[index + 2..])
}

pub(crate) fn parse(sql: &str, engine: Engine) -> Result<Statement, ParserError> {
    let mut parser = Parser::new(dialect(engine))
        .with_recursion_limit(50)
        .try_with_sql(sql)?;
    let mut statements = parser.parse_statements()?;
    if statements.len() != 1 {
        return Err(ParserError::ParserError(
            "Choose one statement to inspect.".into(),
        ));
    }
    Ok(statements.remove(0))
}

pub fn relation_references(
    text: &str,
    cursor: u32,
    engine: Engine,
) -> Result<BTreeSet<(Option<String>, String)>, AppError> {
    let source = Source::at(text, cursor, engine)?;
    let Ok(statement) = parse(source.sql, engine) else {
        return Ok(BTreeSet::new());
    };
    let graph = Graph::build(&statement, &source, &[]);
    Ok(graph.lookups.into_iter().take(32).collect())
}

fn document_sources(text: &str, engine: Engine) -> Result<Vec<Source<'_>>, AppError> {
    if text.len() > MAX_STATEMENT {
        return Err(error(
            "sql_ide_size",
            "Use Inspect SQL to check the current statement in large files.",
        ));
    }
    let mut end = 0;
    let mut offset = 0;
    Ok(editor_statement_ranges(text, engine)
        .into_iter()
        .enumerate()
        .map(|(index, range)| {
            offset += utf16_offset(&text[end..range.start]);
            let mut source = Source::new(&text[range.clone()], offset);
            source.statement = index + 1;
            offset += utf16_offset(source.sql);
            end = range.end;
            source
        })
        .collect())
}

pub fn document_references(
    text: &str,
    engine: Engine,
) -> Result<BTreeSet<(Option<String>, String)>, AppError> {
    let mut references = BTreeSet::new();
    for source in document_sources(text, engine)? {
        if let Ok(statement) = parse(source.sql, engine) {
            references.extend(Graph::build(&statement, &source, &[]).lookups);
            if references.len() >= 32 {
                break;
            }
        }
    }
    Ok(references.into_iter().take(32).collect())
}

pub fn inspect_document(
    text: &str,
    engine: Engine,
    relations: &[ResolvedColumns],
) -> Result<Inspection, AppError> {
    let mut report = Inspection {
        semantic: true,
        partial: false,
        issues: Vec::new(),
    };
    for source in document_sources(text, engine)? {
        let current = inspect_source(&source, engine, relations);
        report.semantic &= current.semantic;
        report.partial |= current.partial;
        report.issues.extend(current.issues);
        if report.issues.len() >= 1000 {
            report.issues.truncate(1000);
            report.partial = true;
            break;
        }
    }
    Ok(report)
}

pub fn inspect(
    text: &str,
    cursor: u32,
    engine: Engine,
    relations: &[ResolvedColumns],
) -> Result<Inspection, AppError> {
    Ok(inspect_source(
        &Source::at(text, cursor, engine)?,
        engine,
        relations,
    ))
}

fn inspect_source(
    source: &Source<'_>,
    engine: Engine,
    relations: &[ResolvedColumns],
) -> Inspection {
    let statement = match parse(source.sql, engine) {
        Ok(statement) => statement,
        Err(message) => {
            let location = parser_location(&message.to_string());
            let start = location.and_then(|point| source.point(point));
            let span_end = source.start + utf16_offset(source.sql);
            let (start_utf16, end_utf16) =
                start.map_or((source.start, span_end), |(byte, offset)| {
                    let len = source.sql[byte..].chars().next().map_or(0, char::len_utf16) as u32;
                    (
                        if len == 0 {
                            offset.saturating_sub(1).max(source.start)
                        } else {
                            offset
                        },
                        offset + len,
                    )
                });
            return Inspection {
                semantic: false,
                partial: true,
                issues: vec![Diagnostic {
                    code: "parser",
                    message: message.to_string(),
                    start_utf16,
                    end_utf16,
                    fixes: Vec::new(),
                    severity: if matches!(message, ParserError::TokenizerError(_))
                        || start.is_some()
                    {
                        Severity::Error
                    } else {
                        Severity::Info
                    },
                    statement: source.statement,
                }],
            };
        }
    };
    let graph = Graph::build(&statement, source, relations);
    let semantic = engine == Engine::Postgres && graph.supported && !graph.duplicate;
    let partial = !semantic
        || graph.lookups.iter().any(|(schema, table)| {
            !relations
                .iter()
                .any(|item| &item.requested_schema == schema && &item.relation.name == table)
        });
    let mut issues = if semantic { graph.issues } else { Vec::new() };
    issues.extend(crate::sql_actions::findings(
        engine, &statement, source, relations,
    ));
    for risk in crate::console_safety::parsed_risks(engine, source.sql, &statement) {
        let (code, message) = match risk {
            crate::console_safety::Risk::UpdateWithoutWhere => {
                ("update_without_where", "UPDATE has no WHERE clause.")
            }
            crate::console_safety::Risk::DeleteWithoutWhere => {
                ("delete_without_where", "DELETE has no WHERE clause.")
            }
            _ => continue,
        };
        issues.push(Diagnostic {
            code,
            message: message.into(),
            start_utf16: source.start,
            end_utf16: source.start + utf16_offset(source.sql),
            fixes: Vec::new(),
            severity: Severity::Warning,
            statement: source.statement,
        });
    }
    issues.sort_by_key(|issue| (issue.start_utf16, issue.end_utf16));
    issues.dedup_by_key(|issue| (issue.start_utf16, issue.end_utf16, issue.code));
    Inspection {
        semantic,
        partial,
        issues,
    }
}

fn parser_location(message: &str) -> Option<Location> {
    let (_, rest) = message.rsplit_once("Line: ")?;
    let (line, column) = rest.split_once(", Column: ")?;
    let column = column.trim_end_matches(|ch: char| !ch.is_ascii_digit());
    Some(Location {
        line: line.parse().ok()?,
        column: column.parse().ok()?,
    })
}

pub fn rename(text: &str, cursor: u32, new_name: &str) -> Result<Rename, AppError> {
    let source = Source::at(text, cursor, Engine::Postgres)?;
    let statement = parse(source.sql, Engine::Postgres).map_err(|_| {
        error(
            "rename_scope",
            "Complete a supported SELECT statement before renaming.",
        )
    })?;
    let graph = Graph::build(&statement, &source, &[]);
    if !graph.supported || graph.duplicate {
        return Err(error(
            "rename_scope",
            "This query has a source or scope that RowQuill cannot rename safely.",
        ));
    }
    let at_cursor = |span: Span| {
        source
            .point(span.start)
            .zip(source.point(span.end))
            .is_some_and(|((_, start), (_, end))| start <= cursor && cursor <= end)
    };
    let id = graph
        .symbols
        .iter()
        .position(|symbol| at_cursor(symbol.span))
        .or_else(|| {
            graph
                .refs
                .iter()
                .find(|reference| !reference.bare && at_cursor(reference.span))
                .and_then(|reference| reference.target)
        })
        .ok_or_else(|| {
            error(
                "rename_symbol",
                "Place the cursor on a table alias, CTE name, or one of its qualified references.",
            )
        })?;
    if new_name.trim().is_empty()
        || new_name.len() > POSTGRES_IDENTIFIER_LIMIT
        || new_name.chars().any(char::is_control)
    {
        return Err(error(
            "rename_name",
            "Enter an identifier with 1 to 63 UTF-8 bytes and no control characters.",
        ));
    }
    if graph
        .refs
        .iter()
        .any(|reference| reference.target == Some(id) && reference.bare)
    {
        return Err(error(
            "rename_scope",
            "An unqualified reference may use this alias as a whole row.",
        ));
    }
    let replacement = spelling(new_name);
    let mut ranges = graph
        .refs
        .iter()
        .filter(|reference| reference.target == Some(id))
        .map(|reference| (reference.span, false))
        .collect::<Vec<_>>();
    ranges.push((graph.symbols[id].span, true));
    let mut edits = ranges
        .into_iter()
        .map(|(span, definition)| {
            source
                .edit(span, replacement.clone(), definition)
                .ok_or_else(|| {
                    error(
                        "rename_scope",
                        "The parser could not locate every occurrence in the editor.",
                    )
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    edits.sort_by_key(|edit| (edit.start_utf16, edit.end_utf16));
    edits.dedup_by_key(|edit| (edit.start_utf16, edit.end_utf16));
    let mut updated: Vec<_> = source.sql.encode_utf16().collect();
    for edit in edits.iter().rev() {
        updated.splice(
            (edit.start_utf16 - source.start) as usize..(edit.end_utf16 - source.start) as usize,
            edit.replacement.encode_utf16(),
        );
    }
    let updated = String::from_utf16(&updated).map_err(|_| {
        error(
            "rename_scope",
            "The preview contains an invalid editor range.",
        )
    })?;
    let parsed = parse(&updated, Engine::Postgres).map_err(|_| {
        error(
            "rename_collision",
            "This name would change how PostgreSQL parses the statement.",
        )
    })?;
    let updated_source = Source::new(&updated, source.start);
    let checked = Graph::build(&parsed, &updated_source, &[]);
    if !checked.supported
        || checked.duplicate
        || checked.symbols.len() != graph.symbols.len()
        || !checked
            .refs
            .iter()
            .map(|reference| (reference.target, reference.bare))
            .eq(graph
                .refs
                .iter()
                .map(|reference| (reference.target, reference.bare)))
    {
        return Err(error(
            "rename_collision",
            "This name would change which source a reference resolves to.",
        ));
    }
    Ok(Rename {
        name: graph.symbols[id].name.clone(),
        edits,
    })
}
