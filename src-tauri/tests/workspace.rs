use rowquill::{
    postgres::connection::profile_from_url,
    profiles::Profiles,
    secrets::MemorySecrets,
    sql_span::TextSelection,
    workspace::{Draft, Layout, Workspace, WorkspaceSnapshot},
};
use std::sync::Arc;

#[test]
fn upgrades_an_mvp_workspace_with_profiles_history_and_unsaved_sql() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("workspace.sqlite");
    let id = "ac877dbd-9ab1-4ff4-b3bc-f14a7c576582";
    let profile = serde_json::json!({
        "id": id, "label": "MVP PostgreSQL", "host": "localhost", "port": 5432,
        "database": "postgres", "user": "test", "tls": {"mode": "verifyFull"},
        "environment": "local", "group": null, "saveHistory": true
    });
    let snapshot = serde_json::json!({
        "activeId": "draft", "tabs": [{ "id": "draft", "title": "mvp.sql", "text": "SELECT 'Hà Nội';", "savedText": "",
        "connectionId": id, "selection": {"anchorUtf16": 7, "focusUtf16": 15}, "eol": "\n", "path": null, "preview": false }],
        "layout": { "explorerWidth": 310, "resultsHeight": 265, "explorerHidden": false, "theme": "light", "density": "compact" }
    });
    {
        let mvp = rusqlite::Connection::open(&path).unwrap();
        mvp.execute_batch(include_str!("../migrations/001_init.sql"))
            .unwrap();
        mvp.execute_batch(include_str!("../migrations/002_workspace.sql"))
            .unwrap();
        mvp.execute(
            "INSERT INTO profiles (id,label,profile_json) VALUES (?1,?2,?3)",
            (id, "MVP PostgreSQL", profile.to_string()),
        )
        .unwrap();
        mvp.execute("INSERT INTO query_history (connection_id,connection_label,sql,started_at) VALUES (?1,?2,?3,?4)", (id, "MVP PostgreSQL", "SELECT 17", 100i64)).unwrap();
        mvp.execute(
            "INSERT INTO workspace (singleton,snapshot) VALUES (1,?1)",
            [snapshot.to_string()],
        )
        .unwrap();
    }
    let profiles = Profiles::open(&path, Arc::new(MemorySecrets::default())).unwrap();
    let migrated = profiles.get(id).unwrap();
    assert_eq!(migrated.label, "MVP PostgreSQL");
    assert!(!migrated.grid_read_only);
    assert!(migrated.ssh.is_none());
    assert_eq!(migrated.connect_timeout_seconds, 10);
    let workspace = Workspace::open(&path).unwrap();
    let restored = workspace.restore().unwrap().unwrap();
    assert_eq!(restored.tabs[0].text, "SELECT 'Hà Nội';");
    assert_eq!(restored.tabs[0].connection_id, id);
    assert_eq!(restored.tabs[0].selection.focus_utf16, 15);
    assert_eq!(restored.layout.explorer_width, 310);
    assert_eq!(
        workspace.history(Some(id), None, "").unwrap().items[0].sql,
        "SELECT 17"
    );
    assert!(workspace.productivity().unwrap().snippets.is_empty());
    let version: u32 = rusqlite::Connection::open(&path)
        .unwrap()
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, 3);
}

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
