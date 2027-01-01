# SQL console

[Documentation](../README.md) · [Production safeguards](connections.md#choose-the-right-safeguard) · [Shortcuts](shortcuts.md)

## Run only what you intend

Check the connection shown above the editor. Each console has its own session. On macOS use `Cmd` for the shortcuts below.

| Command | Scope |
| --- | --- |
| `Ctrl+Enter` | The selected SQL, or the statement at the cursor when nothing is selected |
| `Ctrl+Shift+Enter` | The entire script, up to 200 statements, even with a selection |
| `Ctrl+Shift+F2` | Cancel the active query in this console |

Scripts run in sequence and stop at the first error. Earlier results stay available. Earlier writes may have committed. When atomicity matters, use a transaction supported by your engine and statement types. Check transaction state after a failure. If the outcome of a commit is unknown, verify the affected rows before retrying.

MySQL supports single statements such as `CREATE PROCEDURE`. Client directives such as `DELIMITER` and complete `mysqldump` files are unsupported.

## Supply parameters

In the [sample store](../getting-started.md#try-the-sample-store), run this query and enter `1`.

```sql
SELECT id, ordered_at, status
FROM orders
WHERE customer_id = :customer_id
ORDER BY ordered_at DESC;
```

- Use `:name` for a value you want to reference several times. One prompt supplies every occurrence of that name.
- Use `?` for positional values. Each occurrence gets its own prompt in order, starting at `?1`. PostgreSQL expressions such as `data ? 'key'` retain their operator.
- **Auto** treats `42` as a number and preserves `007` as text. Choose **Text**, **Number** or **NULL** to override it. Use **NULL** for a database null.

**Remember values on this device for this connection** reuses named values on that connection. Positional values are reused only for the same SQL. The checkbox starts off for SQL that mentions a password. Leave it off for secrets. Saved SQL and history keep the placeholders. A saved plan may include actual filter values.

Use **Parameter presets** in the same dialog to keep several named sets of values, such as one per customer. Choose a preset to fill the fields, review them, then continue. Presets keep their value types and belong to one connection and one exact SQL text. Each query can have up to 20. SQL or fields that look like they hold a secret cannot be saved. Removing the connection removes its presets.

## Write SQL faster

- After `JOIN table alias`, add a space or press `Ctrl+Space` to choose an `ON` condition from the foreign keys between the tables in scope. Each foreign key is listed separately. Composite keys add every column. One Undo removes the condition.
- Point at a table, alias or column to see its type, default, comment, keys and indexes. From the keyboard, press `Ctrl+K` then `Ctrl+I`. Details hidden by database permissions are marked.
- Open **Search commands → Query templates** to insert a template at the cursor or open it in a new tab. Choose the table and column for `{{table}}` and `{{column}}`. RowQuill quotes those names. Values stay as `:name` parameters. Duplicate a built-in template to edit it. Your own templates can have a group and a shortcut. Inserting a template does not run it.

## Manage a session

Cancelling a PostgreSQL or MySQL query closes that console's session. The next run reconnects. Recreate temporary objects and session settings as needed. SQLite normally interrupts the query and keeps the session open.

For a blocked PostgreSQL or MySQL query, open **Tools → Sessions and locks**. Filter the session list, follow a wait to its blocker and press `F5` to refresh. Visibility depends on account permissions.

## Work across files

- Open **Search commands** to find recent SQL, snippets and bookmarks. Use **Toggle side-by-side SQL tab** to read two files together. Activate the companion tab before editing or running its SQL.
- Use **Tools → Git workspace** on a local repository to review staged and working tree changes to SQL files. Open a file to work on it in the editor. Press `F5` to refresh the snapshot.
- In PostgreSQL, inspect the statement, preview an alias or CTE rename, or format the SQL. Review the suggested edits before applying them.

## Check and navigate SQL

- Open **Problems** to filter findings by severity, code, or statement. Use **Next problem** to jump between matching findings. The **Live SQL lint** setting applies to the workspace. For files larger than 256 KiB, use **SQL tools → Inspect SQL** to check the current statement.
- Press `Ctrl+.` or click **Quick Fix** in the editor to preview an available change. PostgreSQL can add an alias or expand a projection wildcard when it can resolve the source columns. MySQL can convert `LIMIT 5,10` to `LIMIT 10 OFFSET 5`. Review the edit, then apply it. One Undo reverses the change.
- Open **Outline** to find a statement, CTE, or routine. Filter by name, use the arrow keys to select an entry, and press `Enter` to jump to its definition.

## Return to earlier SQL

Press `Ctrl+Shift+T` to reopen the last closed SQL tab. RowQuill keeps up to 10 closed tabs, 5 MiB in total, until you quit. The SQL, selection and read-only mode return. Sessions, transactions and results do not. If the file on disk changed or cannot be verified, the tab opens as a separate recovered draft.

Open **Query history** with `Ctrl+Alt+H`, or `Cmd+Shift+H` on macOS. Filter by text, connection, status and local date. Each run shows its duration, row counts and error code. Scripts also show the outcome of each statement that ran. Select a run to open its SQL in a new tab. **Clear history** removes only the runs that match the current filters.

History keeps the newest 5,000 runs. It excludes SQL that mentions passwords and connections with history turned off. **Interrupted** means RowQuill closed before the result arrived. Check the database before repeating a write.

[Copy results](tables.md#copy-or-export) · [Explain and compare](compare.md#execution-plans)
