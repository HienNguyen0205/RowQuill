# Rowquill PostgreSQL MVP · Windows acceptance

## Build and stage

On Windows 11 x64 with stable Rust, the MSVC target, Visual Studio C++ Build Tools, Node.js 24 and WebView2 installed:

```powershell
npm ci
npx playwright install chromium
npm run check
npm run test:e2e
cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
npm run tauri build -- --bundles msi -- --locked
```

Stage the `.msi` from `src-tauri/target/release/bundle/msi`. Use a clean Windows 11 x64 machine or a fresh VM snapshot, a standard app account, and a disposable PostgreSQL database seeded with `tests/fixtures/postgres/acceptance.sql`. Record the MSI hash, OS build, WebView2 version, PostgreSQL version, and evidence for each check.

## Native smoke

| Check | Procedure and expected observation |
| --- | --- |
| A1 · Install and connect | Start from the Start menu. Choose the fixture CA in New connection, test and save, expand `rowquill_demo`, and open `orders`. Repeat with wrong hostname and wrong CA. Both fail clearly. Reopen with a remembered test password. |
| A2 · Sessions | Create a temporary table in console A. Select from it in A and verify B cannot see it. Run `SELECT pg_sleep(15)` in A, then run a statement in B and cancel A. Verify B completes. |
| A3 · SQL boundaries | Run a statement containing dollar-quoted text and a semicolon in a comment. Run a selection with an error after an emoji and confirm the editor marker. |
| A4 · Grid and export | Run `tests/fixtures/postgres/large-result.sql`. Confirm 10,000 loaded and `Truncated`, scroll in both directions, and swap tabs. Filter and sort the acceptance fixture, hide a column, then use the native CSV picker. Check export order, null marker, formula handling and the exact bigint. |
| A5 · Restore and history | Change pane sizes and theme, create an unsaved draft, quit and open again. Verify draft, selection, layout and disconnected session. Disable history on the fixture profile, run SQL and verify that no new history entry appears. Look for fixture-password leakage in SQLite and app logs. |
| Access and display | Repeat in both themes with only the keyboard and with Narrator. At 100%, 125% and 150%, check tree rows, dialogs, grid focus, editor caret and the minimum-size layout. |

## Release gates

- For A6, watch five people use the same packaged version. Give each person fixture credentials and the goal to connect, open `orders`, run a statement and export CSV. Start the timer when the window is ready. Record time, requests for help and unfinished steps. At least four must finish within five minutes. Verify one equivalent keyboard-only pass.
- For A10, use the reference Windows 11 host with four physical cores, 16 GB RAM, SSD and local PostgreSQL. Close other Rowquill windows on the disposable test host. The benchmark seeds an isolated workspace and temporarily enables WebView debugging on loopback. Pass a passwordless, loopback-only PostgreSQL fixture and its CA.

```powershell
./scripts/bench-windows.ps1 -Executable 'C:/Program Files/Rowquill/rowquill.exe' -FixtureUrl 'postgres://rowquill@localhost:54329/postgres' -FixtureCa 'C:/fixture/ca.pem' -DisposableWorkspace
```

Keep the benchmark JSON from 20 runs. Required p95 is startup to editor ≤ 2,500 ms, batch emission to first row paint ≤ 300 ms, and scrolling frame time ≤ 25 ms. Attach the 16/17/18 matrix, native smoke report, first-use notes and performance report before signing off on release.

## Development-host evidence

Two smoke runs from an administratively extracted MSI on Windows 11 Pro with four physical cores and approximately 24 GiB RAM reached the editor in 5,961 ms and 2,281 ms. First-row times were 72.5 ms and 48.1 ms, and the combined scrolling frame p95 was 16.9 ms. The slower start spent about 4,539 ms before WebView navigation. These runs exercised the native PostgreSQL query and renderer. The reference-host benchmark, clean installation and first-use study are separate release checks.
