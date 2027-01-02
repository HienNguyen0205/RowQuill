use rowquill::{
    postgres::connection::profile_from_url,
    profiles::{Engine, Profiles},
    secrets::MemorySecrets,
    sql_span::TextSelection,
    workspace::{Draft, Layout, NewPlan, Workspace, WorkspaceSnapshot},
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
    assert_eq!(version, 9);
}

#[test]
fn upgrades_v3_without_losing_snippets_and_refuses_a_future_version() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("workspace.sqlite");
    let old = rusqlite::Connection::open(&path).unwrap();
    old.execute_batch(include_str!("../migrations/001_init.sql"))
        .unwrap();
    old.execute_batch(include_str!("../migrations/002_workspace.sql"))
        .unwrap();
    old.execute_batch(include_str!("../migrations/003_productivity.sql"))
        .unwrap();
    old.execute(
        "INSERT INTO productivity VALUES (1, ?1)",
        [r#"{"snippets":[{"id":"s","title":"test","sql":"SELECT 1"}]}"#],
    )
    .unwrap();
    let workspace = Workspace::open(&path).unwrap();
    assert_eq!(
        workspace.productivity().unwrap().snippets[0].sql,
        "SELECT 1"
    );
    assert!(workspace.plans("local", Engine::Sqlite).unwrap().is_empty());
    old.execute_batch("PRAGMA user_version = 10").unwrap();
    assert_eq!(
        Workspace::open(&path).err().unwrap().code,
        "storage_version"
    );
}

fn sample_plan() -> NewPlan {
    NewPlan {
        connection_id: "local".into(),
        connection_label: "Test".into(),
        engine: Engine::Postgres,
        sql: "SELECT 1".into(),
        plan: serde_json::json!({
            "root": {"nodeType": "Result", "children": []},
            "analyzed": false
        }),
    }
}

#[test]
fn upgrades_v4_preserving_saved_plan_and_unsaved_draft() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("workspace.sqlite");
    let database = rusqlite::Connection::open(&path).unwrap();
    for sql in [
        include_str!("../migrations/001_init.sql"),
        include_str!("../migrations/002_workspace.sql"),
        include_str!("../migrations/003_productivity.sql"),
        include_str!("../migrations/004_plans.sql"),
    ] {
        database.execute_batch(sql).unwrap();
    }
    database
        .execute(
            "INSERT INTO plans (connection_id, connection_label, engine, sql, plan, created_at)
        VALUES ('demo', 'Demo', 'postgres', 'SELECT 17', '{}', 100)",
            [],
        )
        .unwrap();
    let snapshot = serde_json::json!({
        "activeId": "draft",
        "tabs": [{ "id": "draft", "title": "Draft", "text": "SELECT '🙂';", "savedText": "",
            "connectionId": "demo", "selection": { "anchorUtf16": 8, "focusUtf16": 10 },
            "eol": "\n", "path": null }],
        "layout": { "explorerWidth": 260, "resultsHeight": 265, "explorerHidden": false, "theme": "dark", "density": "normal" }
    });
    database
        .execute(
            "INSERT INTO workspace VALUES (1, ?1)",
            [snapshot.to_string()],
        )
        .unwrap();
    let workspace = Workspace::open(&path).unwrap();
    let restored = workspace.restore().unwrap().unwrap();
    assert_eq!(restored.tabs[0].text, "SELECT '🙂';");
    assert_eq!(restored.tabs[0].selection.focus_utf16, 10);
    assert_eq!(workspace.plans("demo", Engine::Postgres).unwrap().len(), 1);
    assert_eq!(
        database
            .query_row("PRAGMA user_version", [], |r| r.get::<_, u32>(0))
            .unwrap(),
        9
    );
}

#[test]
fn upgrades_v5_keeping_history_or_leaves_it_untouched() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("workspace.sqlite");
    let database = rusqlite::Connection::open(&path).unwrap();
    for sql in [
        include_str!("../migrations/001_init.sql"),
        include_str!("../migrations/002_workspace.sql"),
        include_str!("../migrations/003_productivity.sql"),
        include_str!("../migrations/004_plans.sql"),
        include_str!("../migrations/005_favorites.sql"),
    ] {
        database.execute_batch(sql).unwrap();
    }
    database
        .execute_batch(
            "INSERT INTO query_history (connection_id, connection_label, sql, started_at)
            VALUES ('demo', 'Demo', 'SELECT 17', 100);
            CREATE TABLE query_templates (id TEXT);",
        )
        .unwrap();
    let count = |sql: &str| {
        database
            .query_row(sql, [], |row| row.get::<_, i64>(0))
            .unwrap()
    };
    // The migration fails after it has created its first table.
    assert!(Workspace::open(&path).is_err());
    assert_eq!(count("PRAGMA user_version"), 5);
    assert_eq!(
        count("SELECT count(*) FROM sqlite_schema WHERE name = 'parameter_presets'"),
        0
    );
    database
        .execute_batch("DROP TABLE query_templates")
        .unwrap();
    let workspace = Workspace::open(&path).unwrap();
    assert_eq!(count("PRAGMA user_version"), 9);
    let page = workspace.history(None, None, "").unwrap();
    assert_eq!(page.items[0].sql, "SELECT 17");
    assert!(page.items[0].status.is_none() && page.items[0].duration_ms.is_none());
}

#[test]
fn saved_plans_round_trip_by_connection_and_engine() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("workspace.sqlite");
    let workspace = Workspace::open(&path).unwrap();
    let first = workspace.save_plan(&sample_plan()).unwrap();
    let mut plan = sample_plan();
    plan.sql = format!("SELECT '{}'", "ắ".repeat(205));
    plan.plan["sessionStatus"] = "idle".into();
    let second = workspace.save_plan(&plan).unwrap();
    workspace
        .save_plan(&NewPlan {
            engine: Engine::Sqlite,
            ..sample_plan()
        })
        .unwrap();
    workspace
        .save_plan(&NewPlan {
            connection_id: "other".into(),
            ..sample_plan()
        })
        .unwrap();
    drop(workspace);

    let reopened = Workspace::open(&path).unwrap();
    let summaries = reopened.plans("local", Engine::Postgres).unwrap();
    assert_eq!(
        summaries.iter().map(|entry| entry.id).collect::<Vec<_>>(),
        [second, first]
    );
    assert_eq!(
        summaries[0].sql,
        plan.sql.chars().take(200).collect::<String>()
    );
    assert_eq!(summaries[0].connection_label, "Test");
    assert!(summaries[0].created_at >= 1_000_000_000_000);
    let loaded = reopened.plan(second).unwrap();
    assert_eq!(loaded.id, second);
    assert_eq!(loaded.sql, plan.sql);
    assert_eq!(loaded.plan, sample_plan().plan);
    assert_eq!(loaded.created_at, summaries[0].created_at);
    reopened.delete_plan(second).unwrap();
    assert!(reopened.plan(second).is_err());
    assert_eq!(reopened.plans("local", Engine::Postgres).unwrap().len(), 1);
    assert_eq!(reopened.plan(first).unwrap().sql, "SELECT 1");
}

#[test]
fn deleted_plan_handles_never_refer_to_another_connection() {
    let directory = tempfile::tempdir().unwrap();
    let workspace = Workspace::open(&directory.path().join("workspace.sqlite")).unwrap();
    let mut plan = sample_plan();
    let deleted = workspace.save_plan(&plan).unwrap();
    workspace.delete_plan(deleted).unwrap();
    plan.connection_id = "another".into();
    let fresh = workspace.save_plan(&plan).unwrap();
    assert_ne!(fresh, deleted);
    assert!(workspace.plan(deleted).is_err());
}

#[test]
fn saved_plans_have_limits() {
    let directory = tempfile::tempdir().unwrap();
    let workspace = Workspace::open(&directory.path().join("workspace.sqlite")).unwrap();
    let mut large = sample_plan();
    large.plan["root"]["nodeType"] = "x".repeat(1024 * 1024).into();
    assert_eq!(workspace.save_plan(&large).unwrap_err().code, "plan_size");
    let mut long = sample_plan();
    long.sql = "x".repeat(1024 * 1024);
    assert_eq!(workspace.save_plan(&long).unwrap_err().code, "plan_size");
    let mut sensitive = sample_plan();
    sensitive.sql = "CREATE USER u IDENTIFIED BY 'x'".into();
    assert_eq!(
        workspace.save_plan(&sensitive).unwrap_err().code,
        "plan_password"
    );
    sensitive.sql = "SELECT * FROM t".into();
    sensitive.plan["root"]["nodeType"] = "Filter: (password = 'x')".into();
    assert_eq!(
        workspace.save_plan(&sensitive).unwrap_err().code,
        "plan_password"
    );
    let plan = sample_plan();
    let first = workspace.save_plan(&plan).unwrap();
    for _ in 1..100 {
        workspace.save_plan(&plan).unwrap();
    }
    let other = NewPlan {
        connection_id: "other".into(),
        ..sample_plan()
    };
    assert_eq!(workspace.save_plan(&other).unwrap_err().code, "plan_limit");
    let saved = workspace.plans("local", Engine::Postgres).unwrap();
    assert_eq!(saved.len(), 100);
    assert_eq!(saved.last().unwrap().id, first);
    workspace.delete_plan(first).unwrap();
    workspace.save_plan(&other).unwrap();
}

#[test]
fn restores_unsaved_tabs_and_layout_without_restoring_session() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("workspace.sqlite");
    let snapshot = WorkspaceSnapshot {
        hidden_drafts: false,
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
            read_only: true,
            table: None,
            reference_filters: None,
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
fn restores_the_filter_of_a_tab_opened_from_a_foreign_key() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("workspace.sqlite");
    let saved = serde_json::json!({
        "activeId": "customers",
        "tabs": [{
            "id": "customers", "title": "customers", "text": "", "savedText": "", "connectionId": "profile",
            "selection": { "anchorUtf16": 0, "focusUtf16": 0 }, "eol": "\n", "path": null, "preview": false,
            "table": { "connectionId": "profile", "database": "shop", "schema": "public", "name": "customers", "kind": "table" },
            "referenceFilters": [{ "column": "id", "value": "007" }]
        }],
        "layout": { "explorerWidth": 310, "resultsHeight": 355, "explorerHidden": false, "theme": "light", "density": "compact" }
    });
    let snapshot: WorkspaceSnapshot = serde_json::from_value(saved.clone()).unwrap();
    Workspace::open(&path).unwrap().save(&snapshot).unwrap();
    let restored = Workspace::open(&path).unwrap().restore().unwrap().unwrap();
    assert_eq!(
        serde_json::to_value(restored).unwrap()["tabs"][0]["referenceFilters"],
        saved["tabs"][0]["referenceFilters"]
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

fn all_items(workspace: &Workspace) -> Vec<String> {
    let (mut items, mut cursor) = (Vec::new(), None);
    loop {
        let page = workspace.history(None, cursor, "").unwrap();
        items.extend(page.items.into_iter().map(|item| item.sql));
        cursor = page.next_cursor;
        if cursor.is_none() {
            return items;
        }
    }
}

#[test]
fn history_skips_statements_that_contain_a_password() {
    let directory = tempfile::tempdir().unwrap();
    let workspace = Workspace::open(&directory.path().join("workspace.sqlite")).unwrap();
    let (mut profile, _) = profile_from_url("postgres://test@localhost/postgres").unwrap();
    profile.save_history = true;
    for sql in [
        "ALTER ROLE app PASSWORD 'x'",
        "create user a identified by 'x'",
        "CREATE USER a IDENTIFIED WITH caching_sha2_password BY 'x'",
        "SELECT dblink('host=h password=x')",
        "CHANGE REPLICATION SOURCE TO SOURCE_PASSWORD='x'",
        "change master to master_password='x'",
    ] {
        workspace.record(&profile, sql).unwrap();
    }
    workspace
        .record(&profile, "SELECT password_hash FROM users")
        .unwrap();
    assert_eq!(all_items(&workspace), ["SELECT password_hash FROM users"]);
}

#[test]
fn history_keeps_the_newest_statements() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("workspace.sqlite");
    let workspace = Workspace::open(&path).unwrap();
    let (mut profile, _) = profile_from_url("postgres://test@localhost/postgres").unwrap();
    profile.save_history = true;
    // Seeded in one transaction: 5,000 separate commits take many seconds.
    rusqlite::Connection::open(&path)
        .unwrap()
        .execute_batch(
            "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 5000)
            INSERT INTO query_history (connection_id, connection_label, sql, started_at)
            SELECT 'seed', 'seed', 'SELECT ' || i, i FROM n",
        )
        .unwrap();
    for n in 5_001..=5_003 {
        workspace.record(&profile, &format!("SELECT {n}")).unwrap();
    }
    let items = all_items(&workspace);
    assert_eq!(items.len(), 5_000);
    assert_eq!(items[0], "SELECT 5003");
    assert_eq!(items[4_999], "SELECT 4");
}
