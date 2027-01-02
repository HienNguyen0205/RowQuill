use crate::{
    driver::identifier,
    error::AppError,
    postgres::connection::{ConnectCredentials, connect_with_credentials},
    profiles::{ConnectionProfile, Engine},
    targets::TargetIdentity,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Hash, PartialEq, Eq, Serialize)]
pub struct Principal {
    pub name: String,
    pub host: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RoleSnapshot {
    pub current: Principal,
    pub principals: Vec<Principal>,
    pub memberships: Vec<Membership>,
    pub grants: Vec<TableGrant>,
    pub partial: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Membership {
    pub member: Principal,
    pub role: Principal,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TableGrant {
    pub principal: Principal,
    pub schema: String,
    pub table: String,
    pub privilege: String,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Privilege {
    Select,
    Insert,
    Update,
    Delete,
    References,
}

impl Privilege {
    fn sql(self) -> &'static str {
        match self {
            Self::Select => "SELECT",
            Self::Insert => "INSERT",
            Self::Update => "UPDATE",
            Self::Delete => "DELETE",
            Self::References => "REFERENCES",
        }
    }
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum GrantEdit {
    Table {
        principal: Principal,
        schema: String,
        table: String,
        privilege: Privilege,
        revoke: bool,
    },
    Membership {
        principal: Principal,
        role: Principal,
        revoke: bool,
    },
    Create {
        principal: Principal,
        account: bool,
    },
    Drop {
        principal: Principal,
        account: bool,
    },
}

fn invalid() -> AppError {
    AppError::new(
        "role_scope",
        "Choose a valid account, role and permission scope.",
        false,
    )
}

fn unsupported() -> AppError {
    AppError::new(
        "unsupported_engine",
        "SQLite uses file permissions instead of database users and roles.",
        false,
    )
}

fn quote(engine: Engine, principal: &Principal) -> Result<String, AppError> {
    fn valid(value: &str) -> bool {
        !value.is_empty() && value.len() <= 255 && !value.chars().any(char::is_control)
    }
    if !valid(&principal.name) {
        return Err(invalid());
    }
    match (engine, &principal.host) {
        (Engine::Postgres, None) => Ok(identifier(engine, &principal.name)),
        (Engine::Mysql, Some(host)) if valid(host) => Ok(format!(
            "{}@{}",
            identifier(engine, &principal.name),
            identifier(engine, host)
        )),
        _ => Err(invalid()),
    }
}

pub fn grant_preview(
    engine: Engine,
    edit: &GrantEdit,
    snapshot: &RoleSnapshot,
    confirmation: Option<&str>,
) -> Result<String, AppError> {
    if engine == Engine::Sqlite {
        return Err(unsupported());
    }
    let existing = |principal: &Principal| {
        snapshot
            .principals
            .contains(principal)
            .then_some(())
            .ok_or_else(invalid)
    };
    let confirm = |principal: &Principal| {
        let name = principal.host.as_ref().map_or_else(
            || principal.name.clone(),
            |host| format!("{}@{host}", principal.name),
        );
        if confirmation == Some(&name) {
            Ok(())
        } else {
            Err(AppError::new(
                "role_confirmation",
                "Confirm the exact account or role name to continue.",
                false,
            ))
        }
    };
    let sql = match edit {
        GrantEdit::Table {
            principal,
            schema,
            table,
            privilege,
            revoke,
        } => {
            existing(principal)?;
            if [schema, table].iter().any(|name| {
                name.is_empty() || name.len() > 255 || name.chars().any(char::is_control)
            }) {
                return Err(invalid());
            }
            if *revoke && principal == &snapshot.current {
                confirm(principal)?;
            }
            let (verb, direction) = if *revoke {
                ("REVOKE", "FROM")
            } else {
                ("GRANT", "TO")
            };
            format!(
                "{verb} {} ON {}.{} {direction} {}",
                privilege.sql(),
                identifier(engine, schema),
                identifier(engine, table),
                quote(engine, principal)?
            )
        }
        GrantEdit::Membership {
            principal,
            role,
            revoke,
        } => {
            existing(principal)?;
            existing(role)?;
            if principal == role {
                return Err(invalid());
            }
            if !revoke || principal == &snapshot.current {
                confirm(principal)?;
            }
            let (verb, direction) = if *revoke {
                ("REVOKE", "FROM")
            } else {
                ("GRANT", "TO")
            };
            format!(
                "{verb} {} {direction} {}",
                quote(engine, role)?,
                quote(engine, principal)?
            )
        }
        GrantEdit::Create { principal, account } => {
            if existing(principal).is_ok() {
                return Err(invalid());
            }
            let principal = quote(engine, principal)?;
            match (engine, account) {
                (Engine::Postgres, _) => format!("CREATE ROLE {principal} NOLOGIN"),
                (Engine::Mysql, true) => format!("CREATE USER {principal} ACCOUNT LOCK"),
                _ => format!("CREATE ROLE {principal}"),
            }
        }
        GrantEdit::Drop { principal, account } => {
            existing(principal)?;
            confirm(principal)?;
            let kind = if engine == Engine::Mysql && *account {
                "USER"
            } else {
                "ROLE"
            };
            format!("DROP {kind} {}", quote(engine, principal)?)
        }
    };
    Ok(format!("{sql};"))
}

pub(crate) async fn read(
    profile: &ConnectionProfile,
    credentials: ConnectCredentials<'_>,
) -> Result<(RoleSnapshot, TargetIdentity), AppError> {
    match profile.engine {
        Engine::Sqlite => Err(unsupported()),
        Engine::Postgres => {
            let conn = connect_with_credentials(profile, credentials).await?;
            let identity = crate::targets::postgres(&conn.client, profile).await;
            let current: String = conn
                .client
                .query_one("SELECT current_user::text", &[])
                .await
                .map_err(crate::postgres::table::table_error)?
                .get(0);
            let principal = |name| Principal { name, host: None };
            let roles = conn
                .client
                .query(
                    "SELECT rolname::text FROM pg_catalog.pg_roles ORDER BY rolname LIMIT 1001",
                    &[],
                )
                .await
                .map_err(crate::postgres::table::table_error)?;
            let memberships = conn.client.query("SELECT m.rolname::text, r.rolname::text FROM pg_catalog.pg_auth_members a JOIN pg_catalog.pg_roles m ON m.oid=a.member JOIN pg_catalog.pg_roles r ON r.oid=a.roleid ORDER BY 1,2 LIMIT 5001", &[]).await.ok();
            let grants = conn.client.query("SELECT grantee::text, table_schema::text, table_name::text, privilege_type::text FROM information_schema.table_privileges ORDER BY 1,2,3,4 LIMIT 5001", &[]).await.ok();
            Ok((
                RoleSnapshot {
                    current: principal(current),
                    principals: roles
                        .into_iter()
                        .take(1000)
                        .map(|row| principal(row.get(0)))
                        .collect(),
                    memberships: memberships
                        .into_iter()
                        .flatten()
                        .take(5000)
                        .map(|row| Membership {
                            member: principal(row.get(0)),
                            role: principal(row.get(1)),
                        })
                        .collect(),
                    grants: grants
                        .into_iter()
                        .flatten()
                        .take(5000)
                        .map(|row| TableGrant {
                            principal: principal(row.get(0)),
                            schema: row.get(1),
                            table: row.get(2),
                            privilege: row.get(3),
                        })
                        .collect(),
                    partial: true,
                },
                identity,
            ))
        }
        Engine::Mysql => {
            use mysql_async::prelude::Queryable;
            let mut conn =
                crate::driver::mysql::connect_profile(profile, credentials.database).await?;
            let identity = crate::targets::mysql(&mut conn, profile).await;
            let current: String = conn
                .query_first("SELECT CURRENT_USER()")
                .await
                .map_err(|error| crate::driver::mysql::query_error(&error))?
                .ok_or_else(invalid)?;
            let (user, host) = current.rsplit_once('@').ok_or_else(invalid)?;
            let principal = |name, host| Principal {
                name,
                host: Some(host),
            };
            let current = principal(user.to_owned(), host.to_owned());
            let roles: Option<Vec<(String, String)>> = conn
                .query("SELECT User, Host FROM mysql.user ORDER BY User, Host LIMIT 1001")
                .await
                .ok();
            let edges: Option<Vec<(String, String, String, String)>> = conn.query("SELECT TO_USER, TO_HOST, FROM_USER, FROM_HOST FROM mysql.role_edges ORDER BY 1,2,3,4 LIMIT 5001").await.ok();
            let entries: Option<Vec<(String, String, String, String)>> = conn.query("SELECT GRANTEE, TABLE_SCHEMA, TABLE_NAME, PRIVILEGE_TYPE FROM information_schema.TABLE_PRIVILEGES ORDER BY 1,2,3,4 LIMIT 5001").await.ok();
            let principals = roles.map_or_else(
                || vec![current.clone()],
                |roles| {
                    roles
                        .into_iter()
                        .take(1000)
                        .map(|(name, host)| principal(name, host))
                        .collect()
                },
            );
            let grants = entries
                .into_iter()
                .flatten()
                .take(5000)
                .filter_map(|(key, schema, table, privilege)| {
                    let account = principals.iter().find(|entry| {
                        entry
                            .host
                            .as_ref()
                            .is_some_and(|host| key == format!("'{}'@'{}'", entry.name, host))
                    })?;
                    Some(TableGrant {
                        principal: account.clone(),
                        schema,
                        table,
                        privilege,
                    })
                })
                .collect();
            Ok((
                RoleSnapshot {
                    current,
                    principals,
                    grants,
                    memberships: edges
                        .into_iter()
                        .flatten()
                        .take(5000)
                        .map(|(name, host, role, role_host)| Membership {
                            member: principal(name, host),
                            role: principal(role, role_host),
                        })
                        .collect(),
                    partial: true,
                },
                identity,
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn m09_grant_preview_distinguishes_mysql_hosts_and_checks_confirmation() {
        let one = Principal {
            name: "a`dmin".into(),
            host: Some("localhost".into()),
        };
        let two = Principal {
            name: one.name.clone(),
            host: Some("127.0.0.1".into()),
        };
        let snapshot = RoleSnapshot {
            current: one.clone(),
            principals: vec![one.clone(), two.clone()],
            memberships: vec![],
            grants: vec![],
            partial: true,
        };
        let edit = GrantEdit::Drop {
            principal: two,
            account: true,
        };
        assert!(grant_preview(Engine::Mysql, &edit, &snapshot, Some("a`dmin@localhost")).is_err());
        assert_eq!(
            grant_preview(Engine::Mysql, &edit, &snapshot, Some("a`dmin@127.0.0.1")).unwrap(),
            "DROP USER `a``dmin`@`127.0.0.1`;"
        );
        assert_eq!(
            grant_preview(Engine::Sqlite, &edit, &snapshot, None)
                .unwrap_err()
                .code,
            "unsupported_engine"
        );
    }
}
