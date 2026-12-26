use crate::{
    error::AppError,
    postgres::{
        catalog as pg,
        connection::{ConnectCredentials, connect_with_credentials},
    },
    profiles::ConnectionProfile,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, MutexGuard},
    time::Duration,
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

    pub fn clear(&self, connection_id: &str) {
        let mut snapshot = self.snapshot();
        snapshot
            .entries
            .retain(|object, _| object.connection_id != connection_id);
        snapshot.revision += 1;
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
            async {
                let connection = connect_with_credentials(profile, credentials).await?;
                pg::children(&connection.client, &parent).await
            },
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
            quote_identifier(schema),
            quote_identifier(&object.name)
        ))
    }
}

pub fn quote_identifier(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}
