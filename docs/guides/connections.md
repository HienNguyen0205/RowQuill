# Connections and storage

[Documentation](../README.md) · [First query](../getting-started.md#connect-and-run) · [Troubleshooting](../troubleshooting.md)

## Create a profile

Choose **New connection**. Give each profile a distinct name, select the environment and check the target before saving. The environment marker reflects the setting you choose.

| Engine | Details to supply |
| --- | --- |
| PostgreSQL | Host, port, database, role and password, or [Entra sign-in](entra.md) for Azure PostgreSQL |
| MySQL | Host, port, database, user and password |
| SQLite | An existing SQLite database file. Choose **Open database file read-only** to prevent writes through this connection. |

Run **Test connection** before saving. A successful test checks connectivity and authentication. Your account still needs permission for each operation.

### TLS and SSH

PostgreSQL and MySQL verify the server hostname and trust chain by default. Connect with the name in the server certificate. For a private CA, use **Choose CA certificate** and select the trusted PEM file.

For PostgreSQL password connections through a bastion, enable **SSH tunnel**. Supply the SSH host, user, a trusted `known_hosts` file and a password or private key. Keep the original database hostname in the connection so TLS can verify it through the tunnel. **Remember SSH credential** stores the SSH password or passphrase separately from the database password.

## Choose the right safeguard

| Control | Scope | Behavior |
| --- | --- | --- |
| **Production** environment | Profile | Starts locked. Writes need a timed unlock, and risky or previewable SQL needs a review. |
| **Read only** in the toolbar | One console | Keeps SQL editable and runs only statements recognized as reads. The preference stays with the tab. |
| **Open table data read-only** | Profile | Disables grid writes and data imports. Check the console mode separately. |
| **Open database file read-only** | SQLite connection | Opens the database file for reading. |
| Database permissions | Server role | Restrict what the account may do across clients. Use a read-only role for reporting. |

### Verify the target

Open **Settings → Connection safety** and choose **Test target**, then **Trust tested target**. RowQuill remembers the connection details and, when available, the identifier of the PostgreSQL cluster, MySQL server or SQLite file. **Limited verification** means the identifier could not be read.

If a later connection reaches a different target, RowQuill refuses to open it and lists what changed. Test and trust the new target only if you expected the change.

### Unlock production

Production connections start locked. Queries that only read still run, in a read-only transaction on PostgreSQL and MySQL. To write, verify the target, select the lock beside the **Production** label, type the connection name and choose 5, 10 or 15 minutes. The remaining time is shown in every tab that uses the connection. **Lock now** ends it early.

The unlock applies to SQL, table edits, imports and the debugger. It ends when the time is up, when RowQuill restarts, when the computer sleeps, or when the target or its safety settings change. Staged table edits stay. RowQuill checks the unlock again before each statement and before its own commits. **ROLLBACK** always works. Reading inside an open PostgreSQL or MySQL transaction needs the unlock, because the server cannot make that transaction read-only.

Production `EXPLAIN ANALYZE` of a write is refused. Type it in the console to review it like any other write. A reviewed script stops before the next statement if the schema changes, including a change made by an earlier statement. Review and run the remaining SQL separately.

Changing a connection to or from **Production** asks for its name.

### Review a write

Production prompts cover `UPDATE` and `DELETE` without `WHERE`, `DROP`, `TRUNCATE`, `ALTER TABLE … DROP COLUMN` and SQL RowQuill cannot reliably classify. **Run statement** checks the selection or statement at the cursor. **Run entire SQL script** checks the whole script. A broad filter such as `WHERE 1 = 1` can still affect every row.

Use **SQL tools → Preview write impact** to review a single-table `UPDATE` or `DELETE`. Production opens this review automatically for supported statements. The review reads on the console session, counts up to 10,001 matches and shows up to 50 sample rows. Triggers, cascades, automatic columns, unsupported expressions and permission or timeout failures can limit the preview. Review work expires within 60 seconds or when the production unlock ends, whichever comes first.

Set the affected rows threshold in the profile's safety settings. Production starts at 100 rows. The guard asks for confirmation when a write exceeds the threshold or its match count cannot be verified. Data can change between the preview read and execution. RowQuill reports the database's affected row count after running the SQL.

Finish any open transaction before changing console modes. RowQuill reconnects on the next execution, so temporary objects and session settings may disappear. It manages read-only transactions for PostgreSQL and MySQL.

### Query time limit

Set **Query timeout (seconds)** in the profile to a whole number between 10 and 86,400. The default is 120 seconds. The run toolbar counts down the time available once execution starts. A script shares one limit across all its statements. **Connection timeout (seconds)** controls opening the database connection.

Finish open transactions before changing the query timeout. The next run opens a session with the new limit. RowQuill reports an expired deadline separately from manual cancellation. A timed-out server query can close its session. SQLite can keep the session when the driver confirms the outcome.

### Transaction timeline and idle warnings

Open **Transaction timeline** below the run toolbar to see the latest 200 events for that console session. Each event shows the operation, outcome, database transaction state and elapsed time. The timeline shows savepoint operations and implicit transaction ends. If the database did not confirm a commit, verify its state before trying again. A new session starts a new timeline.

An open or failed transaction can trigger a warning once the console has been idle for five minutes. Set **Idle transaction warning (minutes)** in the connection safety settings to a value between 1 and 60. The warning follows the session while you work on other tabs and clears when the transaction ends or the session closes. Use **Return to console** to review the transaction or **Snooze once** to postpone the warning by one interval.

### Data masking

In **Connection safety**, enable **Data masking** and add rules by result column name or by schema, table and column. Mask a whole value or reveal the last four characters of longer values. Tokens and credentials always use the full mask. A masked value displays as `••••`, and SQL `NULL` remains distinct in unmasked cells.

The console masks results with unknown origins when strict masking is enabled or the profile has a table-specific rule. Browse a base table to view its unmasked columns. Masked columns are excluded from comparison and statistics. Cross-source joins require unmasked join keys. Grid editing, reference navigation and SQL INSERT exports of masked values are disabled.

Changing the policy clears open results and pins and cancels affected exports. Turning masking on or changing its rules also hides the connection's saved history and plans, and its drafts after the next start. They stay on disk. In **Connection safety**, choose **Show hidden SQL** to bring them back or **Delete hidden SQL** to remove them. While masking is on, SQL you run is not added to query history.

Execution plans, server activity, data comparison, imports and the debugger are unavailable while masking is on. Files and clipboard contents exported before the change remain available. Use database permissions to control SQL access to the underlying data.

### Local audit log

Turn on **Record local audit events** in **Connection safety** to record writes, refused writes, reviews and unlocks. Open **Tools → Local audit log** to filter, export or clear them. Each event holds the time, engine, operation, outcome, duration and row count. SQL, object names, parameter values and row data are not recorded.

RowQuill keeps up to 10,000 events for 30 days. If it cannot save the start of a write, the write is blocked. **Unknown** means the result never arrived, for example after a crash. Check the database before repeating the write. Clearing query history does not clear the audit log.

## Local data

The application data folder contains `workspace.sqlite` with profiles, drafts, layout, history, parameter presets, query templates, saved plans, safety settings and audit events. Quit RowQuill before copying the folder. Back up external SQL files and the databases separately.

| Platform | Default data folder | Remembered credentials |
| --- | --- | --- |
| Windows | `%LOCALAPPDATA%\com.rowquill.desktop` | Windows Credential Manager |
| macOS | `~/Library/Application Support/com.rowquill.desktop` | Keychain |
| Ubuntu | `$XDG_DATA_HOME/com.rowquill.desktop`, normally `~/.local/share/com.rowquill.desktop` | Memory until exit |

**Treat workspace backups as sensitive.** SQL, parameter presets and saved plans are stored unencrypted and may include filter values. Disable query history in the profile when appropriate. Unsaved drafts can still persist. Remembered query parameters use local webview storage on the device, separate from the credential store. Leave the remember option off for sensitive inputs.

[Run SQL](sql.md) · [Review grid changes](tables.md#review-edits)
