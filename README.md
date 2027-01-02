<p align="center">
  <img src="src-tauri/icons/128x128.png" width="80" height="80" alt="">
</p>

<h1 align="center">RowQuill</h1>

<p align="center">
  <strong>A desktop SQL workspace for PostgreSQL, MySQL and SQLite.</strong><br>
  Follow foreign keys, compare query results and review grid edits before you commit.
</p>

<p align="center">
  <a href="https://github.com/HienNguyen0205/RowQuill/actions/workflows/ci.yml"><img src="https://github.com/HienNguyen0205/RowQuill/actions/workflows/ci.yml/badge.svg?branch=main" alt="RowQuill CI on main"></a>
  <a href="https://github.com/HienNguyen0205/RowQuill/releases/tag/v1.0.0-preview.3"><img src="https://img.shields.io/badge/release-v1.0.0--preview.3-087f73" alt="Release v1.0.0-preview.3"></a>
</p>

<p align="center">
  <a href="https://github.com/HienNguyen0205/RowQuill/releases/download/v1.0.0-preview.3/RowQuill_1.0.0_x64_en-US.msi"><strong>Download for Windows x64</strong></a>
  · <a href="docs/getting-started.md#macos-and-ubuntu">macOS &amp; Ubuntu</a>
  · <a href="docs/getting-started.md">Quick start</a>
  · <a href="docs/README.md">Documentation</a>
  · <a href="docs/getting-started.vi.md">Tiếng Việt</a>
</p>

<p align="center">
  <sub>Unsigned Windows preview · <a href="docs/getting-started.md#windows-11-x64">Verify the download</a> · <a href="docs/getting-started.md#before-you-upgrade">Back up before upgrading</a></sub>
</p>

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/workspace-dark.png">
  <img src="docs/assets/workspace-light.png" width="100%" alt="RowQuill showing the customers and orders tables, a SQLite sales query and the twelve customers ranked by revenue">
</picture>

<p align="center">
  <sub>Customer sales in SQLite · <a href="docs/getting-started.md#try-the-sample-store">Recreate this workspace</a> · <a href="docs/examples/sales.sql">View the query</a></sub>
</p>

## Start with a question

**Which customers placed these orders?** Open `orders` in the grid and press `F4` on a `customer_id`. The customer opens in a filtered tab. Your place in the orders table stays open.

**Did a rewrite change the result?** Pin the original rows, run the new query and compare by key. If there's no shared key, compare whole rows, including duplicate counts. Save both execution plans to see how the database ran each query.

**What will change if I apply this edit?** Stage inserts, updates and deletes in the grid. Review the diff, then apply the batch in one transaction. A conflict rolls back the batch and keeps your edits available for review.

## Get started

[Install RowQuill](docs/getting-started.md) on Windows 11 x64, macOS 15 or Ubuntu 24.04. Before an upgrade, [back up the workspace](docs/getting-started.md#before-you-upgrade) so you can return to an older build if needed.

1. Choose **New connection**. Enter a server address or select an existing SQLite file.
2. Choose **Test connection**, save the profile and open a console.
3. Run the query below with **Ctrl+Enter** or **Cmd+Enter**. Enter `42` when prompted.

```sql
SELECT :customer_id AS customer_id, 'Ready' AS status;
```

You should see one row with `42` and `Ready`. [Try the sample store](docs/getting-started.md#try-the-sample-store) for a complete example without a database server.

## Choose your database

| Engine | Connection | What to know |
| --- | --- | --- |
| **PostgreSQL 16–18** | TLS, SSH tunnel or [Microsoft Entra ID](docs/guides/entra.md) on Azure | Inspect locks, refactor aliases and [debug PL/pgSQL](docs/guides/debugger.md). |
| **MySQL 8.4** | TLS | Edit eligible InnoDB tables and inspect execution plans and lock waits. |
| **SQLite 3** | Local database file | Browse offline, edit ordinary `rowid` tables and inspect query plan trees. |

All three engines support scripts, query parameters, table browsing, result comparison and saved plans. The interface is available in English and Vietnamese, with light and dark themes and [customizable shortcuts](docs/guides/shortcuts.md).

> [!TIP]
> Mark live connections as **Production** to get confirmation prompts for risky SQL. Turn on **Read only** for a console or disable grid edits in the profile. Use a database role with limited privileges for enforced access control. [How these controls work](docs/guides/connections.md#choose-the-right-safeguard)

## Explore the workspace

| I want to… | Guide |
| --- | --- |
| Run one statement, bind values or cancel a script | [SQL console](docs/guides/sql.md) |
| Follow relationships, import CSV or copy results as INSERT, JSON or Markdown | [Tables and exports](docs/guides/tables.md) |
| Filter, chart and profile results, export Excel or build a dashboard | [Data analysis](docs/guides/analytics.md) |
| Join two connections, spot schema drift or compare query plans | [Comparison tools](docs/guides/compare.md) |
| Set up a private CA, connect over SSH or locate saved data | [Connections and storage](docs/guides/connections.md) |
| Resolve a connection, editing or export problem | [Troubleshooting](docs/troubleshooting.md) |

## Run from source

RowQuill uses **Tauri 2**, **Rust**, **React**, **TypeScript** and **Monaco**. Install Node.js 24, stable Rust and the [platform prerequisites](docs/development/README.md#prerequisites), then run these commands from the repository root.

```sh
npm ci
npm run tauri dev
```

[Developer guide](docs/development/README.md) · [Test fixtures](docs/development/testing.md) · [Release checklist](docs/development/releasing.md) · [All releases](https://github.com/HienNguyen0205/RowQuill/releases)

Found a problem? [Open an issue](https://github.com/HienNguyen0205/RowQuill/issues/new) with your build, OS, database version and a minimal example. Remove credentials, private queries and customer data first.
