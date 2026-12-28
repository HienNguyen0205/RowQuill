#!/usr/bin/env bash
set -euo pipefail

original="$(security default-keychain -d user | sed -E 's/^[[:space:]]*"(.+)"$/\1/')"
root="$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/rowquill-keychain.XXXXXX")"
keychain="$root/rowquill-test.keychain-db"
password="rowquill-disposable-test"
restore_keychain() {
  if [[ -n "$original" ]]; then
    security default-keychain -d user -s "$original"
  fi
  security delete-keychain "$keychain"
}
trap restore_keychain EXIT

security create-keychain -p "$password" "$keychain"
security unlock-keychain -p "$password" "$keychain"
security default-keychain -d user -s "$keychain"
cargo test --locked --no-default-features --manifest-path src-tauri/Cargo.toml \
  --test platform_credentials -- --ignored
