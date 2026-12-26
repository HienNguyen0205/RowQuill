use rowquill::{
    postgres::connection::profile_from_url,
    sql_span::TextSelection,
    workspace::{Draft, Layout, Workspace, WorkspaceSnapshot},
};

#[test]
fn restores_unsaved_tabs_and_layout_without_restoring_session() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("workspace.sqlite");
    let snapshot = WorkspaceSnapshot {
        active_id: "draft".into(),
        tabs: vec![Draft {
            id: "draft".into(),
            title: "test.sql".into(),
            text: "SELECT 42;".into(),
            saved_text: "SELECT 1;".into(),
            connection_id: "profile".into(),
            selection: TextSelection {
                anchor_utf16: 3,
                focus_utf16: 6,
            },
            eol: "\n".into(),
            path: Some("C:/scratch/test.sql".into()),
            preview: false,
            table: None,
        }],
        layout: Layout {
            explorer_width: 310,
            results_height: 355,
            explorer_hidden: false,
            theme: "light".into(),
            density: "compact".into(),
        },
    };
    {
        let app = Workspace::open(&path).unwrap();
        app.save(&snapshot).unwrap();
    }
    let reopened = Workspace::open(&path).unwrap();
    assert_eq!(reopened.restore().unwrap().unwrap(), snapshot);
    assert!(
        !serde_json::to_string(&snapshot)
            .unwrap()
            .contains("sessionId")
    );
}

#[test]
fn history_disabled_profile_does_not_append() {
    let directory = tempfile::tempdir().unwrap();
    let workspace = Workspace::open(&directory.path().join("workspace.sqlite")).unwrap();
    let (mut profile, _) = profile_from_url("postgres://test@localhost/postgres").unwrap();
    profile.save_history = true;
    workspace.record(&profile, "SELECT 1").unwrap();
    profile.save_history = false;
    workspace.record(&profile, "SELECT 2").unwrap();
    let history = workspace
        .history(Some(&profile.id), None, "select")
        .unwrap();
    assert_eq!(history.items.len(), 1);
    assert_eq!(history.items[0].sql, "SELECT 1");
    workspace.clear_history(Some(&profile.id)).unwrap();
    assert!(workspace.history(None, None, "").unwrap().items.is_empty());
}
