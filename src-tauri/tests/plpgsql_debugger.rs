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
    let api_schema: String = observer
        .client
        .query_one(
            "SELECT pg_catalog.quote_ident(n.nspname) FROM pg_catalog.pg_extension e
         JOIN pg_catalog.pg_namespace n ON n.oid=e.extnamespace WHERE e.extname='pldbgapi'",
            &[],
        )
        .await
        .unwrap()
        .get(0);
    observer
        .client
        .batch_execute(&format!(
            r#"
        CREATE ROLE {owner} LOGIN;
        CREATE ROLE {guest} LOGIN;
        CREATE SCHEMA {schema} AUTHORIZATION {owner};
        GRANT USAGE ON SCHEMA {schema} TO {guest};
        GRANT USAGE ON SCHEMA {api_schema} TO {owner};
        GRANT EXECUTE ON ALL FUNCTIONS IN SCHEMA {api_schema} TO {owner};
        SET ROLE {owner};
        CREATE TABLE {schema}.effects(v integer);
        CREATE PROCEDURE {schema}."Add value"(n integer) LANGUAGE plpgsql AS $body$
DECLARE total integer := 0;
BEGIN
  total := n + 1;
  INSERT INTO {schema}.effects VALUES (total);
  total := total + 2;
  IF n < 0 THEN
    PERFORM pg_catalog.pg_sleep(30);
  END IF;
END;
$body$;
        CREATE FUNCTION {schema}."Add value"(n text) RETURNS text LANGUAGE plpgsql AS $body$
DECLARE result text;
BEGIN
  result := COALESCE(n, 'received null');
  RETURN result;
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
    #[derive(PartialEq, Eq)]
    enum Scenario {
        Finish,
        StopPaused,
        StopRunning,
        #[cfg(not(windows))]
        LoseController,
    }
    for scenario in [
        Scenario::Finish,
        Scenario::StopPaused,
        Scenario::StopRunning,
        // The Windows distribution's debugger can get stuck in its socket error handler.
        #[cfg(not(windows))]
        Scenario::LoseController,
    ] {
        let stop_running = scenario == Scenario::StopRunning;
        let request = RunRequest {
            arguments: vec![Some(if stop_running { "-1" } else { "7" }.into())],
            breakpoints: if stop_running { vec![] } else { vec![5] },
        };
        let (tx, rx) = mpsc::channel(4);
        let (stop, cancelled) = watch::channel(false);
        let (events, mut updates) = mpsc::unbounded_channel();
        let execution = async {
            let end = run(
                &profile,
                credentials,
                &prepared,
                request,
                Controls {
                    commands: rx,
                    cancelled,
                },
                |event| {
                    let _ = events.send(event);
                },
            )
            .await;
            drop(events);
            end
        };
        let (end, ()) = tokio::join!(execution, async {
            let (line, _) = paused(&mut updates).await;
            assert_eq!(line, 4);
            if scenario == Scenario::StopPaused {
                stop.send(true).unwrap();
                return;
            }
            #[cfg(not(windows))]
            if scenario == Scenario::LoseController {
                let closed = observer.client.query_one(
                    "SELECT pg_catalog.pg_terminate_backend(pid, 1000) FROM pg_catalog.pg_stat_activity
                     WHERE usename=$1 AND application_name='RowQuill debug controller'",
                    &[&owner],
                ).await.unwrap().get::<_, bool>(0);
                assert!(closed, "fixture controller disconnected");
                return;
            }
            tx.send(Action::Continue).await.unwrap();
            if stop_running {
                timeout(Duration::from_secs(5), async {
                    loop {
                        let sleeping = observer.client.query_one(
                            "SELECT EXISTS (SELECT FROM pg_catalog.pg_stat_activity
                             WHERE usename=$1 AND application_name LIKE 'RowQuill debug target %' AND wait_event = 'PgSleep')",
                            &[&owner],
                        ).await.unwrap().get::<_, bool>(0);
                        if sleeping {
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(25)).await;
                    }
                }).await.expect("target entered the long-running statement");
                stop.send(true).unwrap();
                return;
            }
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
        match scenario {
            Scenario::Finish => assert_eq!(end.unwrap(), DebugEnd::Finished),
            Scenario::StopPaused | Scenario::StopRunning => {
                assert_eq!(end.unwrap(), DebugEnd::Stopped);
            }
            #[cfg(not(windows))]
            Scenario::LoseController => assert_eq!(end.unwrap_err().code, "debug_connection"),
        }
        let count: i64 = observer
            .client
            .query_one(&format!("SELECT count(*) FROM {schema}.effects"), &[])
            .await
            .unwrap()
            .get(0);
        assert_eq!(count, 0, "fixture execution must roll back");
        timeout(Duration::from_secs(3), async {
            loop {
                let leaked = observer.client.query_one("SELECT count(*) FROM pg_stat_activity WHERE usename=$1 AND application_name LIKE 'RowQuill debug%'", &[&owner]).await.unwrap().get::<_, i64>(0);
                if leaked == 0 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        }).await.expect("owned debugger sessions must close");
    }
    let function = inspect(
        &profile,
        credentials,
        &ObjectRef {
            data_type: Some("n text".into()),
            ..object.clone()
        },
    )
    .await
    .unwrap();
    assert!(function.preview.call_sql.starts_with("SELECT "));
    let (tx, rx) = mpsc::channel(1);
    let (_stop, cancelled) = watch::channel(false);
    let (events, mut updates) = mpsc::unbounded_channel();
    let (end, ()) = tokio::join!(
        run(
            &profile,
            credentials,
            &function,
            RunRequest {
                arguments: vec![None],
                breakpoints: vec![5],
            },
            Controls {
                commands: rx,
                cancelled,
            },
            move |event| {
                let _ = events.send(event);
            },
        ),
        async {
            assert_eq!(paused(&mut updates).await.0, 4);
            tx.send(Action::Continue).await.unwrap();
            let (line, variables) = paused(&mut updates).await;
            assert_eq!(line, 5);
            assert!(variables.contains(&("result".into(), Some("received null".into()))));
            tx.send(Action::Continue).await.unwrap();
        }
    );
    assert_eq!(end.unwrap(), DebugEnd::Finished);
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
            "DROP SCHEMA {schema} CASCADE; DROP OWNED BY {owner}; DROP ROLE {guest}; DROP ROLE {owner};"
        ))
        .await
        .unwrap();
}

#[tokio::test]
#[ignore = "requires a disposable PostgreSQL server with plugin_debugger preloaded"]
async fn a_routine_error_ends_the_session_and_keeps_its_message() {
    let (profile, password) =
        profile_from_url(&std::env::var("ROWQUILL_DEBUGGER_PG_URL").unwrap()).unwrap();
    let password = password.as_deref().map(String::as_str);
    let credentials = ConnectCredentials {
        database: password,
        ..Default::default()
    };
    let observer = connect(&profile, password).await.unwrap();
    let schema = format!("rq_dbg_error_{}", uuid::Uuid::new_v4().simple());
    observer
        .client
        .batch_execute(&format!(
            r#"
        CREATE SCHEMA {schema};
        CREATE FUNCTION {schema}.fails(n integer) RETURNS integer LANGUAGE plpgsql AS $body$
BEGIN
  n := n + 1;
  RAISE EXCEPTION 'order % is locked', n USING ERRCODE = '55000';
END;
$body$;
    "#
        ))
        .await
        .unwrap();
    let object = ObjectRef {
        connection_id: profile.id.clone(),
        database: profile.database.clone(),
        schema: Some(schema.clone()),
        kind: ObjectKind::Function,
        name: "fails".into(),
        relation: None,
        data_type: Some("n integer".into()),
    };
    let prepared = inspect(&profile, credentials, &object).await.unwrap();
    for step in [false, true] {
        let (tx, commands) = mpsc::channel(4);
        let (_stop, cancelled) = watch::channel(false);
        let (events, mut updates) = mpsc::unbounded_channel();
        let (end, ()) = tokio::join!(
            run(
                &profile,
                credentials,
                &prepared,
                RunRequest {
                    arguments: vec![Some("7".into())],
                    breakpoints: vec![]
                },
                Controls {
                    commands,
                    cancelled
                },
                move |event| {
                    let _ = events.send(event);
                }
            ),
            async {
                paused(&mut updates).await;
                if step {
                    tx.send(Action::StepOver).await.unwrap();
                    paused(&mut updates).await;
                    tx.send(Action::StepOver).await.unwrap();
                } else {
                    tx.send(Action::Continue).await.unwrap();
                }
                while updates.recv().await.is_some() {}
            }
        );
        let error = end.unwrap_err();
        assert_eq!(error.code, "debug_failed");
        assert_eq!(error.message, "order 8 is locked");
        assert!(error.details.unwrap().contains("55000"));
        timeout(Duration::from_secs(3), async {
            loop {
                let leaked: bool = observer.client.query_one("SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE usename=$1 AND application_name LIKE 'RowQuill debug%')", &[&profile.user]).await.unwrap().get(0);
                if !leaked { break; }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        }).await.expect("debugger connections closed");
    }
    observer
        .client
        .batch_execute(&format!("DROP SCHEMA {schema} CASCADE"))
        .await
        .unwrap();
}
