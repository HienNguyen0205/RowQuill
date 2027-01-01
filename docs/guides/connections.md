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
| **Production** environment | Profile | Requests confirmation for risky console SQL before execution. |
| **Read only** in the toolbar | One console | Keeps SQL editable and runs only statements recognized as reads. The preference stays with the tab. |
| **Open table data read-only** | Profile | Disables grid writes and data imports. Check the console mode separately. |
| **Open database file read-only** | SQLite connection | Opens the database file for reading. |
| Database permissions | Server role | Restrict what the account may do across clients. Use a read-only role for reporting. |

Production prompts cover `UPDATE` and `DELETE` without `WHERE`, `DROP`, `TRUNCATE`, `ALTER TABLE … DROP COLUMN` and SQL RowQuill cannot reliably classify. **Run statement** checks the selection or statement at the cursor. **Run entire SQL script** checks the whole script. A broad filter such as `WHERE 1 = 1` can still affect every row.

Finish any open transaction before changing console modes. RowQuill reconnects on the next execution, so temporary objects and session settings may disappear. It manages read-only transactions for PostgreSQL and MySQL.

## Local data

The application data folder contains `workspace.sqlite` with profiles, drafts, layout, history, parameter presets, query templates and saved plans. Quit RowQuill before copying the folder. Back up external SQL files and the databases separately.

| Platform | Default data folder | Remembered credentials |
| --- | --- | --- |
| Windows | `%LOCALAPPDATA%\com.rowquill.desktop` | Windows Credential Manager |
| macOS | `~/Library/Application Support/com.rowquill.desktop` | Keychain |
| Ubuntu | `$XDG_DATA_HOME/com.rowquill.desktop`, normally `~/.local/share/com.rowquill.desktop` | Memory until exit |

**Treat workspace backups as sensitive.** SQL, parameter presets and saved plans are stored unencrypted and may include filter values. Disable query history in the profile when appropriate. Unsaved drafts can still persist. Remembered query parameters use local webview storage on the device, separate from the credential store. Leave the remember option off for sensitive inputs.

[Run SQL](sql.md) · [Review grid changes](tables.md#review-edits)
