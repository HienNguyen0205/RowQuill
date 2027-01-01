# Tables and exports

[Documentation](../README.md) · [Sample database](../getting-started.md#try-the-sample-store) · [Compare tables](compare.md#table-data)

## Browse and follow keys

Expand a connection and schema in **Database explorer**. Select a table and press `Enter` to browse its data with filters, sorting and paging. Use the table's context menu for **Open data preview** if you only need a read-only SQL preview.

In a table grid, select a foreign key such as `orders.customer_id` and press `F4` or click its arrow. The referenced table opens in a new tab with a filter for every column of the key. **Clear filter** shows the full table. Return to the original tab to continue browsing.

## Review edits

1. Open the table itself. Press `F2` on an editable cell, stage a new row or press `Delete` to stage a row removal.
2. Choose **Review changes**. Check the connection, row keys and old and new values.
3. Apply up to 200 changes in one transaction. A conflict rolls back the whole batch and preserves the staged changes. Check what changed in the database before retrying.

| Engine | Requirements for edits |
| --- | --- |
| PostgreSQL | A supported base table and primary key. Composite keys are supported. |
| MySQL | An InnoDB base table with a supported primary key |
| SQLite | A writable file and an ordinary table with an accessible `rowid` |

Binary cells are read-only. A profile can also [disable grid edits](connections.md#choose-the-right-safeguard). If a commit is interrupted and its outcome is unknown, recheck the data in a fresh session before applying the batch again.

## Copy or export

Choose the command by how much data you need.

| I need | Command | Scope |
| --- | --- | --- |
| A snippet to paste | **Copy as** | Selected cells as SQL INSERT, JSON or a Markdown table |
| A file matching the grid | **Export results** | Visible columns and shown rows, including only the current page in a table tab. Query results also offer CSV. |
| Every row in a table | Explorer → table context menu → **Export full table CSV** | The underlying table, independent of the grid page |

For **SQL INSERT**, select the destination dialect and enter the target table. Review the generated SQL before running it elsewhere. JSON and SQL exports use text for non-NULL scalar values. When exporting MySQL or SQLite results as INSERT, binary data is written as bytes. Binary values over 64 KiB are refused.

CSV exports have two options for spreadsheets.

- **Neutralize spreadsheet formulas** is on by default. It puts an apostrophe before text that a spreadsheet could run as a formula, such as `=SUM(A1)`. Plain numbers, including negative ones, stay as they are. Turn it off if you will import the file again, because the import keeps the apostrophe.
- **Add a UTF-8 byte order mark for Excel** is off by default. Turn it on if Excel shows accented characters incorrectly. RowQuill skips the mark when it imports the file.

Check the loaded count and **Truncated** indicator before sharing query results. A pinned result supports copying. File export needs a live result.

## Import rows

Open the table context menu with `Shift+F10` and choose **Import data → Choose CSV or JSON**. Review the preview, map input fields to destination columns and resolve issues before choosing **Apply import transaction**. The import writes to the selected connection.

The input limits are 8 MiB, 2,000 rows and 128 columns. For larger inputs, split the file carefully or use the engine's bulk import tools.
