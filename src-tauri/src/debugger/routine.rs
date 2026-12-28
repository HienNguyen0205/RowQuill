use crate::{
    catalog::{ObjectKind, ObjectRef},
    driver::identifier,
    error::AppError,
    profiles::{ConnectionProfile, Engine},
};
use serde::Serialize;
use tokio_postgres::Client;

use super::{issue, server_error};

const MAX_SOURCE_BYTES: usize = 128 * 1024;
const MAX_SOURCE_LINES: usize = 2_500;
const MAX_ARGUMENTS: usize = 32;
const ADAPTER_FUNCTIONS: &[&str] = &[
    "pldbg_oid_debug",
    "pldbg_attach_to_port",
    "pldbg_wait_for_breakpoint",
    "pldbg_continue",
    "pldbg_step_over",
    "pldbg_get_source",
    "pldbg_get_variables",
    "pldbg_set_breakpoint",
    "pldbg_drop_breakpoint",
    "pldbg_abort_target",
];

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Argument {
    pub name: String,
    pub data_type: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoutinePreview {
    pub signature: String,
    pub source: String,
    pub arguments: Vec<Argument>,
    pub call_sql: String,
}

#[derive(PartialEq, Eq)]
pub struct PreparedRoutine {
    pub preview: RoutinePreview,
    pub(super) object: ObjectRef,
    pub(super) oid: u32,
    pub(super) revision: String,
    pub(super) adapter: String,
}

fn api_error() -> AppError {
    issue(
        "debug_extension",
        "Ask the database administrator to preload plugin_debugger and install pldbgapi 1.1 or 1.2.",
    )
}

async fn adapter(client: &Client) -> Result<String, AppError> {
    let matches = client
        .query(
            r#"
        SELECT n.nspname::text, e.extversion, p.proname::text,
          pg_catalog.has_schema_privilege(n.oid, 'USAGE')
            AND pg_catalog.has_function_privilege(p.oid, 'EXECUTE')
        FROM pg_catalog.pg_extension e
        JOIN pg_catalog.pg_namespace n ON n.oid = e.extnamespace
        JOIN pg_catalog.pg_depend d ON d.refobjid = e.oid
          AND d.refclassid = 'pg_catalog.pg_extension'::pg_catalog.regclass
          AND d.classid = 'pg_catalog.pg_proc'::pg_catalog.regclass AND d.deptype = 'e'
        JOIN pg_catalog.pg_proc p ON p.oid = d.objid AND p.pronamespace = n.oid
        WHERE e.extname = 'pldbgapi' AND p.proname::text = ANY($1)
    "#,
            &[&ADAPTER_FUNCTIONS],
        )
        .await
        .map_err(server_error)?;
    let first = matches.first().ok_or_else(api_error)?;
    if !matches!(first.get::<_, &str>(1), "1.1" | "1.2")
        || !ADAPTER_FUNCTIONS
            .iter()
            .all(|name| matches.iter().any(|row| row.get::<_, &str>(2) == *name))
    {
        return Err(api_error());
    }
    if matches.iter().any(|row| !row.get::<_, bool>(3)) {
        return Err(issue(
            "debug_permission",
            "This role cannot use the installed PostgreSQL debugger API.",
        ));
    }
    // A library loaded only in this backend cannot coordinate the two debugger connections.
    let preload = client
        .query_opt(
            "SELECT setting FROM pg_catalog.pg_settings WHERE name = 'shared_preload_libraries'",
            &[],
        )
        .await
        .map_err(server_error)?
        .and_then(|row| row.get::<_, Option<String>>(0));
    if preload.is_some_and(|preload| {
        !preload.split(',').any(|item| {
            let library = item.trim().trim_matches('"');
            library.rsplit(['/', '\\']).next().is_some_and(|base| {
                matches!(
                    base,
                    "plugin_debugger" | "plugin_debugger.so" | "plugin_debugger.dll"
                )
            })
        })
    }) {
        return Err(api_error());
    }
    Ok(identifier(Engine::Postgres, first.get(0)))
}

pub(super) fn validate_ref(
    profile: &ConnectionProfile,
    object: &ObjectRef,
) -> Result<(), AppError> {
    if profile.engine != Engine::Postgres
        || object.kind != ObjectKind::Function
        || profile.id != object.connection_id
        || profile.database != object.database
    {
        return Err(issue(
            "debug_routine",
            "Choose a PL/pgSQL routine on this PostgreSQL connection.",
        ));
    }
    Ok(())
}

pub(super) async fn inspect(
    client: &Client,
    object: &ObjectRef,
) -> Result<PreparedRoutine, AppError> {
    let schema = object
        .schema
        .as_deref()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| {
            issue(
                "debug_routine",
                "Choose a PL/pgSQL routine from the database explorer.",
            )
        })?;
    let identity = object.data_type.as_deref().unwrap_or_default();
    let row = client.query_opt(r#"
        SELECT p.oid, p.prokind = 'p', p.proretset, p.provariadic <> 0,
          p.xmin::text, CASE WHEN pg_catalog.octet_length(p.prosrc) <= $4 THEN p.prosrc ELSE NULL END,
          pg_catalog.has_schema_privilege(n.oid, 'USAGE')
            AND pg_catalog.has_function_privilege(p.oid, 'EXECUTE')
            AND (p.proowner = r.oid OR r.rolsuper), p.prosecdef
        FROM pg_catalog.pg_proc p
        JOIN pg_catalog.pg_namespace n ON n.oid = p.pronamespace
        JOIN pg_catalog.pg_language l ON l.oid = p.prolang
        JOIN pg_catalog.pg_roles r ON r.rolname = CURRENT_USER
        WHERE n.nspname = $1 AND p.proname = $2 AND pg_catalog.pg_get_function_identity_arguments(p.oid) = $3
          AND l.lanname = 'plpgsql' AND p.prokind IN ('f', 'p')
    "#, &[&schema, &object.name, &identity, &(MAX_SOURCE_BYTES as i32)]).await.map_err(server_error)?
        .ok_or_else(|| issue("debug_routine", "This routine is not an available PL/pgSQL function or procedure."))?;
    if !row.get::<_, bool>(6) {
        return Err(issue(
            "debug_permission",
            "Use the routine owner with EXECUTE and schema USAGE, or a PostgreSQL administrator.",
        ));
    }
    // A change to an effective role inside the debugger can make the proxy unable to attach.
    if row.get::<_, bool>(2) || row.get::<_, bool>(3) || row.get::<_, bool>(7) {
        return Err(issue(
            "debug_signature",
            "Debugging supports security-invoker routines with ordinary arguments and a non-set result.",
        ));
    }
    let oid: u32 = row.get(0);
    let is_procedure: bool = row.get(1);
    let source: String = row
        .get::<_, Option<String>>(5)
        .filter(|source| source.lines().count() <= MAX_SOURCE_LINES)
        .ok_or_else(|| {
            issue(
                "debug_source_size",
                "This routine source is too large for the debugger preview.",
            )
        })?;
    let records = client.query(r#"
        SELECT COALESCE(NULLIF(p.proargnames[a.position::int], ''), '$' || a.position::text),
          pg_catalog.format_type(t.oid, NULL), tn.nspname::text, t.typname::text, t.typtype = 'p',
          COALESCE(p.proargmodes[a.position::int]::text, 'i')
        FROM pg_catalog.pg_proc p
        CROSS JOIN LATERAL pg_catalog.unnest(COALESCE(p.proallargtypes, p.proargtypes::pg_catalog.oid[]))
          WITH ORDINALITY AS a(type_id, position)
        JOIN pg_catalog.pg_type t ON t.oid = a.type_id
        JOIN pg_catalog.pg_namespace tn ON tn.oid = t.typnamespace
        WHERE p.oid = $1 ORDER BY a.position LIMIT 33
    "#, &[&oid]).await.map_err(server_error)?;
    if records.len() > MAX_ARGUMENTS || records.iter().any(|row| row.get::<_, bool>(4)) {
        return Err(issue(
            "debug_signature",
            "Choose a routine with at most 32 concrete argument types.",
        ));
    }
    let mut arguments = Vec::new();
    let mut call_arguments = Vec::new();
    for row in records {
        let mode: &str = row.get(5);
        let type_name = qualified(row.get(2), row.get(3));
        match mode {
            "i" | "b" => {
                arguments.push(Argument {
                    name: row.get(0),
                    data_type: row.get(1),
                });
                call_arguments.push(format!(
                    "${}::pg_catalog.text::{type_name}",
                    arguments.len()
                ));
            }
            "o" if is_procedure => call_arguments.push(format!("NULL::{type_name}")),
            "o" | "t" => {}
            _ => {
                return Err(issue(
                    "debug_signature",
                    "This argument mode is not supported by the debugger.",
                ));
            }
        }
    }
    let name = qualified(schema, &object.name);
    let verb = if is_procedure { "CALL" } else { "SELECT" };
    let call_sql = format!("{verb} {name}({})", call_arguments.join(", "));
    Ok(PreparedRoutine {
        preview: RoutinePreview {
            signature: format!("{name}({identity})"),
            call_sql,
            source,
            arguments,
        },
        object: object.clone(),
        oid,
        revision: row.get(4),
        adapter: adapter(client).await?,
    })
}

fn qualified(schema: &str, name: &str) -> String {
    format!(
        "{}.{}",
        identifier(Engine::Postgres, schema),
        identifier(Engine::Postgres, name)
    )
}
