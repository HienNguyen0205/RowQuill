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
