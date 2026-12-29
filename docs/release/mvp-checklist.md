# RowQuill PostgreSQL MVP · Windows acceptance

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
- For A10, use the reference Windows 11 host with four physical cores, 16 GB RAM, SSD and local PostgreSQL. Close other RowQuill windows on the disposable test host. Each sample starts a new process with a seeded, isolated workspace. The default run keeps its isolated WebView profile between samples. Run again with `-FreshWebViewProfile` to measure the cost of creating a WebView profile on every launch. WebView debugging is temporary and bound to loopback. Pass a passwordless, loopback-only PostgreSQL fixture and its CA.

```powershell
./scripts/bench-windows.ps1 -Executable 'C:/Program Files/RowQuill/rowquill.exe' -FixtureUrl 'postgres://rowquill@localhost:54329/postgres' -FixtureCa 'C:/fixture/ca.pem' -DisposableWorkspace
```

Keep the benchmark JSON from 20 runs. Required p95 is startup to editor ≤ 2,500 ms, batch emission to first row paint ≤ 300 ms, and scrolling frame time ≤ 25 ms. Attach the 16/17/18 matrix, native smoke report, first-use notes and performance report before signing off on release.

## Development-host evidence

Tested RowQuill 0.1.0 from an administratively extracted x64 MSI on Windows 11 Pro build 26300, with an Intel Core i5-10300H (four physical cores), approximately 24 GiB RAM, WebView2 159.0.4402.78 and local PostgreSQL 16. The fixture requests 100,000 rows × 12 columns. The grid caps loaded rows at 10,000 and shows `Truncated`.

| Sample configuration | Runs | Startup p95 | First-row p95 | Scroll-frame p95 |
| --- | ---: | ---: | ---: | ---: |
| New process, shared isolated WebView profile | 20 | 2,378.6 ms | 72.3 ms | 16.8 ms |
| New process, new WebView profile per run | 20 | 3,010.6 ms | 98.6 ms | 16.8 ms |

An earlier 20-run pilot with fresh WebView profiles measured 3,625.2 ms for startup p95. Both fresh-profile runs exceeded the 2,500 ms startup budget.

The native smoke opened the PostgreSQL `orders` fixture with the keyboard, showed a read-only preview, and preserved `9223372036854775807` in a grid cell. A native close and restart restored the active tab, unsaved SQL, pane width and theme. The persisted snapshot also contained the editor selection.

The reference-host benchmark, clean Windows installation, display and Narrator checks, and five-person first-use study are pending release checks.
