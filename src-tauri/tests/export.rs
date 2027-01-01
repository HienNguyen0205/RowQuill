use rowquill::export::{ExportSpec, ResultData, export_csv};
use std::fs;

fn fixture() -> (ResultData, ExportSpec) {
    (
        ResultData {
            columns: vec!["value".into(), "value".into()],
            rows: vec![
                vec![Some("9223372036854775807".into()), None],
                vec![Some("=A1,\n\"đỏ\"".into()), Some(String::new())],
            ],
        },
        ExportSpec {
            run_id: "run".into(),
            result_index: 0,
            row_ids: vec![1, 0],
            column_ids: vec![1, 0],
            neutralize_formulas: true,
            utf8_bom: false,
            null_marker: "<NULL>".into(),
        },
    )
}

#[test]
fn exports_visible_subset_in_display_order() {
    let directory = tempfile::tempdir().unwrap();
    let destination = directory.path().join("results.csv");
    let (data, spec) = fixture();
    let report = export_csv(&data, &spec, Some(&destination))
        .unwrap()
        .unwrap();
    assert_eq!(report.rows, 2);
    assert_eq!(
        fs::read_to_string(destination).unwrap(),
        "value,value\r\n,\"'=A1,\n\"\"đỏ\"\"\"\r\n<NULL>,9223372036854775807\r\n"
    );
}

#[test]
fn cancelled_export_preserves_existing_target() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("original.csv");
    fs::write(&path, "existing").unwrap();
    let (data, mut spec) = fixture();
    assert!(export_csv(&data, &spec, None).unwrap().is_none());
    spec.row_ids = vec![99];
    assert!(export_csv(&data, &spec, Some(&path)).is_err());
    assert_eq!(fs::read_to_string(path).unwrap(), "existing");
}

#[test]
fn neutralizing_formulas_keeps_numbers_and_the_mark_survives_an_import() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("balances.csv");
    let (mut data, mut spec) = fixture();
    let values = [
        "-5", "-3.5e2", "-0.50", "+5", "-abc", "-1+2", "- 5", "=1", "@a", "ố",
    ];
    data.columns = vec!["v".into()];
    data.rows = values.map(|value| vec![Some(value.into())]).to_vec();
    spec.row_ids = (0..values.len()).collect();
    spec.column_ids = vec![0];
    spec.utf8_bom = true;
    export_csv(&data, &spec, Some(&path)).unwrap();
    let bytes = fs::read(&path).unwrap();
    assert_eq!(
        std::str::from_utf8(&bytes).unwrap(),
        "\u{feff}v\r\n-5\r\n-3.5e2\r\n-0.50\r\n'+5\r\n'-abc\r\n'-1+2\r\n'- 5\r\n'=1\r\n'@a\r\nố\r\n"
    );
    let preview = rowquill::data_tools::parse_import(&bytes, "csv")
        .unwrap()
        .preview();
    assert_eq!(preview.columns, ["v"]);
    assert_eq!(preview.sample[0][0].as_deref(), Some("-5"));
}

#[test]
fn a_single_empty_field_is_quoted() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("notes.csv");
    let (mut data, mut spec) = fixture();
    data.columns = vec!["note".into()];
    data.rows = ["a", "", "b"].map(|note| vec![Some(note.into())]).to_vec();
    spec.row_ids = vec![0, 1, 2];
    spec.column_ids = vec![0];
    export_csv(&data, &spec, Some(&path)).unwrap();
    let bytes = fs::read(&path).unwrap();
    assert_eq!(bytes, b"note\r\na\r\n\"\"\r\nb\r\n");
    assert_eq!(
        rowquill::data_tools::parse_import(&bytes, "csv")
            .unwrap()
            .preview()
            .rows,
        3
    );
    data.columns.push("other".into());
    data.rows = vec![vec![Some(String::new()), Some(String::new())]];
    spec.row_ids = vec![0];
    spec.column_ids = vec![0, 1];
    export_csv(&data, &spec, Some(&path)).unwrap();
    assert_eq!(fs::read(&path).unwrap(), b"note,other\r\n,\r\n");
}
