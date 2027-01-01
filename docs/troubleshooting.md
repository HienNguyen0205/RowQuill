# Troubleshooting

[Documentation](README.md) · [Install and upgrade](getting-started.md)

## Connection fails

| Symptom | Check first |
| --- | --- |
| TLS certificate rejected | Use the hostname on the certificate and a trusted CA. For private infrastructure, choose the CA PEM file in [connection settings](guides/connections.md#tls-and-ssh). |
| SSH host key changed | Confirm the new fingerprint with the administrator before updating the trusted `known_hosts` entry. |
| Entra sign-in succeeds but the database refuses access | Verify the tenant, exact role mapping and target database in the [Entra setup](guides/entra.md). |
| SQLite will not open | Choose an existing local database file and check file and directory permissions. For browsing, try **Open database file read-only**. |
| Ubuntu asks for credentials after restart | Credentials are session-only on Ubuntu. Sign in again. |

## SQL or editing behaves unexpectedly

- **Only one statement ran.** Use `Ctrl+Shift+Enter` (`Cmd+Shift+Enter` on macOS) for the entire script. Check the first error before repeating a script that writes data.
- **Temporary tables disappeared.** Cancelling a server query or changing console mode can replace its session. Recreate the required session state. [Session behavior](guides/sql.md#manage-a-session)
- **The editor allows typing but rejects a query.** Check **Read only** in the console. A statement that cannot be verified as a read is blocked. Confirm the target and permissions before changing mode.
- **Grid edits are unavailable.** Open the base table from the explorer, check the profile and file read-only settings and verify the [engine's row identity requirements](guides/tables.md#review-edits).
- **A commit has an unknown outcome.** Query the affected keys in a fresh session before retrying. A lost response can mean the write already succeeded.

## Rows or exports are missing

A query grid can stop loading at 10,000 rows or earlier if it hits a size limit. Check **Truncated**, hidden columns and active filters. Table grid exports cover the current page. For every row of a table use **Export full table CSV** in the explorer. [Export options](guides/tables.md#copy-or-export)

A pinned result lives only in the tab. Export the live result before closing it. For comparisons, check [input and preview limits](guides/compare.md) before interpreting a match.

## An older build cannot open the workspace

Quit RowQuill. Preserve the upgraded [data folder](guides/connections.md#local-data) separately. Reopen with a compatible build or restore your backup from before the upgrade. Do not edit SQLite's schema version manually.

## Report a reproducible problem

[Open an issue](https://github.com/HienNguyen0205/RowQuill/issues/new) with the preview tag or commit, operating system, engine version, steps, expected result and observed behavior. Include a small synthetic example. Remove passwords, tokens, hostnames, customer data and sensitive SQL. Keep workspace databases and credential files private.
