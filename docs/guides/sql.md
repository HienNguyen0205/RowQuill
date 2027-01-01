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

## Manage a session

Cancelling a PostgreSQL or MySQL query closes that console's session. The next run reconnects. Recreate temporary objects and session settings as needed. SQLite normally interrupts the query and keeps the session open.

For a blocked PostgreSQL or MySQL query, open **Tools → Sessions and locks**. Filter the session list, follow a wait to its blocker and press `F5` to refresh. Visibility depends on account permissions.

## Work across files

- Open **Search commands** to find recent SQL, snippets and bookmarks. Use **Toggle side-by-side SQL tab** to read two files together. Activate the companion tab before editing or running its SQL.
- Use **Tools → Git workspace** on a local repository to review staged and working tree changes to SQL files. Open a file to work on it in the editor. Press `F5` to refresh the snapshot.
- In PostgreSQL, inspect the statement, preview an alias or CTE rename, or format the SQL. Review the suggested edits before applying them.

[Copy results](tables.md#copy-or-export) · [Explain and compare](compare.md#execution-plans)
