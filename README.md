# Rowquill

Rowquill is a Windows desktop SQL workspace for PostgreSQL 16–18. Rust owns database connections, credentials, catalog metadata, statement boundaries, session state, result streaming, transactional table edits, CSV export and workspace storage.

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
| `F1` | Open Rowquill help |
| `Ctrl+Enter` | Run the SQL selection or statement at the cursor |
| `Ctrl+Shift+Enter` | Run the entire script and keep each statement result |
| `Ctrl+Shift+F2` | Cancel this console's query |
| `F6` / `Shift+F6` | Switch workspace panels |
| `Ctrl+Shift+P` | Open the command palette |
| `Ctrl+P` / `F12` | Search a selected schema or find the object under the SQL cursor |
| `Ctrl+Space` | Suggest SQL keywords, columns, aliases and CTEs in scope |
| `Ctrl+Alt+L` | Format SQL |
| `Ctrl+Shift+F` | Search SQL in open tabs |
| `Ctrl+Alt+H` | Open query history |
| `Ctrl+T` | Open a new console using the selected connection |
| `Ctrl+O` / `Ctrl+S` | Open or save a SQL file |
| `Ctrl+B` | Show or hide connections |

Press `Enter` on a table to browse it with server-side filters, sorting and paging. In the table grid, `F2` stages a cell edit and `Delete` stages a row removal. Choose **Review changes** to inspect and apply the batch in one transaction. **Open data preview** in the explorer context menu opens the read-only SQL preview with CSV export.

Use **SQL tools** for scripts and execution plans. **Explain analyze** requires confirmation before PostgreSQL runs the statement. The command palette also finds recent SQL and saved snippets. **Keyboard shortcuts** edits the keymap, and **Toggle side-by-side SQL tab** opens a comparison pane. Activate the companion tab to edit or run its SQL.

In connection settings, **SSH tunnel** accepts a password or private key and a trusted `known_hosts` file. PostgreSQL TLS verifies the original database hostname over the tunnel. Store an SSH password or passphrase in Windows Credential Manager with **Remember SSH credential**. Use **Open table data read-only** to disable grid edits for a profile. Select **Tiếng Việt** in the toolbar for Vietnamese commands and connection tools.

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

[v1 acceptance checklist](docs/release/v1-checklist.md) · [Rowquill 1.0.0 release notes](docs/release/v1.0.0.md)
