# Tables and exports

[Documentation](../README.md) · [Sample database](../getting-started.md#try-the-sample-store) · [Compare tables](compare.md#table-data)

## Browse and follow keys

Expand a connection and schema in **Database explorer**. Select a table and press `Enter` to browse its data with filters, sorting and paging. Use the table's context menu for **Open data preview** if you only need a read-only SQL preview.

In a table grid, select a foreign key such as `orders.customer_id` and press `F4` or click its arrow. The referenced table opens in a new tab with a filter for every column of the key. **Clear filter** shows the full table. Return to the original tab to continue browsing.

## Inspect a record or JSON value

Use **Record** to see one row as a vertical form. Find fields by name, move to the previous or next visible row, and inspect original and pending values. **Grid** returns to the same row. Query result records are read-only.

Press `Enter` on a grid cell for the inspector. **View JSON tree** expands objects and arrays, finds keys or values and copies JSON Pointer paths. Valid JSON can be copied in formatted form without rounding numbers. Duplicate keys and documents over 1 MiB or 64 levels stay available as raw text. In an editable table cell, **Edit JSON** validates the text before staging it. An SQL NULL is separate from the JSON value `null`.

## Edit a range

Select an anchor cell and paste tab-separated values from Excel. Check the **Review pasted cells** dialog before staging. The range starts at the active cell and uses the current page and visible column order. An empty field is an empty string. Choose **Edit range → Stage NULL** for a database NULL.

- Select a range and use **Fill down** or **Fill right** to repeat its first row or column. The keyboard shortcuts are `Ctrl+D` and `Ctrl+R` on Windows and Ubuntu, and `Cmd+D` and `Cmd+R` on macOS. Drag the handle at the selection corner to repeat the selected pattern.
- Choose **Paste new rows** from **Edit range** to add rows. The preview maps data from the first visible column. Columns outside the pasted range use database defaults when available.
- Use **Undo range edit** or `Ctrl+Z` (`Cmd+Z` on macOS) in the grid before staging another edit or applying the current batch.
- Open **Visible columns** to pin up to three columns on the left. The positions are saved per table and connection.

A range can contain up to 10,000 cells and 2 MiB. The pending batch can contain up to 200 row operations. If a range would exceed the page or includes a read-only or binary cell, the existing draft stays intact. Range changes use the same [review and apply](#review-edits) flow as individual edits.

## See selection statistics and draft SQL

Select cells to see the count, NULL count and number of numeric values alongside SUM, AVG, MIN and MAX. The summary covers visible selected cells and uses exact decimal arithmetic, with AVG rounded to six decimal places. **Copy statistics** copies the summary.

Open **Generate SQL** from the table grid or the explorer menu. Choose SELECT, INSERT, UPDATE, DELETE or CREATE TABLE, then review the SQL before copying it or opening a draft. UPDATE and DELETE require a primary key and include every key column in the predicate. From a table grid you can use the selected row to prefill key parameters in the console. Review the parameter values when you run the draft.

Add tables, views or routines to **Favorites** using the explorer menu. Find them under the expanded connection or through **Search commands**. Use the menu on a favorite to reorder or remove it. Saved SQL bookmarks also appear in command search.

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
