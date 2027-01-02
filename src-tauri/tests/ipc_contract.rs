use rowquill::query::{QueryEvent, RunStatus};

#[test]
fn rust_events_match_the_frontend_fixture() {
    let events = vec![
        QueryEvent::ResultStarted {
            run_id: "fixture".into(),
            result_index: 0,
            columns: vec!["value".into(), "value".into()],
        },
        QueryEvent::Rows {
            run_id: "fixture".into(),
            result_index: 0,
            batch_seq: 0,
            rows: vec![vec![Some("9223372036854775807".into()), None]],
            binary: vec![],
            masked: vec![],
            emitted_at_ms: None,
        },
        QueryEvent::Rows {
            run_id: "fixture".into(),
            result_index: 0,
            batch_seq: 1,
            rows: vec![vec![Some("0x4142".into()), Some("0x4142".into())]],
            binary: vec![(0, 1)],
            masked: vec![],
            emitted_at_ms: None,
        },
        QueryEvent::Message {
            run_id: "fixture".into(),
            message: "fixture notice".into(),
        },
        QueryEvent::Truncated {
            run_id: "fixture".into(),
        },
        QueryEvent::Finished {
            run_id: "fixture".into(),
            status: RunStatus::Succeeded,
            elapsed_ms: 12,
            truncated: false,
            displayed_rows: 1,
            affected_rows: Some("1".into()),
            error: None,
            session_closed: false,
            session_status: None,
        },
    ];
    let expected: serde_json::Value =
        serde_json::from_str(include_str!("../../tests/fixtures/ipc/query-events.json")).unwrap();
    assert_eq!(serde_json::to_value(events).unwrap(), expected);
}
