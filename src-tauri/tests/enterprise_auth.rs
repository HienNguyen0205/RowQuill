use rowquill::{
    profiles::{ConnectionProfile, CredentialChange, Profiles},
    secrets::MemorySecrets,
};
use serde_json::json;
use std::sync::Arc;
use zeroize::Zeroizing;

fn entra_profile() -> ConnectionProfile {
    serde_json::from_value(json!({
        "id": uuid::Uuid::new_v4().to_string(), "engine": "postgres", "label": "Azure QA",
        "host": "qa.postgres.database.azure.com", "port": 5432, "database": "orders",
        "user": "reader@example.com", "environment": "development", "saveHistory": false,
        "tls": { "mode": "verifyFull" },
        "entra": { "tenantId": "ddddd9a8-715b-461a-b010-9cfeec4abea9", "clientId": "444449a8-715b-461a-b010-9cfeec4abea9" }
    })).unwrap()
}

#[test]
fn entra_profiles_enforce_supported_targets_and_tls() {
    let profile = entra_profile();
    profile.validate().unwrap();
    for (field, value) in [
        ("host", json!("qa.postgres.database.azure.com.example.org")),
        ("host", json!("127.0.0.1")),
        ("host", json!(".postgres.database.azure.com")),
        ("port", json!(5433)),
        ("tls", json!({"mode": "verifyFull", "caPem": "custom"})),
        ("tls", json!({"mode": "disabled"})),
        ("engine", json!("mysql")),
        (
            "entra",
            json!({"tenantId":"common","clientId":"444449a8-715b-461a-b010-9cfeec4abea9"}),
        ),
    ] {
        let mut draft = serde_json::to_value(&profile).unwrap();
        assert!(
            draft.get("entra").is_some(),
            "Entra configuration must round-trip"
        );
        draft[field] = value;
        if let Ok(draft) = serde_json::from_value::<ConnectionProfile>(draft) {
            assert!(draft.validate().is_err(), "{field}");
        }
    }
}

#[tokio::test]
async fn switching_to_entra_does_not_reuse_an_existing_password() {
    let root = tempfile::tempdir().unwrap();
    let profiles = Profiles::open(
        &root.path().join("workspace.sqlite"),
        Arc::new(MemorySecrets::default()),
    )
    .unwrap();
    let mut password_profile = serde_json::to_value(entra_profile()).unwrap();
    password_profile.as_object_mut().unwrap().remove("entra");
    let saved = profiles
        .save(
            serde_json::from_value(password_profile).unwrap(),
            CredentialChange::Set {
                password: Zeroizing::new("user password".into()),
                remember: false,
            },
        )
        .unwrap();
    let mut proposed = serde_json::to_value(entra_profile()).unwrap();
    proposed["id"] = json!(saved.id);
    let error = profiles
        .save(
            serde_json::from_value(proposed).unwrap(),
            CredentialChange::Keep,
        )
        .unwrap_err();
    assert_eq!(error.code, "entra_sign_in");
    assert_eq!(
        profiles
            .password(&saved.id)
            .unwrap()
            .as_deref()
            .map(String::as_str),
        Some("user password")
    );
}
