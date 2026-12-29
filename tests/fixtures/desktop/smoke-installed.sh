#!/usr/bin/env bash
set -euo pipefail

bundle="${1:?Expected an installed package}"
root="$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/rowquill-installed.XXXXXX")"
export ROWQUILL_ACCEPTANCE_WORKSPACE="$root"
log="$root/rowquill.log"
scripts="$(cd -- "$(dirname -- "$0")" && pwd)"
pid=''

stop_app() {
  if [[ -n "$pid" ]]; then
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
    pid=''
  fi
}
trap 'stop_app; if [[ -f "$log" ]]; then cat "$log"; fi' EXIT

case "$(uname -s)" in
  Darwin)
    mkdir "$root/Applications"
    tar -xzf "$bundle" -C "$root/Applications"
    app="$root/Applications/RowQuill.app"
    identity="$(/usr/libexec/PlistBuddy -c 'Print CFBundleIdentifier' "$app/Contents/Info.plist")"
    [[ "$identity" == "com.rowquill.desktop" ]]
    executable="$(/usr/libexec/PlistBuddy -c 'Print CFBundleExecutable' "$app/Contents/Info.plist")"
    [[ -x "$app/Contents/MacOS/$executable" ]]
    if [[ -n "${ROWQUILL_EXPECT_MACOS_ARCH:-}" ]]; then
      lipo "$app/Contents/MacOS/$executable" -verify_arch "$ROWQUILL_EXPECT_MACOS_ARCH"
    fi
    if [[ -n "${ROWQUILL_EXPECT_APPLE_TEAM_ID:-}" ]]; then
      if ! signature="$(codesign -dv --verbose=4 "$app" 2>&1)" ||
        ! grep -Fxq "TeamIdentifier=$ROWQUILL_EXPECT_APPLE_TEAM_ID" <<<"$signature" ||
        ! grep -Fq 'Authority=Developer ID Application:' <<<"$signature"; then
        echo 'Expected a Developer ID Application signature from the configured Apple team.' >&2
        exit 1
      fi
      codesign --verify --deep --strict --verbose=2 "$app"
      xcrun stapler validate "$app"
      spctl --assess --type execute --verbose=4 "$app"
    fi
    mkdir "$root/ui-tests"
    cp -R "$scripts"/macos/{RowquillInstalled.xcodeproj,InstalledAppTests.swift} "$root/ui-tests"
    python3 - "$root" > "$root/ui-tests/SmokePath.swift" <<'PYTHON'
import json
import sys
print("let workspaceRoot = " + json.dumps(sys.argv[1], ensure_ascii=False))
PYTHON
    cd "$root/ui-tests"
    xcodebuild test -project RowquillInstalled.xcodeproj -scheme RowquillInstalled -destination 'platform=macOS' \
      -parallel-testing-enabled NO -derivedDataPath "$root/DerivedData"
    exit 0
    ;;
  Linux)
    sudo apt-get install -y "$bundle"
    dpkg-query -W -f='${Status}\n' row-quill | grep -Fx 'install ok installed'
    binary=/usr/bin/rowquill
    key_new=ctrl+t
    key_explorer=ctrl+b
    send_key() {
      local windows
      windows="$(timeout 15s xdotool search --sync --onlyvisible --pid "$pid" --name '^RowQuill$')"
      xdotool windowfocus --sync "${windows%%$'\n'*}" key --clearmodifiers "$1"
    }
    ;;
  *) exit 2 ;;
esac

[[ -x "$binary" ]]
start_app() {
  "$binary" >> "$log" 2>&1 &
  pid=$!
}

expect_workspace() {
  local expected="$1" actual=''
  for _ in {1..80}; do
    kill -0 "$pid" || break
    if [[ -f "$root/workspace.sqlite" ]]; then
      actual="$(sqlite3 -readonly "$root/workspace.sqlite" \
        "SELECT json_array_length(snapshot, '$.tabs') || ':' ||
                json_extract(snapshot, '$.layout.explorerHidden')
         FROM workspace WHERE singleton = 1" 2>/dev/null || true)"
      if [[ "$actual" == "$expected" ]]; then return 0; fi
    fi
    sleep 0.25
  done
  printf 'Expected workspace %s, observed %s\n' "$expected" "$actual" >&2
  if [[ -f "$root/workspace.sqlite" ]]; then
    sqlite3 -readonly "$root/workspace.sqlite" 'PRAGMA user_version; SELECT count(*) FROM workspace;' >&2
  fi
  return 1
}

start_app
expect_workspace '1:0'
send_key "$key_new"
expect_workspace '2:0'
send_key "$key_explorer"
expect_workspace '2:1'

stop_app
start_app
sleep 2
send_key "$key_new"
expect_workspace '3:1'
echo 'Installed RowQuill opened, processed native shortcuts and restored its workspace after restart.'
