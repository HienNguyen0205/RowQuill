# RowQuill

RowQuill is a desktop SQL workspace for PostgreSQL 16–18, MySQL 8.4 and SQLite 3. Windows is the primary platform, with macOS and Ubuntu package previews in CI. Rust owns database connections, credentials, catalog metadata, statement boundaries, session state, result streaming, transactional table edits, CSV export and workspace storage.

## Install on macOS and Ubuntu

Download the macOS or Linux x64 artifact from a passing RowQuill CI run. The artifact includes the package and its SHA-256 checksum.

- **macOS 15**. Choose the artifact for your Mac, `macos` for Apple silicon or `macos-intel` for Intel. Extract `RowQuill.app.tar.gz`, move **RowQuill.app** to **Applications**, and open it. These CI previews are distributed without Apple Developer ID notarization. RowQuill stores remembered credentials in your macOS Keychain.
- **Ubuntu 24.04 x64**. Install the downloaded `.deb` with `sudo apt install ./<filename>.deb` and open RowQuill from the applications menu. RowQuill keeps passwords in memory until the application exits.

For a local build, install Node.js 24, stable Rust and the Tauri prerequisites, then run `npm ci` and `npm run tauri build -- -- --locked` from the repository root. [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/)

On macOS, use `Cmd` in place of `Ctrl` for the main SQL and workspace shortcuts below. Use `Cmd+Shift+H` for query history, `Cmd+Shift+D` to debug the selected routine, and `Cmd+I` for SQL completion. The command palette and **Keyboard shortcuts** display the current bindings. [macOS keyboard shortcuts](https://support.apple.com/en-us/102650)

## Run on Windows

Install Node.js 24, stable Rust, the Visual Studio C++ Build Tools and WebView2. From the repository root, run:

```powershell
npm ci
npm run tauri dev
```

Choose **New connection** and select the engine. Enter server details for PostgreSQL or MySQL, or select an existing database file for SQLite. **Test connection** validates the configuration before you save. Server profiles verify the TLS hostname and trust chain by default. Use **Choose CA certificate** for a private CA and **Remember password** to store the credential in Windows Credential Manager.

All three engines can run scripts of up to 200 statements. Execution stops at the first error. Earlier writes may persist unless you manage the transaction explicitly. MySQL supports single statements such as `CREATE PROCEDURE`. Client commands such as `DELIMITER` and `mysqldump` files are unsupported.

PostgreSQL and MySQL cancellations close the affected session. The next execution opens a fresh session. SQLite interrupts the running query and normally keeps the session open.

On production connections, RowQuill asks before running `UPDATE` or `DELETE` without a `WHERE` clause, `DROP`, `TRUNCATE`, `ALTER TABLE … DROP COLUMN`, or SQL it cannot reliably check. The confirmation covers the selected statement or the entire script, depending on the run command.

Use **Read only** in the console toolbar to restrict that tab to statements that RowQuill can confirm as reads while keeping the editor editable. Switching modes reconnects the console on its next run. RowQuill saves the mode with the tab and manages read-only transactions for PostgreSQL and MySQL.

| Shortcut | Action |
| --- | --- |
| `F1` | Open RowQuill help |
| `Ctrl+Enter` | Run the SQL selection or statement at the cursor |
| `Ctrl+Shift+Enter` | Run the entire script and keep each statement result |
| `Ctrl+Shift+F2` | Cancel this console's query |
| `F6` / `Shift+F6` | Switch workspace panels |
| `Ctrl+Shift+P` | Open the command palette |
| `Alt+Enter` | Inspect the current SQL statement |
| `Ctrl+Alt+R` | Preview a PostgreSQL alias or CTE rename |
| `Ctrl+Alt+G` | Review SQL file changes in a local Git working tree |
| `Ctrl+Alt+A` | Inspect PostgreSQL or MySQL sessions and lock waits |
| `Ctrl+Alt+J` | Preview and join data from two saved connections |
| `Ctrl+Alt+D` | Open the debugger for the selected PostgreSQL routine in the explorer |
| `Ctrl+P` / `F12` | Search a selected schema or find the object under the SQL cursor |
| `Ctrl+Space` | Suggest SQL keywords, columns, aliases and CTEs in scope |
| `Ctrl+Alt+L` | Format SQL |
| `Ctrl+Shift+F` | Search SQL in open tabs |
| `Ctrl+Alt+H` | Open query history |
| `Ctrl+T` | Open a new console using the selected connection |
| `Ctrl+O` / `Ctrl+S` | Open or save a SQL file |
| `Ctrl+B` | Show or hide connections |

Press `Enter` on a table to browse it with filters, sorting and paging. In PostgreSQL, MySQL and SQLite, `F2` stages a cell edit, `Delete` stages a row removal, and **Review changes** applies up to 200 changes in one transaction. A conflict rolls back the entire batch. MySQL requires an InnoDB base table with a supported primary key. SQLite requires a writable file and an ordinary table with an accessible `rowid`. Binary cells are read-only. **Open data preview** in the explorer context menu opens the read-only SQL preview.

In a table grid, click the arrow next to a foreign key such as `customer_id` or select the cell and press `F4`. The referenced table opens in a new tab filtered by every column in the key. **Clear filter** shows the full table.

Use a named value such as `SELECT * FROM orders WHERE customer_id = :customer_id;` to prompt for a value when running SQL. Repeated names share one value. Each `?` also prompts, in order, as `?1`, `?2` and so on. In PostgreSQL, a `?` after a column or value stays an operator, as in `data ? 'key'`. **Auto** recognises numbers such as `42` and keeps strings such as `007` as text. Choose **Text**, **Number**, or **NULL** to set the type explicitly. RowQuill remembers values on the device for that connection when **Remember values on this device for this connection** is checked. The box starts unchecked when the SQL mentions a password. Values for `?` are only reused for the same SQL. Saved SQL and query history retain the parameter names.

Use **Pin result** to keep one result set in the tab, even when switching connections. **Compare** matches loaded rows by a shared column or compares whole rows including duplicate counts. Row order is ignored. You can copy pinned cells. File export requires the live result. Unpinning, closing the tab or quitting the app discards the snapshot.

Use **Copy as** to copy selected cells as SQL INSERT, JSON, or a Markdown table. **Export results** saves the currently shown rows and columns, including the current page in a table tab. Query results also offer CSV. For SQL INSERT, choose a dialect and enter the destination table. JSON and SQL exports preserve the grid's non-NULL values as text. For MySQL and SQLite results, SQL INSERT writes binary values as bytes and refuses values larger than 64 KiB.

Use **SQL tools** for scripts and execution plans on all three engines. SQLite shows a tree without costs. **Explain analyze** requires confirmation before PostgreSQL or MySQL runs the statement. For a single-table MySQL UPDATE or DELETE, use **Explain** to see a flat plan. The command palette also finds recent SQL and saved snippets. **Keyboard shortcuts** edits the keymap, and **Toggle side-by-side SQL tab** opens a comparison pane. Activate the companion tab to edit or run its SQL.

Choose **Save plan** to keep the plan and the SQL used for Explain. **Compare with** lists saved plans from the same connection and engine. The workspace holds up to 100 plans of up to 1 MiB each. Use **Delete** to remove a selected plan. Removing a connection keeps its saved plans. SQL and plan details, including filter values, are stored unencrypted. RowQuill skips statements that mention passwords.

Opening an existing workspace upgrades it from version 3 to 4. Older RowQuill versions cannot open the upgraded workspace.

Use **Tools** to review staged and working SQL changes in a Git repository or to follow a session's lock blockers. Both panels support F5 to refresh their snapshot.

Open **Debug PL/pgSQL** from the PostgreSQL explorer. Review the SQL call and supply the arguments, then press `F9` on a source line to toggle a breakpoint, `F5` to start or continue, `F10` to step over, and `Shift+F5` to stop. The server needs `plugin_debugger` preloaded and the `pldbgapi` extension in the selected database. RowQuill rolls back the debug transaction. Sequence changes and external effects can persist. [Debugger setup and permissions](docs/superpowers/specs/rowquill-m5-debugger-spec.md)

In connection settings, **SSH tunnel** accepts a password or private key and a trusted `known_hosts` file. PostgreSQL TLS verifies the original database hostname over the tunnel. Store an SSH password or passphrase in Windows Credential Manager with **Remember SSH credential**. Use **Open table data read-only** to disable grid edits for a profile. Select **Tiếng Việt** in **Settings** in the toolbar for Vietnamese commands and connection tools.

## Verify

```powershell
npm run check
npm run build
npm run test:e2e
cargo test --locked --no-default-features --manifest-path src-tauri/Cargo.toml --test sql_span --test ipc_contract
cargo test --locked --no-default-features --manifest-path src-tauri/Cargo.toml --test engines
```

For database tests, set `ROWQUILL_TEST_PG_URL` to a disposable PostgreSQL database, then run `npm run test:pg`. To exercise certificate verification, also set `ROWQUILL_TEST_PG_TLS_URL` with hostname `localhost`, `ROWQUILL_TEST_PG_CA` to the PEM CA file and `ROWQUILL_REQUIRE_TLS_FIXTURE=1`. The TLS test expects the server certificate to cover `localhost` only and the server to accept local IPv4 connections.

The engine test uses a temporary SQLite file. For the MySQL integration scenario, run a disposable MySQL 8.4 server on loopback with schema and user `rowquill`. Set `ROWQUILL_TEST_MYSQL_PORT`, `ROWQUILL_TEST_MYSQL_CA` and `ROWQUILL_TEST_MYSQL_PASSWORD`, then append `-- --include-ignored` to the last Rust command. CI prepares the equivalent TLS fixture.

[Microsoft Entra ID setup for Azure PostgreSQL](docs/superpowers/specs/rowquill-m5-enterprise-auth-spec.md)

[Windows installation and acceptance checklist](docs/release/mvp-checklist.md)

[v1 acceptance checklist](docs/release/v1-checklist.md) · [RowQuill 1.0.0 release notes](docs/release/v1.0.0.md)
