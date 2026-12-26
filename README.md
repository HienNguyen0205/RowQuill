# Rowquill

Rowquill is a Windows desktop SQL workspace for PostgreSQL 16–18. The MVP includes a schema explorer, a Monaco SQL console, virtualized query results, CSV export, query history and restored drafts. Rust owns connections, credentials, catalog, SQL statement boundaries, session state, result streaming, CSV export and workspace storage.

## Run on Windows

Install Node.js 24, stable Rust, the Visual Studio C++ Build Tools and WebView2. From the repository root, run:

```powershell
npm ci
npm run tauri dev
```

Choose **New connection**, enter the PostgreSQL connection details, test them and save the profile. TLS verifies the hostname and trust chain by default. For a server with a private CA, use **Choose CA certificate** to select its PEM certificate. Enable **Remember password** to store the credential in Windows Credential Manager.

When Rowquill sends a cancellation request to PostgreSQL, it closes that session after the run. The next execution opens a fresh session, so recreate any temporary tables or session settings you still need.

| Shortcut | Action |
| --- | --- |
| `Ctrl+Enter` | Run the SQL selection or statement at the cursor |
| `Ctrl+Shift+F2` | Cancel this console's query |
| `F6` / `Shift+F6` | Switch workspace panels |
| `Ctrl+Shift+P` | Open the command palette |
| `Ctrl+P` | Find a database object in loaded schemas |
| `Ctrl+Space` | Suggest PostgreSQL keywords and loaded database objects |
| `Ctrl+Alt+H` | Open query history |
| `Ctrl+T` | Open a new console using the selected connection |
| `Ctrl+O` / `Ctrl+S` | Open or save a SQL file |
| `Ctrl+B` | Show or hide connections |

Use arrows to browse the schema tree and Enter to open a table preview. In the result grid, use arrows to move, Shift with arrows to extend the selection, Enter to inspect a cell and `Ctrl+C` to copy TSV. CSV export follows the currently filtered and sorted rows and visible columns. Disable **Save query history for this connection** to stop recording subsequent queries on that profile.

## Verify

```powershell
npm run check
npm run build
npm run test:e2e
cargo test --locked --no-default-features --manifest-path src-tauri/Cargo.toml --test sql_span --test ipc_contract
```

For database tests, set `ROWQUILL_TEST_PG_URL` to a disposable PostgreSQL database, then run `npm run test:pg`. To exercise certificate verification, also set `ROWQUILL_TEST_PG_TLS_URL` with hostname `localhost`, `ROWQUILL_TEST_PG_CA` to the PEM CA file and `ROWQUILL_REQUIRE_TLS_FIXTURE=1`. The TLS test expects the server certificate to cover `localhost` only and the server to accept local IPv4 connections.

[Product specification](docs/superpowers/specs/2026-12-26-rowquill-product-spec.md) · [Implementation plan](docs/superpowers/plans/2026-12-26-rowquill-implementation-plan.md)

[Windows installation and acceptance checklist](docs/release/mvp-checklist.md)
