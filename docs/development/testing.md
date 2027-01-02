# Testing

[Developer guide](README.md) · [CI workflow](../../.github/workflows/ci.yml) · [Release checklist](releasing.md)

Run the commands from the repository root after `npm ci`. Use disposable databases for integration tests. The suites create and change test objects.

## Local checks

```sh
npm run check
npm run build
npx playwright install chromium
npm run test:e2e
```

`npm run check` runs TypeScript and Vitest. Playwright exercises UI workflows with the browser fixture. Verify changes to native dialogs, credential handling and packaging in a desktop build as well.

```sh
cargo fmt --manifest-path src-tauri/Cargo.toml --check
cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --locked --no-default-features --manifest-path src-tauri/Cargo.toml --lib --test sql_span --test ipc_contract --test workspace --test engines
```

The Rust command includes temporary SQLite coverage. CI also checks the Rust dependencies with `cargo audit --file src-tauri/Cargo.lock`. Install the command with `cargo install cargo-audit --locked`. The Windows CI job adds desktop-specific checks and additional suites for SQL assistance, export, schema comparison, operations, cross-source queries and enterprise authentication.

## PostgreSQL

Run against PostgreSQL 16, 17 and 18 separately. Set `ROWQUILL_TEST_PG_URL` to the test database and run `npm run test:pg`. The role also needs permission to create roles and tables in `public` for the library tests. The [PostgreSQL fixture](../../tests/fixtures/postgres/start-ci.sh) shows the CI setup.

```sh
cargo test --locked --no-default-features --manifest-path src-tauri/Cargo.toml --lib -- --ignored postgres_
```

These tests include a backup and restore. Set `ROWQUILL_TEST_PG_BIN` to a folder with `pg_dump` and `pg_restore` of the same major version as the server.

For TLS and SSH coverage, also set the following environment variables.

| Variable | Value |
| --- | --- |
| `ROWQUILL_TEST_PG_TLS_URL` | PostgreSQL URL using `localhost`. The fixture must accept IPv4 loopback connections. |
| `ROWQUILL_TEST_PG_CA` | Path to the PEM CA for a certificate covering only `localhost` |
| `ROWQUILL_REQUIRE_TLS_FIXTURE` | `1` to require the TLS fixture |

For [PL/pgSQL debugging](../guides/debugger.md), see the [extension setup](../../tests/fixtures/postgres/enable-debugger-ci.sh). Set `ROWQUILL_DEBUGGER_PG_URL` to a disposable database with permission to create roles and schemas.

```sh
cargo test --locked --no-default-features --manifest-path src-tauri/Cargo.toml --test plpgsql_debugger -- --ignored
```

Verify breakpoints, stepping, variables, permissions, rollback and cleanup. The browser suite also checks keyboard navigation and focus restoration.

## MySQL and SQLite

Use a disposable MySQL 8.4 server on loopback with the `rowquill` user and schema. Set `ROWQUILL_TEST_MYSQL_PORT`, `ROWQUILL_TEST_MYSQL_CA` and `ROWQUILL_TEST_MYSQL_PASSWORD`. Set `ROWQUILL_TEST_MYSQL_BIN` to a folder with `mysqldump` and `mysql` of the same version as the server. The account also needs all privileges on databases named `rq_*`, which the tests create and drop. See the [MySQL fixture](../../tests/fixtures/mysql/start-ci.sh) for TLS configuration.

```sh
cargo test --locked --no-default-features --manifest-path src-tauri/Cargo.toml --test engines -- --include-ignored
cargo test --locked --no-default-features --manifest-path src-tauri/Cargo.toml --test schema_tools -- --include-ignored --skip postgres_
cargo test --locked --no-default-features --manifest-path src-tauri/Cargo.toml --lib -- --ignored mysql_
```

To test data transfer between every pair of engines, set the PostgreSQL and MySQL variables together.

```sh
cargo test --locked --no-default-features --manifest-path src-tauri/Cargo.toml --lib -- --ignored both_servers_
```

The CI workflow has separate setup for InnoDB lock visibility and a restricted MySQL user for cross-source joins. Follow those jobs for full integration coverage.

## Verify Entra on Azure

Automated tests cover sign-in states and token handling. Real permissions require a configured tenant.

Use a disposable Azure Database for PostgreSQL Flexible Server with Entra authentication enabled. Provision a test database with a readable fixture, a mapped non-admin PostgreSQL role, and a tenant-specific public client registration that can request the Azure PostgreSQL delegated scope using device-code sign-in. Use an authorized test account and network path. The signing identity is provisioned separately from this PostgreSQL client.

1. In an isolated RowQuill workspace, start sign-in, cancel with Esc, and retry. Complete the second sign-in directly in Microsoft's browser page.
2. Save the verified connection, then run `SELECT current_user, current_database();` and a read against the fixture. Confirm an attempted write is denied by the test role. If permissions were configured incorrectly, roll back the attempted write in the disposable fixture.
3. On Windows and macOS, opt in to remembered sign-in. Relaunch RowQuill and verify the first query succeeds. Clear the saved sign-in, relaunch, and verify a new sign-in is required. On Ubuntu, verify the session ends when the app closes.
4. Record the tested commit, OS, server major version, and outcomes. Keep OAuth codes, tokens and private keys out of the test record.

[Configure Entra for Azure PostgreSQL](https://learn.microsoft.com/en-us/azure/postgresql/flexible-server/security-entra-configure) · [RowQuill sign-in guide](../guides/entra.md)
