use crate::{
    driver,
    error::AppError,
    postgres::connection::ConnectCredentials,
    profiles::ConnectionProfile,
    sql_assist::{RelationColumns, ResolvedColumns},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::{Mutex, MutexGuard},
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ObjectKind {
    Database,
    Schema,
    Table,
    View,
    Column,
    Sequence,
    Function,
}

#[derive(Clone, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectRef {
    pub connection_id: String,
    pub database: String,
    pub schema: Option<String>,
    pub kind: ObjectKind,
    pub name: String,
    pub relation: Option<String>,
    pub data_type: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogPage {
    pub parent: ObjectRef,
    pub generation: u64,
    pub objects: Vec<ObjectRef>,
}

#[derive(Default)]
pub struct Catalog(Mutex<Snapshot>);

#[derive(Default)]
struct Snapshot {
    generation: u64,
    revision: u64,
    entries: HashMap<ObjectRef, Entry>,
    // shortcut: after DDL in a console, autocomplete suggestions can be stale for COLUMN_TTL,
    // clear on DDL if that is too slow.
    columns: HashMap<ColumnKey, (Instant, RelationColumns)>,
}

/// Connection id, requested schema, relation name.
type ColumnKey = (String, Option<String>, String);

const COLUMN_TTL: Duration = Duration::from_secs(60);

fn fresh(loaded: Instant, now: Instant) -> bool {
    now.saturating_duration_since(loaded) < COLUMN_TTL
}

impl Snapshot {
    fn forget_columns(&mut self, connection_id: &str) {
        self.columns.retain(|key, _| key.0 != connection_id);
    }
}

struct Entry {
    generation: u64,
    page: Option<CatalogPage>,
}

fn unavailable() -> AppError {
    AppError::new(
        "catalog_object",
        "The object is no longer available. Refresh the database explorer.",
        true,
    )
}

impl ObjectRef {
    pub fn database(profile: &ConnectionProfile) -> Self {
        Self {
            connection_id: profile.id.clone(),
            database: profile.database.clone(),
            schema: None,
            kind: ObjectKind::Database,
            name: profile.database.clone(),
            relation: None,
            data_type: None,
        }
    }

    fn valid_parent(&self, profile: &ConnectionProfile) -> bool {
        if self.connection_id != profile.id
            || self.database != profile.database
            || self.name.is_empty()
            || self.relation.is_some()
            || self.data_type.is_some()
        {
            return false;
        }
        match self.kind {
            ObjectKind::Database => self.name == profile.database && self.schema.is_none(),
            ObjectKind::Schema => self.schema.as_deref() == Some(self.name.as_str()),
            ObjectKind::Table | ObjectKind::View => self
                .schema
                .as_ref()
                .is_some_and(|schema| !schema.is_empty()),
            ObjectKind::Column | ObjectKind::Sequence | ObjectKind::Function => false,
        }
    }
}

impl Catalog {
    fn snapshot(&self) -> MutexGuard<'_, Snapshot> {
        self.0.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    pub fn relations(&self, connection_id: &str) -> Vec<RelationColumns> {
        let snapshot = self.snapshot();
        snapshot
            .entries
            .values()
            .filter_map(|entry| entry.page.as_ref())
            .filter(|page| page.parent.connection_id == connection_id)
            .flat_map(|page| &page.objects)
            .filter(|object| matches!(object.kind, ObjectKind::Table | ObjectKind::View))
            .filter_map(|object| Some((object.schema.as_ref()?, &object.name)))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .map(|(schema, name)| RelationColumns {
                schema: schema.clone(),
                name: name.clone(),
                columns: Vec::new(),
            })
            .collect()
    }

    pub fn clear(&self, connection_id: &str) {
        let mut snapshot = self.snapshot();
        snapshot
            .entries
            .retain(|object, _| object.connection_id != connection_id);
        snapshot.forget_columns(connection_id);
        snapshot.revision += 1;
    }

    /// Returns the unexpired entries and removes them from `references`.
    pub fn cached_columns(
        &self,
        connection_id: &str,
        references: &mut BTreeSet<(Option<String>, String)>,
        now: Instant,
    ) -> Vec<ResolvedColumns> {
        let mut snapshot = self.snapshot();
        let mut found = Vec::new();
        references.retain(|(schema, name)| {
            let key = (connection_id.to_string(), schema.clone(), name.clone());
            match snapshot.columns.get(&key) {
                Some((loaded, relation)) if fresh(*loaded, now) => {
                    found.push(ResolvedColumns {
                        requested_schema: schema.clone(),
                        relation: relation.clone(),
                    });
                    false
                }
                _ => {
                    snapshot.columns.remove(&key);
                    true
                }
            }
        });
        found
    }

    pub fn drop_columns(
        &self,
        connection_id: &str,
        references: &BTreeSet<(Option<String>, String)>,
    ) {
        let mut snapshot = self.snapshot();
        for (schema, name) in references {
            let key = (connection_id.to_string(), schema.clone(), name.clone());
            snapshot.columns.remove(&key);
        }
    }

    /// Stores nothing if `revision` changed since the load started.
    pub fn remember_columns(
        &self,
        connection_id: &str,
        revision: u64,
        columns: &[ResolvedColumns],
        now: Instant,
    ) {
        let mut snapshot = self.snapshot();
        if snapshot.revision != revision {
            return;
        }
        // Tables that are never read again would otherwise stay for good.
        snapshot
            .columns
            .retain(|_, (loaded, _)| fresh(*loaded, now));
        for item in columns
            .iter()
            .filter(|item| !item.relation.columns.is_empty())
        {
            let key = (
                connection_id.to_string(),
                item.requested_schema.clone(),
                item.relation.name.clone(),
            );
            snapshot.columns.insert(key, (now, item.relation.clone()));
        }
    }

    pub fn revision(&self) -> u64 {
        self.snapshot().revision
    }

    pub async fn list_children(
        &self,
        profile: &ConnectionProfile,
        password: Option<&str>,
        parent: ObjectRef,
        refresh: bool,
    ) -> Result<CatalogPage, AppError> {
        self.list_children_with_credentials(
            profile,
            ConnectCredentials {
                database: password,
                ..Default::default()
            },
            parent,
            refresh,
        )
        .await
    }

    pub async fn list_children_with_credentials(
        &self,
        profile: &ConnectionProfile,
        credentials: ConnectCredentials<'_>,
        parent: ObjectRef,
        refresh: bool,
    ) -> Result<CatalogPage, AppError> {
        if !parent.valid_parent(profile) {
            return Err(unavailable());
        }
        let generation = {
            let mut snapshot = self.snapshot();
            if !refresh {
                if let Some(page) = snapshot
                    .entries
                    .get(&parent)
                    .and_then(|entry| entry.page.clone())
                {
                    return Ok(page);
                }
            } else {
                snapshot.forget_columns(&parent.connection_id);
                snapshot.entries.retain(|object, _| {
                    if object.connection_id != parent.connection_id
                        || object.database != parent.database
                    {
                        return true;
                    }
                    match parent.kind {
                        ObjectKind::Database => false,
                        ObjectKind::Schema => object.schema != parent.schema,
                        _ => object != &parent,
                    }
                });
            }
            snapshot.generation += 1;
            snapshot.revision += 1;
            let generation = snapshot.generation;
            snapshot.entries.insert(
                parent.clone(),
                Entry {
                    generation,
                    page: None,
                },
            );
            generation
        };
        let objects = tokio::time::timeout(
            Duration::from_secs(u64::from(profile.connect_timeout_seconds) + 10),
            driver::children(profile, credentials, &parent),
        )
        .await
        .map_err(|_| {
            AppError::new("catalog_timeout", "The database explorer timed out.", true)
        })??;
        let page = CatalogPage {
            parent,
            generation,
            objects,
        };
        let mut snapshot = self.snapshot();
        if let Some(entry) = snapshot
            .entries
            .get_mut(&page.parent)
            .filter(|entry| entry.generation == generation)
        {
            entry.page = Some(page.clone());
            snapshot.revision += 1;
        }
        Ok(page)
    }

    pub fn search(&self, connections: &[String], query: &str) -> Vec<ObjectRef> {
        let snapshot = self.snapshot();
        let terms: Vec<_> = query.split_whitespace().map(str::to_lowercase).collect();
        let mut seen = HashSet::new();
        let mut found: Vec<_> = snapshot
            .entries
            .values()
            .filter_map(|entry| entry.page.as_ref())
            .flat_map(|page| &page.objects)
            .filter(|object| connections.contains(&object.connection_id))
            .filter(|object| {
                let label = format!(
                    "{}.{}.{}.{}",
                    object.database,
                    object.schema.as_deref().unwrap_or_default(),
                    object.relation.as_deref().unwrap_or_default(),
                    object.name
                )
                .to_lowercase();
                terms.iter().all(|term| label.contains(term)) && seen.insert(*object)
            })
            .collect();
        found.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| a.schema.cmp(&b.schema))
                .then_with(|| a.relation.cmp(&b.relation))
                .then_with(|| a.connection_id.cmp(&b.connection_id))
        });
        found.into_iter().take(100).cloned().collect()
    }

    pub fn preview_sql(
        &self,
        profile: &ConnectionProfile,
        object: &ObjectRef,
    ) -> Result<String, AppError> {
        if !object.valid_parent(profile)
            || !matches!(object.kind, ObjectKind::Table | ObjectKind::View)
        {
            return Err(unavailable());
        }
        let schema = object.schema.as_deref().ok_or_else(unavailable)?;
        let snapshot = self.snapshot();
        let known = snapshot
            .entries
            .values()
            .filter_map(|entry| entry.page.as_ref())
            .any(|page| page.parent.kind == ObjectKind::Schema && page.objects.contains(object));
        if !known {
            return Err(unavailable());
        }
        Ok(format!(
            "SELECT *\nFROM {}.{}\nLIMIT 200;",
            driver::identifier(profile.engine, schema),
            driver::identifier(profile.engine, &object.name)
        ))
    }
}

pub fn quote_identifier(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relations_are_not_cut_like_search_results() {
        let catalog = Catalog::default();
        let parent = ObjectRef {
            connection_id: "a".into(),
            database: "db".into(),
            schema: Some("public".into()),
            kind: ObjectKind::Schema,
            name: "public".into(),
            relation: None,
            data_type: None,
        };
        let mut objects = (0..300)
            .map(|index| ObjectRef {
                kind: ObjectKind::Table,
                name: format!("table_{index:03}"),
                ..parent.clone()
            })
            .collect::<Vec<_>>();
        objects.push(ObjectRef {
            kind: ObjectKind::Sequence,
            name: "sequence".into(),
            ..parent.clone()
        });
        objects.push(objects[0].clone());
        catalog.snapshot().entries.insert(
            parent.clone(),
            Entry {
                generation: 1,
                page: Some(CatalogPage {
                    parent,
                    generation: 1,
                    objects,
                }),
            },
        );
        let relations = catalog.relations("a");
        assert_eq!(relations.len(), 300);
        assert_eq!(relations[299].name, "table_299");
        assert!(catalog.relations("b").is_empty());
        assert_eq!(catalog.search(&["a".into()], "").len(), 100);
    }

    fn resolved(name: &str, columns: &[&str]) -> ResolvedColumns {
        ResolvedColumns {
            requested_schema: None,
            relation: RelationColumns {
                schema: "public".into(),
                name: name.into(),
                columns: columns.iter().map(|column| (*column).into()).collect(),
            },
        }
    }

    fn read(catalog: &Catalog, connection: &str, now: Instant) -> (usize, usize) {
        let mut references = BTreeSet::from([(None, "users".to_string())]);
        let found = catalog.cached_columns(connection, &mut references, now);
        (found.len(), references.len())
    }

    #[tokio::test]
    async fn column_cache_expires_and_follows_the_connection() {
        let catalog = Catalog::default();
        let start = Instant::now();
        let after = |seconds| start + Duration::from_secs(seconds);
        let users = [resolved("users", &["id"])];
        let remember = |now| catalog.remember_columns("a", catalog.revision(), &users, now);

        remember(start);
        assert_eq!(read(&catalog, "a", after(59)), (1, 0));
        assert_eq!(read(&catalog, "b", start), (0, 1));
        assert_eq!(read(&catalog, "a", after(61)), (0, 1));
        assert!(catalog.snapshot().columns.is_empty());

        remember(start);
        catalog.clear("b");
        assert_eq!(read(&catalog, "a", start), (1, 0));
        catalog.clear("a");
        assert_eq!(read(&catalog, "a", start), (0, 1));

        let stale = catalog.revision();
        catalog.clear("a");
        catalog.remember_columns("a", stale, &users, start);
        assert_eq!(read(&catalog, "a", start), (0, 1));

        catalog.remember_columns("a", catalog.revision(), &[resolved("users", &[])], start);
        assert_eq!(read(&catalog, "a", start), (0, 1));

        remember(start);
        let users_only = BTreeSet::from([(None, "users".to_string())]);
        let narrower = [resolved("users", &["name"])];
        catalog.remember_columns("a", catalog.revision(), &narrower, after(1));
        let found = catalog.cached_columns("a", &mut users_only.clone(), after(1));
        assert_eq!(found[0].relation.columns, ["name"]);
        catalog.drop_columns("a", &users_only);
        assert_eq!(read(&catalog, "a", after(1)), (0, 1));

        remember(start);
        catalog.remember_columns("b", catalog.revision(), &users, after(61));
        assert_eq!(catalog.snapshot().columns.len(), 1);

        // The refresh drops the columns before it connects, so a missing file is enough.
        let profile: ConnectionProfile = serde_json::from_value(serde_json::json!({
            "id": "a", "label": "a", "engine": "sqlite", "database": "main",
            "environment": "development", "group": null, "saveHistory": false,
            "sqlitePath": "missing.db"
        }))
        .unwrap();
        remember(start);
        let parent = ObjectRef::database(&profile);
        let _ = catalog.list_children(&profile, None, parent, true).await;
        assert_eq!(read(&catalog, "a", start), (0, 1));
    }
}
