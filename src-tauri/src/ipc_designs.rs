use crate::{
    catalog::{ObjectKind, ObjectRef},
    error::AppError,
    ipc::credentials,
    profiles::{ConnectionProfile, Engine, Profiles},
    query_builder::{self, SelectModel, SqlDraft},
    schema_tools,
    storage::sqlite_error,
    targets::TargetIdentity,
    workspace::Workspace,
    write_policy::Safety,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{collections::BTreeMap, fmt::Write as _, io::Write as _, sync::Arc};
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

const MAX_RELATIONS: usize = 200;
const MAX_POSITION: i32 = 20_000;
const PIXEL_LIMIT: u32 = 16_000_000;
const MAX_JSON_BYTES: usize = 1024 * 1024;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DiagramPosition {
    x: i32,
    y: i32,
    #[serde(default)]
    collapsed: bool,
}

type DiagramLayout = BTreeMap<String, DiagramPosition>;

fn invalid() -> AppError {
    AppError::new(
        "schema_design",
        "Choose a valid design for this schema.",
        false,
    )
}

fn validate_scope(scope: &ObjectRef, profile: &ConnectionProfile) -> Result<(), AppError> {
    if scope.kind != ObjectKind::Schema
        || scope.connection_id != profile.id
        || scope.database != profile.database
        || scope.schema.as_deref() != Some(scope.name.as_str())
        || scope.relation.is_some()
        || scope.data_type.is_some()
        || scope.name.is_empty()
        || scope.name.len() > 1024
        || scope.name.contains('\0')
        || (profile.engine == Engine::Mysql && scope.name != profile.database)
        || (profile.engine == Engine::Sqlite && scope.name != "main")
    {
        return Err(invalid());
    }
    Ok(())
}

fn target_key(profile: &ConnectionProfile, safety: &Safety) -> Result<String, AppError> {
    if profile.engine != Engine::Sqlite
        && let Err(error) = safety.verified_refresh_target(profile)
        && error.code != "refresh_target_unverified"
    {
        return Err(error);
    }
    // The key leaves out the physical identifier, which is unknown until the first verification.
    serde_json::to_string(&TargetIdentity::for_profile(profile, None)).map_err(|_| invalid())
}

fn access<T: Serialize + DeserializeOwned>(
    db: &Connection,
    scope: &ObjectRef,
    target: &str,
    change: Option<T>,
    read: &str,
    write: &str,
) -> Result<Option<T>, AppError> {
    if let Some(change) = change {
        let json = serde_json::to_string(&change).map_err(|_| invalid())?;
        if json.len() > MAX_JSON_BYTES {
            return Err(invalid());
        }
        db.execute(
            write,
            params![scope.connection_id, target, scope.name, json],
        )
        .map_err(sqlite_error)?;
        return Ok(Some(change));
    }
    db.query_row(
        read,
        params![scope.connection_id, target, scope.name],
        |row| row.get::<_, String>(0),
    )
    .optional()
    .map_err(sqlite_error)?
    .map(|json| serde_json::from_str(&json).map_err(|_| invalid()))
    .transpose()
}

#[tauri::command]
pub(crate) fn access_diagram_layout(
    profiles: State<'_, Arc<Profiles>>,
    workspace: State<'_, Workspace>,
    safety: State<'_, Safety>,
    scope: ObjectRef,
    change: Option<DiagramLayout>,
) -> Result<DiagramLayout, AppError> {
    let profile = profiles.get(&scope.connection_id)?;
    validate_scope(&scope, &profile)?;
    profiles.with_current_profile(&profile, &scope.connection_id, &scope.database, |_| {
        if let Some(change) = &change {
            if change.len() > MAX_RELATIONS { return Err(invalid()); }
            for (key, position) in change {
                if key.len() > 8192 || !(0..=MAX_POSITION).contains(&position.x) || !(0..=MAX_POSITION).contains(&position.y) { return Err(invalid()); }
                let (id, db, schema, kind, name): (String, String, String, ObjectKind, String) = serde_json::from_str(key).map_err(|_| invalid())?;
                if id != scope.connection_id || db != scope.database || schema != scope.name || !matches!(kind, ObjectKind::Table | ObjectKind::View) || name.is_empty() || name.contains('\0') {
                    return Err(invalid());
                }
            }
        }
        let target = target_key(&profile, &safety)?;
        let db = workspace.db()?;
        access(&db, &scope, &target, change,
            "SELECT layout_json FROM diagram_layouts WHERE profile_id=?1 AND target_key=?2 AND scope_key=?3",
            "INSERT INTO diagram_layouts(profile_id,target_key,scope_key,layout_json) VALUES (?1,?2,?3,?4)
                ON CONFLICT(profile_id,target_key,scope_key) DO UPDATE SET layout_json=excluded.layout_json",
        ).map(Option::unwrap_or_default)
    })
}

#[tauri::command]
pub(crate) fn access_query_design(
    profiles: State<'_, Arc<Profiles>>,
    workspace: State<'_, Workspace>,
    safety: State<'_, Safety>,
    scope: ObjectRef,
    change: Option<SelectModel>,
) -> Result<Option<SelectModel>, AppError> {
    let profile = profiles.get(&scope.connection_id)?;
    validate_scope(&scope, &profile)?;
    if let Some(model) = &change {
        model.validate_size(&scope)?;
    }
    profiles.with_current_profile(&profile, &scope.connection_id, &scope.database, |_| {
        let target = target_key(&profile, &safety)?;
        let db = workspace.db()?;
        access(&db, &scope, &target, change,
            "SELECT model_json FROM query_designs WHERE profile_id=?1 AND target_key=?2 AND scope_key=?3",
            "INSERT INTO query_designs(profile_id,target_key,scope_key,model_json) VALUES (?1,?2,?3,?4)
                ON CONFLICT(profile_id,target_key,scope_key) DO UPDATE SET model_json=excluded.model_json",
        )
    })
}

#[tauri::command]
pub(crate) async fn build_query_draft(
    profiles: State<'_, Arc<Profiles>>,
    safety: State<'_, Safety>,
    scope: ObjectRef,
    model: SelectModel,
    values: BTreeMap<u16, String>,
) -> Result<SqlDraft, AppError> {
    let profile = profiles.get(&scope.connection_id)?;
    validate_scope(&scope, &profile)?;
    model.validate_size(&scope)?;
    if values.len() > 100 || values.values().any(|value| value.len() > 64 * 1024) {
        return Err(invalid());
    }
    let target = target_key(&profile, &safety)?;
    let password = profiles.database_secret_for(&profile).await?;
    let ssh = profiles.ssh_password_for(&profile)?;
    let catalog = schema_tools::load(&profile, credentials(&password, &ssh, true), &scope).await?;
    profiles.with_current_profile(&profile, &scope.connection_id, &scope.database, |engine| {
        if target != target_key(&profile, &safety)? {
            return Err(crate::write_policy::target_changed());
        }
        if values.is_empty() {
            query_builder::build_select(engine, &model, &catalog)
        } else {
            query_builder::compile(engine, &model, &catalog, &values)
        }
    })
}

#[derive(Deserialize)]
#[serde(tag = "format", rename_all = "lowercase", deny_unknown_fields)]
pub(crate) enum DiagramImage {
    Svg { graph: ExportGraph },
    Png { bytes: Vec<u8> },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ExportGraph {
    width: i32,
    height: i32,
    cards: Vec<ExportCard>,
    edges: Vec<ExportEdge>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportCard {
    x: i32,
    y: i32,
    height: i32,
    name: String,
    kind: ObjectKind,
    columns: Vec<ExportColumn>,
    extra: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ExportColumn {
    name: String,
    data_type: String,
    primary: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ExportEdge {
    x1: f64,
    y1: f64,
    bend1: f64,
    bend2: f64,
    x2: f64,
    y2: f64,
    label: String,
}

fn image_error() -> AppError {
    AppError::new(
        "diagram_export",
        "RowQuill could not export the diagram image.",
        true,
    )
}

fn xml(text: &str) -> String {
    let mut escaped = String::new();
    for ch in text.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            '\t'
            | '\r'
            | '\n'
            | '\u{20}'..='\u{d7ff}'
            | '\u{e000}'..='\u{fffd}'
            | '\u{10000}'..='\u{10ffff}' => escaped.push(ch),
            _ => escaped.push('\u{fffd}'),
        }
    }
    escaped
}

fn short(text: &str, limit: usize) -> String {
    let mut chars = text.chars();
    let mut display: String = chars.by_ref().take(limit).collect();
    if chars.next().is_some() {
        display.push('…');
    }
    xml(&display)
}

fn svg(graph: ExportGraph) -> Result<String, AppError> {
    let limit = (MAX_POSITION + 400) as f64;
    if !(1..=MAX_POSITION + 400).contains(&graph.width)
        || !(1..=MAX_POSITION + 400).contains(&graph.height)
        || graph.cards.len() > MAX_RELATIONS
        || graph.edges.len() > 10_000
    {
        return Err(image_error());
    }
    let mut out = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}" viewBox="0 0 {} {}"><rect width="100%" height="100%" fill="#f6f8fb"/><g fill="none" stroke="#7084a0" stroke-width="1.5">"##,
        graph.width, graph.height, graph.width, graph.height
    );
    for edge in graph.edges {
        let ExportEdge {
            x1,
            y1,
            bend1,
            bend2,
            x2,
            y2,
            label,
        } = edge;
        if [x1, y1, bend1, bend2, x2, y2]
            .iter()
            .any(|value| !(0.0..=limit).contains(value))
            || label.len() > 16_384
        {
            return Err(image_error());
        }
        let back = x2 + if bend2 >= x2 { 7.0 } else { -7.0 };
        let _ = write!(
            out,
            r#"<path d="M {x1} {y1} C {bend1} {y1} {bend2} {y2} {x2} {y2} M {back} {} L {x2} {y2} L {back} {}"><title>{}</title></path>"#,
            y2 - 4.0,
            y2 + 4.0,
            xml(&label)
        );
    }
    out.push_str(r##"</g><g font-family="sans-serif" font-size="12" fill="#122139">"##);
    for card in graph.cards {
        let ExportCard {
            x,
            y,
            height,
            kind,
            name,
            columns,
            extra,
        } = card;
        if !(0..=MAX_POSITION).contains(&x)
            || !(0..=MAX_POSITION).contains(&y)
            || !(40..=235).contains(&height)
            || columns.len() > 7
            || name.len() > 2048
            || extra > 10_000
            || !matches!(kind, ObjectKind::Table | ObjectKind::View)
        {
            return Err(image_error());
        }
        let kind = if kind == ObjectKind::Table {
            "table"
        } else {
            "view"
        };
        let _ = write!(
            out,
            r##"<g transform="translate({x} {y})"><title>{}</title><rect width="230" height="{height}" rx="9" fill="#fff" stroke="#a8b7ca"/><path d="M 0 39 H 230" stroke="#a8b7ca"/><text x="12" y="24" font-size="14" font-weight="bold">{}</text><text x="215" y="24" text-anchor="end" fill="#506178">{kind}</text>"##,
            xml(&name),
            short(&name, 20)
        );
        for (index, column) in columns.iter().enumerate() {
            if column.name.len() > 2048 || column.data_type.len() > 8192 {
                return Err(image_error());
            }
            let label = format!("{}{}", if column.primary { "PK " } else { "" }, column.name);
            let y = 60 + index * 23;
            let _ = write!(
                out,
                r##"<text x="12" y="{y}"><title>{}</title>{}</text><text x="215" y="{y}" text-anchor="end" fill="#506178"><title>{}</title>{}</text>"##,
                xml(&label),
                short(&label, 17),
                xml(&column.data_type),
                short(&column.data_type, 12)
            );
        }
        if extra > 0 {
            let _ = write!(out, r#"<text x="12" y="{}">+{extra}</text>"#, height - 8);
        }
        out.push_str("</g>");
    }
    out.push_str("</g></svg>");
    Ok(out)
}

#[tauri::command]
pub(crate) async fn export_diagram(app: AppHandle, image: DiagramImage) -> Result<bool, AppError> {
    let bytes = match image {
        DiagramImage::Svg { graph } => {
            return crate::ipc::save_text_file(
                app,
                "Export ER diagram",
                "schema-diagram.svg",
                "SVG image",
                "svg",
                svg(graph)?,
                None,
            )
            .await
            .map(|saved| saved.is_some());
        }
        DiagramImage::Png { bytes } => bytes,
    };
    if bytes.len() > 64 * 1024 * 1024
        || !bytes.starts_with(b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR")
        || bytes.len() < 45
    {
        return Err(image_error());
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().map_err(|_| image_error())?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().map_err(|_| image_error())?);
    if width == 0 || height == 0 || width.saturating_mul(height) > PIXEL_LIMIT {
        return Err(image_error());
    }
    let (send, receive) = tokio::sync::oneshot::channel();
    app.dialog()
        .file()
        .set_title("Export ER diagram")
        .set_file_name("schema-diagram.png")
        .add_filter("PNG image", &["png"])
        .save_file(move |chosen| {
            let _ = send.send(chosen);
        });
    let Some(chosen) = receive.await.map_err(|_| image_error())? else {
        return Ok(false);
    };
    let path = chosen.into_path().map_err(|_| image_error())?;
    tokio::task::spawn_blocking(move || {
        let directory = path.parent().unwrap_or_else(|| std::path::Path::new("."));
        let mut file = tempfile::NamedTempFile::new_in(directory).map_err(|_| image_error())?;
        file.write_all(&bytes).map_err(|_| image_error())?;
        file.as_file().sync_all().map_err(|_| image_error())?;
        file.persist(path).map_err(|_| image_error())?;
        Ok(true)
    })
    .await
    .map_err(|_| image_error())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m01_diagram_svg_escapes_untrusted_metadata() {
        let graph = ExportGraph {
            width: 300,
            height: 140,
            cards: vec![ExportCard {
                x: 12,
                y: 12,
                height: 73,
                name: "<script>\" & '\0".into(),
                kind: ObjectKind::Table,
                columns: vec![ExportColumn {
                    name: "amount<usd>".into(),
                    data_type: "integer".into(),
                    primary: true,
                }],
                extra: 0,
            }],
            edges: vec![ExportEdge {
                x1: 242.0,
                y1: 40.0,
                bend1: 275.0,
                bend2: 275.0,
                x2: 242.0,
                y2: 55.0,
                label: "<foreignObject> → \"a&b\"".into(),
            }],
        };
        let image = svg(graph).unwrap();
        assert!(image.starts_with(r#"<svg xmlns="http://www.w3.org/2000/svg""#));
        assert!(image.contains("&lt;script&gt;&quot; &amp; &apos;�"));
        assert!(image.contains("&lt;foreignObject&gt; → &quot;a&amp;b&quot;"));
        assert!(image.contains("PK amount&lt;usd&gt;"));
        assert!(!image.contains("<script"));
        assert!(!image.contains("<foreignObject"));
        assert!(!image.contains("href="));
        assert!(!image.contains('\0'));
    }
}
