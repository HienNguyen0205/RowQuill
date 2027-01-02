use crate::{
    data_tools::cross_source::JoinCancellation,
    error::AppError,
    export::{ExportReport, ResultData, is_number, validate_selection},
    masking::MaskLease,
};
use rust_xlsxwriter::{DocProperties, ExcelDateTime, Format, Workbook, XlsxError};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Seek, SeekFrom, Write},
    path::Path,
    sync::Arc,
};

const MAX_ROWS: usize = 1_048_576;
const MAX_COLUMNS: usize = 16_384;
const MAX_SHEET_NAME: usize = 31;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkbookSpec {
    pub run_id: String,
    pub sheets: Vec<WorkbookSheet>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkbookSheet {
    pub result_index: u32,
    pub name: String,
    pub row_ids: Vec<usize>,
    pub column_ids: Vec<usize>,
}

pub(crate) struct SelectedSheet {
    pub data: Arc<ResultData>,
    pub spec: WorkbookSheet,
}

impl SelectedSheet {
    pub(crate) fn validate(&self) -> Result<(), AppError> {
        if self.spec.row_ids.len() >= MAX_ROWS || self.spec.column_ids.len() > MAX_COLUMNS {
            return Err(sheet_limit());
        }
        validate_selection(&self.data, &self.spec.row_ids, &self.spec.column_ids)
    }
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct WorkbookProgress {
    rows_written: usize,
    total_rows: usize,
    packing: bool,
}

pub(crate) fn sheet_name(raw: &str, used: &[String]) -> String {
    fn truncate(text: &str, max: usize) -> &str {
        let mut units = 0;
        for (index, character) in text.char_indices() {
            units += character.len_utf16();
            if units > max {
                return &text[..index];
            }
        }
        text
    }
    fn trim(text: &str) -> &str {
        text.trim_matches(|character: char| character.is_whitespace() || character == '\'')
    }

    let sanitized: String = raw
        .chars()
        .map(|character| match character {
            '[' | ']' | ':' | '*' | '?' | '/' | '\\' | '\u{fffe}' | '\u{ffff}' => '_',
            character if character.is_control() => '_',
            character => character,
        })
        .collect();
    let base = trim(truncate(trim(&sanitized), MAX_SHEET_NAME));
    let base = if base.is_empty() { "Sheet" } else { base };
    let taken = |candidate: &str| {
        let lower = candidate.to_lowercase();
        lower == "history" || used.iter().any(|existing| existing.to_lowercase() == lower)
    };
    if !taken(base) {
        return base.to_owned();
    }
    (2..)
        .map(|index| {
            let suffix = format!(" ({index})");
            format!(
                "{}{suffix}",
                trim(truncate(base, MAX_SHEET_NAME - suffix.len()))
            )
        })
        .find(|candidate| !taken(candidate))
        .expect("unused worksheet name")
}

fn sheet_limit() -> AppError {
    AppError::new(
        "xlsx_sheet_limit",
        "An Excel sheet can contain up to 1,048,575 data rows and 16,384 columns. Reduce the selection and try again.",
        false,
    )
}

fn write_error() -> AppError {
    AppError::new(
        "xlsx_write",
        "Could not save the Excel workbook. Verify that the destination is writable and is not open in another app.",
        true,
    )
}

fn xlsx_error(error: XlsxError) -> AppError {
    match error {
        XlsxError::RowColumnLimitError => sheet_limit(),
        XlsxError::MaxStringLengthExceeded => AppError::new(
            "xlsx_cell_limit",
            "An Excel cell can contain up to 32,767 characters. Filter out the affected row or hide the column and try again.",
            false,
        ),
        _ => write_error(),
    }
}

/// The value and its decimal places. The source column type is unknown, so text that could be a
/// code, such as `12E4`, stays text. Databases write exponents as `e+20` or `e-05`.
fn plain_number(text: &str) -> Option<(f64, usize)> {
    if text.len() > 32 || !is_number(text) {
        return None;
    }
    let (mantissa, exponent) = text.split_once(['e', 'E']).unwrap_or((text, ""));
    if text.contains('E') || text.contains('e') && !exponent.starts_with(['+', '-']) {
        return None;
    }
    let significant_digits = mantissa
        .bytes()
        .filter(u8::is_ascii_digit)
        .skip_while(|&digit| digit == b'0')
        .count();
    if significant_digits > 15 || (significant_digits == 0 && text.starts_with('-')) {
        return None;
    }
    let value = text.parse::<f64>().ok()?;
    // Stay within Excel's normal floating-point range, including underflow from exponent notation.
    let decimals = if exponent.is_empty() {
        mantissa
            .split_once('.')
            .map_or(0, |(_, digits)| digits.len())
    } else {
        0
    };
    (significant_digits == 0 || (1e-300..=1e300).contains(&value.abs()))
        .then_some((value, decimals))
}

fn iso_date(text: &str) -> Option<ExcelDateTime> {
    let [y1, y2, y3, y4, b'-', m1, m2, b'-', d1, d2] = *text.as_bytes() else {
        return None;
    };
    if ![y1, y2, y3, y4, m1, m2, d1, d2]
        .iter()
        .all(u8::is_ascii_digit)
    {
        return None;
    }
    let year: u16 = text[..4].parse().ok()?;
    let month = text[5..7].parse().ok()?;
    let day = text[8..10].parse().ok()?;
    // Excel exposes 1900-02-29 for Lotus compatibility even though the date never existed.
    if year == 1900 && month == 2 && day == 29 {
        return None;
    }
    ExcelDateTime::from_ymd(year, month, day).ok()
}

fn checkpoint(cancel: &JoinCancellation, masking: &MaskLease) -> Result<bool, AppError> {
    masking.check()?;
    Ok(!cancel.is_cancelled())
}

struct CancelWriter<'a, W> {
    output: W,
    cancel: &'a JoinCancellation,
}

impl<W: Write> Write for CancelWriter<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.cancel.is_cancelled() {
            return Err(io::Error::other("workbook export cancelled"));
        }
        self.output.write(bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }
}

impl<W: Seek> Seek for CancelWriter<'_, W> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.output.seek(position)
    }
}

pub(crate) fn write_workbook(
    sheets: &[SelectedSheet],
    path: &Path,
    masking: &MaskLease,
    cancel: &JoinCancellation,
    progress: impl Fn(WorkbookProgress),
) -> Result<Option<ExportReport>, AppError> {
    if !checkpoint(cancel, masking)? {
        return Ok(None);
    }

    let directory = path
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut temporary = tempfile::NamedTempFile::new_in(directory).map_err(|_| write_error())?;
    let mut workbook = Workbook::new();
    workbook.set_tempdir(directory).map_err(xlsx_error)?;
    workbook.use_zip_large_file(true);
    workbook.set_properties(
        &DocProperties::new().set_comment("SQL NULL values are written as blank cells."),
    );
    let bold = Format::new().set_bold();
    let date_format = Format::new().set_num_format("yyyy-mm-dd");
    let blank = Format::new();
    // `93.50` keeps both digits on screen.
    let decimal_formats: Vec<_> = (1..=15)
        .map(|places| Format::new().set_num_format(format!("0.{}", "0".repeat(places))))
        .collect();
    let mut names = Vec::new();
    let mut status = WorkbookProgress {
        rows_written: 0,
        total_rows: sheets.iter().map(|sheet| sheet.spec.row_ids.len()).sum(),
        packing: false,
    };
    progress(status);

    for SelectedSheet { data, spec } in sheets {
        if !checkpoint(cancel, masking)? {
            return Ok(None);
        }
        let name = sheet_name(&spec.name, &names);
        let sheet = workbook
            .add_worksheet_with_constant_memory()
            .map_err(xlsx_error)?;
        sheet.set_name(&name).map_err(xlsx_error)?;
        names.push(name);
        sheet.set_freeze_panes(1, 0).map_err(xlsx_error)?;
        sheet
            .autofilter(
                0,
                0,
                spec.row_ids.len() as u32,
                spec.column_ids.len() as u16 - 1,
            )
            .map_err(xlsx_error)?;
        for (column, &source) in spec.column_ids.iter().enumerate() {
            sheet
                .write_string_with_format(0, column as u16, &data.columns[source], &bold)
                .map_err(xlsx_error)?;
        }
        for (index, &source_row) in spec.row_ids.iter().enumerate() {
            if !checkpoint(cancel, masking)? {
                return Ok(None);
            }
            let row = (index + 1) as u32;
            for (index, &source_column) in spec.column_ids.iter().enumerate() {
                let column = index as u16;
                let value = data.rows[source_row]
                    .get(source_column)
                    .and_then(Option::as_deref);
                match value {
                    None | Some("") => sheet.write_blank(row, column, &blank),
                    Some(value) => {
                        if let Some((number, decimals)) = plain_number(value) {
                            match decimals
                                .checked_sub(1)
                                .and_then(|index| decimal_formats.get(index))
                            {
                                Some(format) => {
                                    sheet.write_number_with_format(row, column, number, format)
                                }
                                None => sheet.write_number(row, column, number),
                            }
                        } else if let Some(date) = iso_date(value) {
                            sheet.write_datetime_with_format(row, column, &date, &date_format)
                        } else {
                            sheet.write_string(row, column, value)
                        }
                    }
                }
                .map_err(xlsx_error)?;
            }
            status.rows_written += 1;
            if status.rows_written.is_multiple_of(1_024) {
                progress(status);
            }
        }
    }

    status.packing = true;
    progress(status);
    if !checkpoint(cancel, masking)? {
        return Ok(None);
    }
    let packed = workbook.save_to_writer(CancelWriter {
        output: temporary.as_file_mut(),
        cancel,
    });
    if !checkpoint(cancel, masking)? {
        return Ok(None);
    }
    packed.map_err(xlsx_error)?;
    temporary.as_file().sync_all().map_err(|_| write_error())?;
    let _guard = masking.guard()?;
    if cancel.is_cancelled() {
        return Ok(None);
    }
    temporary.persist(path).map_err(|_| write_error())?;
    Ok(Some(ExportReport {
        rows: status.rows_written,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        export::ResultCache,
        masking::{MASK_MARKER, MaskPolicy, MaskRegistry, MaskRule, QueryProjection, Treatment},
        query::{QueryEvent, RunStatus},
    };
    use calamine::{Data, Reader, Xlsx, open_workbook};
    use std::{fs, fs::File, io::Read};

    const SENTINEL: &str = "a06-sensitive-workbook-sentinel";

    fn fixture() -> (ResultCache, MaskRegistry, WorkbookSpec) {
        let registry = MaskRegistry::default();
        let lease = registry
            .read("profile", || {
                Ok(Some(MaskPolicy {
                    strict: false,
                    rules: vec![MaskRule {
                        schema: None,
                        table: None,
                        column: "secret".into(),
                        treatment: Treatment::Full,
                        token: false,
                    }],
                }))
            })
            .unwrap();
        let results = ResultCache::default();
        results.begin_captured("owner", "tab", "run", Some(lease.clone()));
        let mut projection = QueryProjection::default();
        let mut emit = |mut event| {
            projection.project(&mut event, &lease);
            results.observe("owner", "tab", "run", &event);
        };
        for (index, columns, rows) in [
            (
                1,
                vec![
                    "secret",
                    "total",
                    "note",
                    "code",
                    "when",
                    "local_date",
                    "empty",
                ],
                vec![
                    vec![
                        Some(SENTINEL),
                        Some("9223372036854775807"),
                        Some("=1+1"),
                        Some("007"),
                        Some("2027-01-03T08:00:00+07:00"),
                        Some("2027-01-03"),
                        None,
                    ],
                    vec![
                        Some(SENTINEL),
                        Some("93.5"),
                        Some("á & < >"),
                        None,
                        None,
                        None,
                        None,
                    ],
                    vec![
                        Some(SENTINEL),
                        Some("800"),
                        Some("this row was filtered out"),
                    ],
                ],
            ),
            (3, vec!["id"], vec![vec![Some("1")], vec![Some("2")]]),
        ] {
            emit(QueryEvent::ResultStarted {
                run_id: "run".into(),
                result_index: index,
                columns: columns.into_iter().map(str::to_owned).collect(),
            });
            emit(QueryEvent::Rows {
                run_id: "run".into(),
                result_index: index,
                batch_seq: index,
                rows: rows
                    .into_iter()
                    .map(|row| {
                        row.into_iter()
                            .map(|cell| cell.map(str::to_owned))
                            .collect()
                    })
                    .collect(),
                binary: vec![],
                masked: vec![],
                emitted_at_ms: None,
            });
        }
        emit(QueryEvent::Finished {
            run_id: "run".into(),
            status: RunStatus::Succeeded,
            elapsed_ms: 1,
            truncated: false,
            displayed_rows: 5,
            affected_rows: None,
            error: None,
            session_closed: false,
            session_status: None,
        });
        let specs = WorkbookSpec {
            run_id: "run".into(),
            sheets: vec![
                WorkbookSheet {
                    result_index: 1,
                    name: "Orders".into(),
                    row_ids: vec![1, 0],
                    column_ids: vec![1, 0, 2, 3, 4, 5, 6],
                },
                WorkbookSheet {
                    result_index: 3,
                    name: "orders".into(),
                    row_ids: vec![1],
                    column_ids: vec![0],
                },
            ],
        };
        (results, registry, specs)
    }

    #[test]
    fn a06_only_plain_numbers_become_numbers() {
        for code in [
            "12E4",
            "1e5",
            "007",
            "1.",
            "9223372036854775807",
            "-0",
            "+1",
            "1,5",
        ] {
            assert!(plain_number(code).is_none(), "{code}");
        }
        for (text, value, decimals) in [
            ("93.50", 93.5, 2),
            ("120", 120.0, 0),
            ("-1.25", -1.25, 2),
            ("1e-05", 1e-5, 0),
            ("1.5e+20", 1.5e20, 0),
        ] {
            assert_eq!(plain_number(text), Some((value, decimals)), "{text}");
        }
    }

    #[test]
    fn a06_sheet_name() {
        assert_eq!(sheet_name("Orders", &["orders".into()]), "Orders (2)");
        assert_eq!(sheet_name("'a:/?*[]\\b'", &[]), "a_______b");
        assert_eq!(sheet_name("'  '", &[]), "Sheet");
        assert_eq!(sheet_name("History", &[]), "History (2)");
        let long = "📦".repeat(20);
        let first = sheet_name(&long, &[]);
        let second = sheet_name(&long, std::slice::from_ref(&first));
        assert_eq!(first.encode_utf16().count(), 30);
        assert!(second.ends_with(" (2)"));
        assert!(second.encode_utf16().count() <= 31);
    }

    #[test]
    fn a06_reads_native_workbook_and_excludes_unselected_and_masked_values() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("orders.xlsx");
        fs::write(&path, b"previous file").unwrap();
        let (results, _, spec) = fixture();
        let (sheets, masking) = results.snapshot_workbook("owner", spec).unwrap();
        let report = write_workbook(
            &sheets,
            &path,
            &masking,
            &JoinCancellation::default(),
            |_| {},
        )
        .unwrap()
        .unwrap();
        assert_eq!(report.rows, 3);

        let mut workbook: Xlsx<_> = open_workbook(&path).unwrap();
        assert_eq!(workbook.sheet_names(), ["Orders", "orders (2)"]);
        let orders = workbook.worksheet_range("Orders").unwrap();
        assert_eq!(orders.get_size(), (3, 7));
        assert_eq!(orders[(0, 0)], Data::String("total".into()));
        assert_eq!(orders[(0, 1)], Data::String("secret".into()));
        assert_eq!(orders[(1, 0)], Data::Float(93.5));
        assert_eq!(orders[(1, 2)], Data::String("á & < >".into()));
        assert_eq!(orders[(2, 0)], Data::String("9223372036854775807".into()));
        assert_eq!(orders[(2, 1)], Data::String(MASK_MARKER.into()));
        assert_eq!(orders[(2, 2)], Data::String("=1+1".into()));
        assert_eq!(orders[(2, 3)], Data::String("007".into()));
        assert_eq!(
            orders[(2, 4)],
            Data::String("2027-01-03T08:00:00+07:00".into())
        );
        assert!(matches!(orders[(2, 5)], Data::DateTime(_)));
        assert_eq!(orders[(2, 6)], Data::Empty);
        assert!(workbook.worksheet_formula("Orders").unwrap().is_empty());
        let other = workbook.worksheet_range("orders (2)").unwrap();
        assert_eq!(other.get_size(), (2, 1));
        assert_eq!(other[(1, 0)], Data::Float(2.0));

        let mut archive = zip::ZipArchive::new(File::open(&path).unwrap()).unwrap();
        for part in 0..archive.len() {
            let mut entry = archive.by_index(part).unwrap();
            let mut xml = String::new();
            entry.read_to_string(&mut xml).unwrap();
            assert!(!xml.contains(SENTINEL));
            assert!(!xml.contains("this row was filtered out"));
            let name = entry.name().unwrap();
            if name == "xl/worksheets/sheet1.xml" {
                assert!(xml.contains("<autoFilter ref=\"A1:G3\""));
                assert!(xml.contains("state=\"frozen\""));
                assert!(!xml.contains("<f>"));
            }
            if name == "docProps/core.xml" {
                assert!(xml.contains("SQL NULL values are written as blank cells."));
            }
        }
    }

    #[test]
    fn a06_failed_or_cancelled_writes_leave_the_target_and_no_temporary_files() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("orders.xlsx");
        fs::write(&path, b"previous file").unwrap();
        let (results, registry, spec) = fixture();
        let (mut sheets, masking) = results.snapshot_workbook("owner", spec).unwrap();
        let stop = JoinCancellation::default();
        assert!(
            write_workbook(&sheets, &path, &masking, &stop, |progress| {
                if progress.packing {
                    stop.cancel();
                }
            })
            .unwrap()
            .is_none()
        );

        let keep = JoinCancellation::default();
        let unavailable = directory.path().join("disconnected").join("orders.xlsx");
        assert_eq!(
            write_workbook(&sheets, &unavailable, &masking, &keep, |_| {})
                .unwrap_err()
                .code,
            "xlsx_write"
        );
        let long_cell = Arc::make_mut(&mut sheets[0].data).rows[0][1].replace("📦".repeat(16_384));
        assert_eq!(
            write_workbook(&sheets, &path, &masking, &keep, |_| {})
                .unwrap_err()
                .code,
            "xlsx_cell_limit"
        );
        Arc::make_mut(&mut sheets[0].data).rows[0][1] = long_cell;

        assert_eq!(
            write_workbook(&sheets, &path, &masking, &keep, |progress| {
                if progress.packing {
                    registry.update("profile", || Ok(())).unwrap();
                }
            })
            .unwrap_err()
            .code,
            "mask_policy_changed"
        );

        assert_eq!(fs::read(&path).unwrap(), b"previous file");
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
        sheets[0].spec.row_ids = vec![0; MAX_ROWS];
        assert_eq!(sheets[0].validate().unwrap_err().code, "xlsx_sheet_limit");
    }
}
