#![cfg(target_os = "macos")]

use rowquill::secrets::{CredentialStore, NativeSecrets};

#[test]
#[ignore = "requires an unlocked disposable macOS Keychain"]
fn stores_reads_updates_and_removes_a_keychain_credential() {
    let account = format!("fixture-{}", uuid::Uuid::new_v4());
    let store = NativeSecrets;
    assert!(store.get(&account).unwrap().is_none());
    store.put(&account, Some("fixture-password")).unwrap();
    assert_eq!(
        NativeSecrets
            .get(&account)
            .unwrap()
            .as_deref()
            .map(String::as_str),
        Some("fixture-password")
    );
    store.put(&account, Some("fixture-updated")).unwrap();
    assert_eq!(
        NativeSecrets
            .get(&account)
            .unwrap()
            .as_deref()
            .map(String::as_str),
        Some("fixture-updated")
    );
    store.put(&account, None).unwrap();
    assert!(NativeSecrets.get(&account).unwrap().is_none());
}
