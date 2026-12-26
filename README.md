# Rowquill

Rowquill is a Windows desktop SQL workspace for PostgreSQL 16–18. The first implementation slice includes connection profiles, a Monaco SQL console and live query results. Rust owns connections, credentials, SQL statement boundaries, session state and result streaming.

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
| `Ctrl+T` | Open a new console using the selected connection |
| `Ctrl+O` / `Ctrl+S` | Open or save a SQL file |
| `Ctrl+B` | Show or hide connections |

## Verify

```powershell
npm run check
npm run build
cargo test --locked --no-default-features --manifest-path src-tauri/Cargo.toml --test sql_span --test ipc_contract
```

For database tests, set `ROWQUILL_TEST_PG_URL` to a disposable PostgreSQL database, then run `npm run test:pg`. To exercise certificate verification, also set `ROWQUILL_TEST_PG_TLS_URL` with hostname `localhost`, `ROWQUILL_TEST_PG_CA` to the PEM CA file and `ROWQUILL_REQUIRE_TLS_FIXTURE=1`. The TLS test expects the server certificate to cover `localhost` only and the server to accept local IPv4 connections.

[Product specification](docs/superpowers/specs/2026-12-26-rowquill-product-spec.md) · [Implementation plan](docs/superpowers/plans/2026-12-26-rowquill-implementation-plan.md)
