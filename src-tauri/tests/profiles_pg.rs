use rowquill::postgres::connection::{connect, profile_from_url};
use rowquill::profiles::{CredentialChange, Profiles, TlsOptions};
use rowquill::secrets::MemorySecrets;
use std::{fs, sync::Arc};
use zeroize::Zeroizing;

#[cfg(windows)]
#[test]
fn windows_credential_manager_roundtrip() {
    use rowquill::secrets::{CredentialStore, WindowsSecrets};
    let store = WindowsSecrets;
    let id = uuid::Uuid::new_v4().to_string();
    store.put(&id, Some("rowquill-test-password")).unwrap();
    let saved = store.get(&id);
    store.put(&id, None).unwrap();
    assert_eq!(
        saved.unwrap().as_deref().map(String::as_str),
        Some("rowquill-test-password")
    );
    assert!(store.get(&id).unwrap().is_none());
}

#[test]
fn profile_roundtrip_excludes_secret() {
    let directory = tempfile::tempdir().unwrap();
    let db = directory.path().join("profiles.sqlite");
    let secrets = Arc::new(MemorySecrets::default());
    let store = Profiles::open(&db, secrets.clone()).unwrap();
    let (profile, _) = profile_from_url("postgres://app@localhost/rowquill").unwrap();
    let saved = store
        .save(
            profile,
            CredentialChange::Set {
                password: Zeroizing::new("fixture-credential-sentinel".into()),
                remember: true,
            },
        )
        .unwrap();
    let reopened = Profiles::open(&db, secrets).unwrap();
    assert_eq!(reopened.list().unwrap(), vec![saved.clone()]);
    assert_eq!(
        reopened
            .password(&saved.id)
            .unwrap()
            .as_deref()
            .map(String::as_str),
        Some("fixture-credential-sentinel")
    );
    for entry in fs::read_dir(directory.path()).unwrap() {
        let bytes = fs::read(entry.unwrap().path()).unwrap();
        assert!(
            !bytes
                .windows(b"fixture-credential-sentinel".len())
                .any(|word| word == b"fixture-credential-sentinel")
        );
    }
}

#[tokio::test]
async fn tls_rejects_wrong_hostname_and_untrusted_ca() {
    let Ok(url) = std::env::var("ROWQUILL_TEST_PG_TLS_URL") else {
        assert!(
            std::env::var_os("ROWQUILL_REQUIRE_TLS_FIXTURE").is_none(),
            "TLS fixture URL is required"
        );
        return;
    };
    let ca = fs::read_to_string(std::env::var("ROWQUILL_TEST_PG_CA").unwrap()).unwrap();
    let (mut profile, password) = profile_from_url(&url).unwrap();
    profile.tls = TlsOptions::VerifyFull {
        ca_pem: Some(ca.clone()),
    };
    assert!(
        connect(&profile, password.as_deref().map(String::as_str))
            .await
            .is_ok()
    );
    profile.tls = TlsOptions::VerifyFull { ca_pem: None };
    assert_eq!(
        connect(&profile, password.as_deref().map(String::as_str))
            .await
            .err()
            .unwrap()
            .code,
        "tls"
    );
    profile.tls = TlsOptions::VerifyFull { ca_pem: Some(ca) };
    profile.host = "127.0.0.1".into();
    assert_eq!(
        connect(&profile, password.as_deref().map(String::as_str))
            .await
            .err()
            .unwrap()
            .code,
        "tls"
    );
}
