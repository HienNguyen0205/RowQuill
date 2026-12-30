# RowQuill v1 · Windows acceptance

Target Windows 11 x64 and PostgreSQL 16, 17 and 18. The [product specification](../superpowers/specs/2026-12-26-rowquill-product-spec.md) defines release sign-off. The candidate version is 1.0.0.

## Build and verify

```powershell
npm ci
npx playwright install chromium
npm run check
npm run test:e2e
cargo fmt --manifest-path src-tauri/Cargo.toml --check
cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --locked --manifest-path src-tauri/Cargo.toml --test workspace --test sql_span --test ipc_contract --test export --test sql_assist
npm run tauri build -- --bundles msi -- --locked
```

Seed `tests/fixtures/postgres/acceptance.sql` in a disposable database. Run `npm run test:pg` separately against PostgreSQL 16, 17 and 18. Supply the loopback TLS URL and fixture CA to include the SSH tests. CI archives the MSI and SHA-256 digest, the Playwright JUnit report and one Rust test log per PostgreSQL version. [RowQuill CI runs](https://github.com/HienNguyen0205/RowQuill/actions/workflows/ci.yml)

The Windows smoke script takes the executable extracted from the candidate MSI, a disposable localhost fixture URL, its CA file and the `psql.exe` path. It creates its own workspace, seeds the fixture and exercises real WebView2 and Tauri IPC. Add `--csv-picker` to open the native Save dialog. Save to the isolated path printed by the script so it can verify the actual file.

```powershell
node scripts/verify-v1-windows.mjs $exe $fixtureUrl $ca $psql --disposable
./scripts/bench-windows.ps1 -Executable $exe -FixtureUrl $fixtureUrl -FixtureCa $ca -Iterations 20 -WorkspaceSchema 3 -DisposableWorkspace
./scripts/bench-windows.ps1 -Executable $exe -FixtureUrl $fixtureUrl -FixtureCa $ca -Iterations 20 -WorkspaceSchema 3 -DisposableWorkspace -FreshWebViewProfile
```

Capture both benchmark outputs. Each sample starts a new application process. The second run also recreates the WebView2 profile each time. Run the clean installation and keyboard, IME and Narrator checks separately on Windows 11.

## Acceptance criteria

| Check | Procedure and expected result |
| --- | --- |
| A1 · Clean installation and TLS | Install the MSI on a clean Windows 11 x64 host or VM. Launch from Start, connect with the fixture CA and open `rowquill_demo.orders`. Repeat with an untrusted CA and a host that is absent from the certificate. |
| A2 · Sessions and cancel | Create a temporary table in console A, verify B cannot read it, and cancel a slow query in A while B completes its own query. |
| A3 · SQL boundaries | Run a statement containing nested comments or dollar quotes with semicolons. Select a statement with an error after an emoji and verify the caret and marker. |
| A4 · Large results and export | Run the 100,000-row fixture. Verify the 10,000-row limit, smooth scrolling and tab switching. Export filtered rows and visible columns in display order using the Windows picker. Verify the NULL marker, formula neutralization and exact bigint. |
| A5 · Migration and restore | Upgrade a version 2 SQLite workspace from the MVP. Check its profiles, history, draft, selection and layout after closing and reopening. Verify history opt-out and check for credentials in SQLite or logs. |
| A6 · First use | Observe five people who receive the fixture credentials and a goal to connect, open a table, run SQL and export CSV. At least four must finish within five minutes. Confirm a keyboard-only pass and record where people get stuck. |
| A7 · Composite key and conflicts | Stage changes to two rows of `order_lines`. Update the second row from a separate session. Apply the batch, then verify the database rolled it back and the diff still contains both changes. Verify an interrupted COMMIT reports an unknown outcome. |
| A8 · SQL tools | Run a script with a failing second statement. Verify the first result and the absence of changes from the third statement. Check CTE and alias completions, and confirm EXPLAIN ANALYZE requires explicit approval. |
| A9 · SSH, Vietnamese and IME | Verify the trusted host, changed host key, tunnel loss and PostgreSQL hostname verification. Search the Vietnamese command palette with and without accents. Repeat using a real Windows Vietnamese input method. |
| A10 · Release performance | Run 20 launches on Windows 11, four physical cores, 16 GB RAM and SSD, using local PostgreSQL. Record host and WebView2 versions, launch configuration, raw samples and p95. Startup ≤ 2,500 ms, first row ≤ 300 ms, scroll frame ≤ 25 ms. |

At 100%, 125% and 150% display scaling, verify keyboard focus, dialogs, result cells and the minimum-size layout with both themes and Narrator. Use the [MVP smoke procedures](mvp-checklist.md) for native file picker and performance commands.

## Candidate verification

The development host ran Windows 11 Pro build 26300, Intel Core i5-10300H with four physical cores, 23.8 GiB of physical memory, WebView2 159.0.4402.78 and PostgreSQL 16.16 on localhost. The desktop checks used the executable extracted from the x64 MSI. The unsigned installer is 14.88 MiB and its SHA-256 is `811eef54ab0e47e192c0854868be9a51be1c4e643229b95269311ca95e82aaaf`.

TypeScript, 17 Vitest tests, seven Playwright tests, Rust formatting and Clippy passed. The Rust suite passed 18 tests on each of PostgreSQL 16.16, 17.12 and 18.7. The independent SQLite regression also passed for the upgrade from the MVP schema.

| Check | Evidence and remaining verification |
| --- | --- |
| A1 | Desktop accepted a trusted CA and hostname and rejected both an untrusted chain and the wrong hostname. Opening the fixture through the schema tree worked. Clean Windows 11 installation is pending. |
| A2 | Console A read its temporary table, console B could not see it, and B finished its own query after cancellation in A. |
| A3 | The desktop handled dollar quotes and comment semicolons. The error marker and caret landed on the invalid identifier in a selected statement after an emoji. |
| A4 | The packaged app capped the 100,000-row fixture at 10,000 rows and retained it through keyboard scrolling and a tab switch. Export displayed the filtered row, visible columns and custom NULL marker. Playwright covered the exact export selection and Rust covered CSV bytes and cancellation. Verification of the exact destination selected through the Windows picker is pending. |
| A5 | The desktop migrated the MVP workspace and reopened it with the unsaved SQL, history and saved layout. Rust covered selection, profile data and history opt-out. The history row count stayed unchanged during the smoke test. |
| A6 | Keyboard-driven SQL, schema browsing and grid editing passed. The five-person study and an observed end-to-end keyboard pass are pending. |
| A7 | A two-row batch on a composite key rolled back after an external change and both edits remained in the diff. PostgreSQL interruption tests verified unknown commit outcome for the toolbar, typed SQL and scripts. |
| A8 | The desktop retained the first script result, stopped before the third statement, suggested the CTE column and presented the EXPLAIN ANALYZE confirmation. |
| A9 | The three PostgreSQL versions passed trusted and changed SSH host-key checks, TLS hostname checks and tunnel loss tests. Desktop verified accent-insensitive search and simulated composition. Real Windows Vietnamese IME, Narrator and display scaling are pending. |
| A10 | Development-host pilot below. Repeat on the specified Windows 11 reference host for sign-off. |

### Performance pilot

Each sample launched a new process using a seeded version 3 workspace. The fixture queried 100,000 rows × 12 columns and the desktop grid retained 10,000 rows with a `Truncated` indicator.

| Isolated WebView2 profile | Runs | Startup p95 | First-row p95 | Scroll-frame p95 |
| --- | ---: | ---: | ---: | ---: |
| Reused across processes | 20 | 898.1 ms | 37.9 ms | 17.0 ms |
| Created for each process | 20 | 982.2 ms | 38.1 ms | 17.0 ms |

Both configurations met the numerical budgets on the development host. The local `.superpowers/v1-t13/` directory holds the full samples in `benchmark-persistent.log` and `benchmark-fresh.log`, the packaged desktop log in `native-final.log`, the PostgreSQL matrix log in `postgres-final.log` and the Playwright report in `desktop.xml`. [CI run for the packaged source](https://github.com/HienNguyen0205/RowQuill/actions/runs/51979424501)

## Dòng mực UI verification

The UI implementation is on `ui-refresh`. Edge rendered 48 screenshots across two themes, two languages and viewports of 1024 × 700 and 1360 × 900. The captures are in the local `.superpowers/ui-refresh-screenshots/` directory.

| Criterion | Result |
| --- | --- |
| U1 · Windows icon | The generated ICO contains 16, 24, 32, 48, 64 and 256 px frames. Installer, Start menu, taskbar and DPI checks are open. The MSI build stopped in `libz-sys` because the local MinGW compiler could not find `fcntl.h`. The required MSVC build environment was unavailable. |
| U2 · Environment | Edge verified Production, Local and no selected connection across consoles. Native macOS and Ubuntu checks for CSS anchor support and the static indicator are open. |
| U3 · Ink line | Edge and unit tests covered timeout, cancellation with a closed session, idle disconnect, rerun and separate tool state. |
| U4 · Results | Edge verified mouse and keyboard access during the decoration, two result sets, the 12-row limit, the readability mark and no replay after filtering or switching views. Unit tests covered rows that arrived while a viewed result was hidden. |
| U5 · Reduced motion | Edge verified query and save feedback with reduced motion and canceled running row animations when the preference changed. |
| U6 · Commands | Edge verified keyboard navigation, the Enter target, language changes in both directions and layout at the minimum window size. Windows Narrator verification is open. |
| U7 · Saved cells | Edge fixture and unit tests covered confirmation, the correct cell after reload, the static mark with reduced motion, a changed primary key and a reload error. A packaged run against PostgreSQL is open. |
| U8 · A10 | `firstRowReadable` is recorded separately from A10. The 20-run Windows release benchmark is open. The development machine has 4 physical cores and 23.8 GiB of RAM. |
| U9 · Checks | TypeScript, Vite build, 38 unit tests and 46 Edge end-to-end tests passed. |
| U10 · Contrast | The Run label and shortcut passed 4.5:1 in all 16 combinations of environment, theme and hover state in Edge. |

Release sign-off remains open for the clean Windows 11 installation, the native CSV destination check, the first-use study, the reference-host benchmarks and the Windows IME, Narrator and display-scaling checks.
