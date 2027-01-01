# Release checklist

[Developer guide](README.md) · [Testing](testing.md) · [Signing](signing.md) · [CI runs](https://github.com/HienNguyen0205/RowQuill/actions/workflows/ci.yml)

Record the candidate tag, commit, OS, database versions, package hashes and test results together. Distinguish checks completed on the release candidate from pending tests and historical observations.

## Prepare the candidate

- [ ] Verify the application version agrees in [package.json](../../package.json), [Cargo.toml](../../src-tauri/Cargo.toml) and [tauri.conf.json](../../src-tauri/tauri.conf.json). Update lockfiles when versions change.
- [ ] Check the [CI matrix](../../.github/workflows/ci.yml) for the exact commit. Review the desktop report, PostgreSQL 16–18 logs, MySQL 8.4 and SQLite tests, plus macOS and Ubuntu package checks.
- [ ] Review workspace compatibility and document backup or rollback steps. Test the previous workspace schema with copies of synthetic profiles, snippets, unsaved drafts and history.
- [ ] Decide which packages are previews. Use the [signing workflow](signing.md) for signed Windows and macOS candidates.

## Windows package

Build on Windows 11 x64 with the MSVC toolchain. The commands below mirror the unsigned Windows build in CI. Run them after [setup](README.md) with the default Cargo output directory.

```powershell
npm run tauri build -- --no-bundle -- --locked
node scripts/smoke-windows.mjs src-tauri/target/release/rowquill.exe
npm run tauri bundle -- --bundles msi --no-sign --no-binary-patching
Get-FileHash -Path src-tauri/target/release/bundle/msi/*.msi -Algorithm SHA256
```

Use the executable extracted from the candidate MSI for the desktop checks. Separately install the MSI on a clean host or VM. Verify the icon in the installer, Start menu, running window and taskbar at 100%, 125% and 150% scaling. Inspect the ICO frames at 16, 24, 32, 48, 64 and 256 px.

## Native acceptance

Use an isolated test host. Set `$exe` to the extracted executable, `$fixtureUrl` to a passwordless disposable PostgreSQL URL on `localhost`, `$ca` to its CA file and `$psql` to the path of `psql.exe`. The [smoke script](../../scripts/verify-v1-windows.mjs) seeds the [acceptance fixture](../../tests/fixtures/postgres/acceptance.sql). With `--csv-picker`, choose the isolated destination it prints.

```powershell
node scripts/verify-v1-windows.mjs $exe $fixtureUrl $ca $psql --disposable --csv-picker
```

| Check | Expected result |
| --- | --- |
| A1 · Installation and trust | Launch from Start, connect with a trusted CA, open `rowquill_demo.orders` and reject a wrong hostname or CA. |
| A2 · Session isolation | A temporary table is private to its console. Cancelling one query leaves the second console usable. |
| A3 · SQL selection | Comments and dollar quotes preserve statement boundaries. Error markers align after multi-unit characters. |
| A4 · Large results | The [100,000-row query](../../tests/fixtures/postgres/large-result.sql) loads 10,000 rows with a truncation warning. Verify CSV column order, filters, NULL marker, formula handling and exact bigint values through the native picker. |
| A5 · Restore | Reopen the upgraded workspace and check drafts, selection, layout, history opt-out and absence of fixture passwords in storage and logs. |
| A6 · First use | At least four of five participants connect, open a table, query and export CSV in five minutes. Record a keyboard-only pass. |
| A7 · Grid conflicts | Stage two edits on a composite key. Change the second row externally. The batch rolls back and preserves both edits. An interrupted commit reports an unknown outcome. |
| A8 · SQL tools | Stop a three-statement script at the failing second statement. Inspect completion, parameter prompts, production warnings, read-only behavior and Explain analyze confirmation. |
| A9 · SSH and accessibility | Check trusted and changed host keys, tunnel loss, TLS, Vietnamese input with a real IME, accent-insensitive search, keyboard focus and Narrator. Test both themes, reduced motion and the minimum window size. |

Repeat representative table edits, foreign key navigation, cancellation, result comparison and plan saving against each supported engine. Verify that production labels follow the active connection and that read-only profiles block imports.

## A10 · Windows performance

Use Windows 11 with four physical cores, 16 GB RAM, SSD and local PostgreSQL. Close other RowQuill windows. Run 20 new processes per configuration. The first run reuses an isolated WebView2 profile. The second creates a fresh profile for each launch. `-WorkspaceSchema 3` selects the seeded input schema before migration.

```powershell
./scripts/bench-windows.ps1 -Executable $exe -FixtureUrl $fixtureUrl -FixtureCa $ca -Iterations 20 -WorkspaceSchema 3 -DisposableWorkspace
./scripts/bench-windows.ps1 -Executable $exe -FixtureUrl $fixtureUrl -FixtureCa $ca -Iterations 20 -WorkspaceSchema 3 -DisposableWorkspace -FreshWebViewProfile
```

Keep the raw samples, host details and WebView2 version. Report p95 for startup to editor (≤ 2,500 ms), first batch to first row paint (≤ 300 ms) and scroll frame time (≤ 25 ms). Record `firstRowReadable` separately. Identify runs on different hardware as pilots.

## Publish and verify

- [ ] Attach the reviewed packages and their SHA-256 files to the matching tag. State the platform, architecture, signing status, known issues and migration requirements.
- [ ] Download the published files and compare their hashes with the reviewed candidates. Verify signatures for signed packages.
- [ ] Update the [README](../../README.md), [installation guide](../getting-started.md) and [Vietnamese guide](../getting-started.vi.md). Check that download links resolve to the intended tag, especially for prereleases.

Previous pilot results and retired project plans are available in the [documentation at the preview.3 tag](https://github.com/HienNguyen0205/RowQuill/tree/v1.0.0-preview.3/docs).
