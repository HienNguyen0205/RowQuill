use rowquill::{
    git_workspace::{DiffLayer, GitWorkspace},
    monitor,
    postgres::connection::{ConnectCredentials, connect, profile_from_url},
};
use std::{path::Path, process::Command, time::Duration};

fn git(dir: &Path, args: &[&str]) {
    let result = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=RowQuill fixture",
            "-c",
            "user.email=fixture@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.autocrlf=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
}

#[test]
fn git_workspace_previews_both_layers_and_uses_literal_paths() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path();
    git(path, &["init", "-b", "main"]);
    std::fs::write(path.join("report[1].sql"), "SELECT 'head';\n").unwrap();
    std::fs::write(path.join("report1.sql"), "SELECT 'other';\n").unwrap();
    git(path, &["add", "--", "."]);
    git(path, &["commit", "-m", "fixture"]);
    std::fs::write(path.join("report[1].sql"), "SELECT 'index';\n").unwrap();
    git(path, &["add", "--", "report[1].sql"]);
    std::fs::write(path.join("report[1].sql"), "SELECT 'worktree';\n").unwrap();
    std::fs::write(path.join("scratch.sql"), "SELECT 'new';\n").unwrap();
    std::fs::write(path.join("notes.txt"), "notes").unwrap();
    let workspace = GitWorkspace::discover(path).unwrap();
    let snapshot = workspace.snapshot().unwrap();
    assert_eq!(snapshot.branch, "main");
    assert_eq!(
        snapshot
            .files
            .iter()
            .map(|file| file.path.as_str())
            .collect::<Vec<_>>(),
        ["report[1].sql", "scratch.sql"]
    );
    assert!(
        workspace
            .diff("report[1].sql", DiffLayer::Staged)
            .unwrap()
            .text
            .contains("+SELECT 'index';")
    );
    assert!(
        workspace
            .diff("report[1].sql", DiffLayer::Working)
            .unwrap()
            .text
            .contains("+SELECT 'worktree';")
    );
    assert!(
        workspace
            .diff("scratch.sql", DiffLayer::Working)
            .unwrap()
            .text
            .contains("+SELECT 'new';")
    );
    assert!(workspace.open_sql("../private.sql").is_err());
    assert!(
        workspace
            .diff("../private.sql", DiffLayer::Working)
            .is_err()
    );
}

#[test]
fn git_workspace_reports_an_unborn_branch_and_bounds_patch_output() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path();
    git(path, &["init", "-b", "drafts"]);
    std::fs::write(
        path.join("bulk.sql"),
        "SELECT 'a long fixture row';\n".repeat(16_000),
    )
    .unwrap();
    let workspace = GitWorkspace::discover(path).unwrap();
    assert_eq!(workspace.snapshot().unwrap().branch, "drafts");
    assert!(
        workspace
            .diff("bulk.sql", DiffLayer::Working)
            .unwrap()
            .truncated
    );
    git(path, &["add", "--", "bulk.sql"]);
    assert!(
        workspace
            .diff("bulk.sql", DiffLayer::Staged)
            .unwrap()
            .truncated
    );
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL server"]
async fn postgres_activity_links_a_waiter_to_its_blocker() {
    let url = std::env::var("ROWQUILL_TEST_PG_URL").expect("disposable PostgreSQL");
    let (profile, password) = profile_from_url(&url).unwrap();
    let password = password.as_deref().map(String::as_str);
    let blocker = connect(&profile, password).await.unwrap();
    let waiter = connect(&profile, password).await.unwrap();
    let blocker_id: i32 = blocker
        .client
        .query_one("SELECT pg_backend_pid()", &[])
        .await
        .unwrap()
        .get(0);
    let waiter_id: i32 = waiter
        .client
        .query_one("SELECT pg_backend_pid()", &[])
        .await
        .unwrap()
        .get(0);
    let lock = uuid::Uuid::new_v4().as_u128() as i64;
    blocker
        .client
        .query_one("SELECT pg_advisory_lock($1)", &[&lock])
        .await
        .unwrap();
    let waiting = tokio::spawn(async move {
        waiter
            .client
            .batch_execute("SET statement_timeout = '15s'")
            .await
            .unwrap();
        waiter
            .client
            .query_one("SELECT pg_advisory_lock($1)", &[&lock])
            .await
            .unwrap();
    });
    let credentials = ConnectCredentials {
        database: password,
        ..Default::default()
    };
    let sample = tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let report = monitor::inspect(&profile, credentials).await.unwrap();
            if let Some(row) = report.sessions.into_iter().find(|row| {
                row.id == waiter_id.to_string() && row.blockers.contains(&blocker_id.to_string())
            }) {
                break row;
            }
            tokio::time::sleep(Duration::from_millis(80)).await;
        }
    })
    .await;
    blocker
        .client
        .query_one("SELECT pg_advisory_unlock($1)", &[&lock])
        .await
        .unwrap();
    waiting.await.unwrap();
    assert_eq!(sample.unwrap().wait_type.as_deref(), Some("Lock"));
}
