use rowquill::{
    catalog::{ObjectKind, ObjectRef},
    debugger::{Action, Controls, DebugEnd, Event, RunRequest, inspect, run},
    postgres::connection::{ConnectCredentials, connect, profile_from_url},
};
use std::time::Duration;
use tokio::{
    sync::{mpsc, watch},
    time::timeout,
};

async fn paused(
    events: &mut mpsc::UnboundedReceiver<Event>,
) -> (u32, Vec<(String, Option<String>)>) {
    timeout(Duration::from_secs(15), async {
        loop {
            if let Event::Paused {
                line, variables, ..
            } = events.recv().await.expect("debugger event")
            {
                return (
                    line,
                    variables.into_iter().map(|v| (v.name, v.value)).collect(),
                );
            }
        }
    })
    .await
    .expect("a breakpoint is reached")
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL server with plugin_debugger preloaded"]
async fn owner_can_step_read_variables_continue_and_stop_in_a_rolled_back_session() {
    let url = std::env::var("ROWQUILL_DEBUGGER_PG_URL").unwrap();
    let (root, password) = profile_from_url(&url).unwrap();
    let password = password.as_deref().map(String::as_str);
    let observer = connect(&root, password).await.unwrap();
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    let schema = format!("rq_dbg_{suffix}");
    let owner = format!("rq_own_{suffix}");
    let guest = format!("rq_guest_{suffix}");
    observer
        .client
        .batch_execute(&format!(
            r#"
        CREATE ROLE {owner} LOGIN;
        CREATE ROLE {guest} LOGIN;
        CREATE SCHEMA {schema} AUTHORIZATION {owner};
        GRANT USAGE ON SCHEMA {schema} TO {guest};
        SET ROLE {owner};
        CREATE TABLE {schema}.effects(v integer);
        CREATE PROCEDURE {schema}."Add value"(n integer) LANGUAGE plpgsql AS $body$
DECLARE total integer := 0;
BEGIN
  total := n + 1;
  INSERT INTO {schema}.effects VALUES (total);
  total := total + 2;
END;
$body$;
        RESET ROLE;
        GRANT EXECUTE ON PROCEDURE {schema}."Add value"(integer) TO {guest};
    "#
        ))
        .await
        .unwrap();
    let mut profile = root.clone();
    profile.user = owner.clone();
    let object = ObjectRef {
        connection_id: profile.id.clone(),
        database: profile.database.clone(),
        schema: Some(schema.clone()),
        kind: ObjectKind::Function,
        name: "Add value".into(),
        relation: None,
        data_type: Some("IN n integer".into()),
    };
    let credentials = ConnectCredentials::default();
    let prepared = inspect(&profile, credentials, &object).await.unwrap();
    assert!(
        prepared
            .preview
            .call_sql
            .starts_with(&format!("CALL \"{schema}\".\"Add value\""))
    );
    assert_eq!(prepared.preview.arguments[0].name, "n");
    assert_eq!(
        prepared.preview.source.lines().nth(4).unwrap().trim_start(),
        format!("INSERT INTO {schema}.effects VALUES (total);")
    );
    let request = || RunRequest {
        arguments: vec![Some("7".into())],
        breakpoints: vec![5],
    };
    for should_stop in [false, true] {
        let (tx, rx) = mpsc::channel(4);
        let (stop, cancelled) = watch::channel(false);
        let (events, mut updates) = mpsc::unbounded_channel();
        let execution = async {
            let end = run(
                &profile,
                credentials,
                &prepared,
                request(),
                Controls {
                    commands: rx,
                    cancelled,
                },
                |event| {
                    let _ = events.send(event);
                },
            )
            .await
            .expect("debug session ends cleanly");
            drop(events);
            end
        };
        let (end, ()) = tokio::join!(execution, async {
            let (line, _) = paused(&mut updates).await;
            assert_eq!(line, 4);
            if should_stop {
                stop.send(true).unwrap();
                return;
            }
            tx.send(Action::Continue).await.unwrap();
            let (line, variables) = paused(&mut updates).await;
            assert_eq!(line, 5);
            assert!(
                variables.contains(&("total".into(), Some("8".into()))),
                "{variables:?}"
            );
            tx.send(Action::StepOver).await.unwrap();
            assert_eq!(paused(&mut updates).await.0, 6);
            tx.send(Action::Continue).await.unwrap();
        });
        assert_eq!(
            end,
            if should_stop {
                DebugEnd::Stopped
            } else {
                DebugEnd::Finished
            }
        );
        let count: i64 = observer
            .client
            .query_one(&format!("SELECT count(*) FROM {schema}.effects"), &[])
            .await
            .unwrap()
            .get(0);
        assert_eq!(count, 0, "fixture execution must roll back");
        let leaked = observer.client.query_one("SELECT count(*) FROM pg_stat_activity WHERE usename=$1 AND application_name LIKE 'Rowquill debug%'", &[&owner]).await.unwrap().get::<_, i64>(0);
        assert_eq!(leaked, 0, "owned debugger sessions must close");
    }
    profile.user = guest.clone();
    assert_eq!(
        inspect(&profile, credentials, &object)
            .await
            .err()
            .unwrap()
            .code,
        "debug_permission"
    );
    observer
        .client
        .batch_execute(&format!(
            "DROP SCHEMA {schema} CASCADE; DROP ROLE {guest}; DROP ROLE {owner};"
        ))
        .await
        .unwrap();
}
