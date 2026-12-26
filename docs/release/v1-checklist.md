# Rowquill v1 · Windows acceptance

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

Seed `tests/fixtures/postgres/acceptance.sql` in a disposable database. Run `npm run test:pg` separately against PostgreSQL 16, 17 and 18. Supply the loopback TLS URL and fixture CA to include the SSH tests. CI archives the MSI and SHA-256 digest, the Playwright JUnit report and one Rust test log per PostgreSQL version. [Rowquill CI runs](https://github.com/HienNguyen0205/RowQuill/actions/workflows/ci.yml)

The Windows smoke script takes the executable extracted from the candidate MSI, a disposable localhost fixture URL, its CA file and the `psql.exe` path. It creates its own workspace, seeds the database fixture and exercises real WebView2, Tauri IPC and the Windows CSV picker.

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
