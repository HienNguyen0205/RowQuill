use crate::{error::AppError, masking::MaskLease, query::QueryEvent};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    io::{self, BufWriter, Write},
    path::Path,
    sync::{Arc, Mutex, MutexGuard},
};

pub(crate) const UTF8_BOM: &[u8] = b"\xef\xbb\xbf";

#[derive(Default, Clone, Serialize)]
pub struct ResultData {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportSpec {
    pub run_id: String,
    pub result_index: u32,
    pub row_ids: Vec<usize>,
    pub column_ids: Vec<usize>,
    pub neutralize_formulas: bool,
    pub utf8_bom: bool,
    pub null_marker: String,
}

#[derive(Debug, Serialize)]
pub struct ExportReport {
    pub rows: usize,
}

struct Capture {
    run_id: String,
    results: HashMap<u32, Arc<ResultData>>,
    finished: bool,
    masking: Option<MaskLease>,
}

#[derive(Default)]
pub struct ResultCache(Mutex<HashMap<(String, String), Capture>>);

impl ResultCache {
    fn captures(&self) -> MutexGuard<'_, HashMap<(String, String), Capture>> {
        self.0.lock().unwrap_or_else(|error| error.into_inner())
    }

    pub fn begin(&self, owner: &str, tab_id: &str, run_id: &str) {
        self.begin_captured(owner, tab_id, run_id, None);
    }

    pub(crate) fn begin_captured(
        &self,
        owner: &str,
        tab_id: &str,
        run_id: &str,
        masking: Option<MaskLease>,
    ) {
        self.captures().insert(
            (owner.into(), tab_id.into()),
            Capture {
                run_id: run_id.into(),
                results: HashMap::new(),
                finished: false,
                masking,
            },
        );
    }

    #[cfg(feature = "desktop")]
    pub(crate) fn store_finished(
        &self,
        owner: &str,
        tab_id: &str,
        run_id: &str,
        data: ResultData,
        masking: MaskLease,
    ) {
        self.captures().insert(
            (owner.into(), tab_id.into()),
            Capture {
                run_id: run_id.into(),
                results: HashMap::from([(0, Arc::new(data))]),
                finished: true,
                masking: Some(masking),
            },
        );
    }

    pub(crate) fn invalidate_masking(&self, profile: &str) {
        self.captures().retain(|_, capture| {
            capture
                .masking
                .as_ref()
                .is_none_or(|lease| !lease.profile_id.is_empty() && lease.profile_id != profile)
        });
    }

    pub fn observe(&self, owner: &str, tab_id: &str, run_id: &str, event: &QueryEvent) {
        let mut captures = self.captures();
        let Some(capture) = captures
            .get_mut(&(owner.into(), tab_id.into()))
            .filter(|capture| capture.run_id == run_id)
        else {
            return;
        };
        match event {
            QueryEvent::ResultStarted {
                columns,
                result_index,
                ..
            } => Arc::make_mut(capture.results.entry(*result_index).or_default())
                .columns
                .clone_from(columns),
            QueryEvent::Rows {
                rows, result_index, ..
            } => Arc::make_mut(capture.results.entry(*result_index).or_default())
                .rows
                .extend_from_slice(rows),
            QueryEvent::Finished { .. } => capture.finished = true,
            QueryEvent::Started { .. }
            | QueryEvent::Transaction { .. }
            | QueryEvent::Message { .. }
            | QueryEvent::ResultCompleted { .. }
            | QueryEvent::Truncated { .. } => (),
        }
    }

    pub fn forget(&self, owner: &str, tab_id: &str, run_id: Option<&str>) {
        let mut captures = self.captures();
        let key = (owner.into(), tab_id.into());
        if captures
            .get(&key)
            .is_some_and(|capture| run_id.is_none_or(|run| run == capture.run_id))
        {
            captures.remove(&key);
        }
    }

    pub fn snapshot(&self, owner: &str, spec: &ExportSpec) -> Result<Arc<ResultData>, AppError> {
        let captures = self.captures();
        let snapshot = captures.iter().find_map(|((window, _), capture)| {
            if window == owner && capture.run_id == spec.run_id && capture.finished {
                capture
                    .results
                    .get(&spec.result_index)
                    .filter(|data| !data.columns.is_empty())
                    .map(|data| (data.clone(), capture.masking.clone()))
            } else {
                None
            }
        });
        let (data, masking) = snapshot.ok_or_else(result_unavailable)?;
        drop(captures);
        if let Some(masking) = masking {
            masking.check()?;
        }
        validate(&data, spec)?;
        Ok(data)
    }

    pub(crate) fn lease(&self, owner: &str, run_id: &str) -> Result<MaskLease, AppError> {
        self.captures()
            .iter()
            .find_map(|((window, _), capture)| {
                (window == owner && capture.run_id == run_id && capture.finished)
                    .then(|| capture.masking.clone())
                    .flatten()
            })
            .ok_or_else(result_unavailable)
    }

    #[cfg(any(feature = "desktop", test))]
    pub(crate) fn snapshot_workbook(
        &self,
        owner: &str,
        spec: crate::xlsx::WorkbookSpec,
    ) -> Result<(Vec<crate::xlsx::SelectedSheet>, MaskLease), AppError> {
        use crate::xlsx::SelectedSheet;

        if spec.sheets.is_empty() {
            return Err(invalid_selection());
        }
        let captures = self.captures();
        let capture = captures
            .iter()
            .find_map(|((window, _), capture)| {
                (window == owner && capture.run_id == spec.run_id && capture.finished)
                    .then_some(capture)
            })
            .ok_or_else(result_unavailable)?;
        let masking = capture.masking.clone().ok_or_else(result_unavailable)?;
        let mut seen = HashSet::new();
        let sheets = spec
            .sheets
            .into_iter()
            .map(|sheet| {
                if !seen.insert(sheet.result_index) {
                    return Err(invalid_selection());
                }
                let data = capture
                    .results
                    .get(&sheet.result_index)
                    .ok_or_else(result_unavailable)?;
                Ok(SelectedSheet {
                    data: Arc::clone(data),
                    spec: sheet,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        drop(captures);
        masking.check()?;
        for sheet in &sheets {
            sheet.validate()?;
        }
        Ok((sheets, masking))
    }
}

fn result_unavailable() -> AppError {
    AppError::new(
        "result_unavailable",
        "This result is no longer available to export. Run the statement again.",
        true,
    )
}

fn validate(data: &ResultData, spec: &ExportSpec) -> Result<(), AppError> {
    if spec.null_marker.len() > 256 {
        return Err(invalid_selection());
    }
    validate_selection(data, &spec.row_ids, &spec.column_ids)
}

pub(crate) fn validate_selection(
    data: &ResultData,
    rows: &[usize],
    columns: &[usize],
) -> Result<(), AppError> {
    let valid = |ids: &[usize], count| {
        ids.len() <= count
            && ids.iter().all(|&id| id < count)
            && ids.iter().collect::<HashSet<_>>().len() == ids.len()
    };
    if columns.is_empty() || !valid(rows, data.rows.len()) || !valid(columns, data.columns.len()) {
        return Err(invalid_selection());
    }
    Ok(())
}

fn invalid_selection() -> AppError {
    AppError::new(
        "export_selection",
        "The rows or columns selected for export are no longer valid.",
        false,
    )
}

pub fn export_csv(
    data: &ResultData,
    spec: &ExportSpec,
    path: Option<&Path>,
) -> Result<Option<ExportReport>, AppError> {
    export_csv_guarded(data, spec, path, None)
}

pub(crate) fn export_csv_guarded(
    data: &ResultData,
    spec: &ExportSpec,
    path: Option<&Path>,
    masking: Option<&MaskLease>,
) -> Result<Option<ExportReport>, AppError> {
    let Some(path) = path else { return Ok(None) };
    validate(data, spec)?;
    write_csv(data, spec, path, masking)?;
    Ok(Some(ExportReport {
        rows: spec.row_ids.len(),
    }))
}

fn write_csv(
    data: &ResultData,
    spec: &ExportSpec,
    path: &Path,
    masking: Option<&MaskLease>,
) -> Result<(), AppError> {
    let write_error = |_| {
        AppError::new(
            "csv_write",
            "Could not save the CSV. Verify that the destination is writable and is not open in another app.",
            true,
        )
    };
    if let Some(masking) = masking {
        masking.check()?;
    }
    let directory = path.parent().unwrap_or_else(|| Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(directory).map_err(write_error)?;
    {
        let mut output = BufWriter::new(temporary.as_file_mut());
        if spec.utf8_bom {
            output.write_all(UTF8_BOM).map_err(write_error)?;
        }
        write_row(
            &mut output,
            spec.column_ids
                .iter()
                .map(|&column| data.columns[column].as_str()),
            spec.neutralize_formulas,
        )
        .map_err(write_error)?;
        for &id in &spec.row_ids {
            if let Some(masking) = masking {
                masking.check()?;
            }
            let row = &data.rows[id];
            write_row(
                &mut output,
                spec.column_ids.iter().map(|&column| {
                    row.get(column)
                        .and_then(Option::as_deref)
                        .unwrap_or(&spec.null_marker)
                }),
                spec.neutralize_formulas,
            )
            .map_err(write_error)?;
        }
        output.flush().map_err(write_error)?;
    }
    temporary.as_file().sync_all().map_err(write_error)?;
    let _guard = masking.map(MaskLease::guard).transpose()?;
    temporary
        .persist(path)
        .map_err(|problem| write_error(problem.error))?;
    Ok(())
}

/// A plain number such as -5 or 1.5e3, which a spreadsheet never reads as a formula.
pub(crate) fn is_number(value: &str) -> bool {
    value
        .bytes()
        .all(|byte| matches!(byte, b'0'..=b'9' | b'.' | b'e' | b'E' | b'+' | b'-'))
        && serde_json::from_str::<serde_json::Number>(value).is_ok()
}

pub(crate) fn write_row<'a>(
    output: &mut impl Write,
    fields: impl Iterator<Item = &'a str>,
    neutralize: bool,
) -> io::Result<()> {
    let mut fields = fields.enumerate().peekable();
    while let Some((index, value)) = fields.next() {
        if index > 0 {
            output.write_all(b",")?;
        }
        let prefix = neutralize
            && (value.starts_with(['\t', '\r', '\n'])
                || value.trim_start().starts_with(['=', '+', '-', '@']))
            && !is_number(value);
        let quote = value.contains([',', '"', '\r', '\n'])
            || (index == 0 && value.is_empty() && fields.peek().is_none());
        if quote {
            output.write_all(b"\"")?;
        }
        if prefix {
            output.write_all(b"'")?;
        }
        if quote {
            output.write_all(value.replace('"', "\"\"").as_bytes())?;
            output.write_all(b"\"")?;
        } else {
            output.write_all(value.as_bytes())?;
        }
    }
    output.write_all(b"\r\n")
}
