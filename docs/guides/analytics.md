# Analyze results in RowQuill

Use the result grid to filter, compare and summarize rows already loaded into the workspace. The grid footer shows how many rows are displayed and how many are loaded. A truncated query result or one page of a table is a partial view.

## Filter the grid

Select the filter icon in a column header. Search the loaded values, select up to 100 values, or add conditions for NULL, empty text, equality, text matches, comparisons and ranges. Conditions in the same column use OR. Filters in different columns use AND. Click a chip to edit it or remove it to relax that filter.

In query results, the filter works on the retained rows. In a table tab, RowQuill sends the conditions to the database before paging and returns to page one. Foreign-key navigation has its own filter. Resolve pending edits before changing the table page or its filters.

## Format cells

Open **Conditional formatting** to add up to 20 rules to a view. Choose the column and color, then preview the rules and move them into priority order. RowQuill applies the first matching rule. A gradient uses the minimum and maximum numeric values in the current filtered rows. A column with one numeric value uses the middle color. NULL and masked cells receive no formatting. The rules change presentation only.

## Chart, pivot and profile

- **Chart** offers line, bar, pie and scatter charts and an accessible data table. Pick the fields and aggregation. Filter or group the data if the chart would exceed 2,000 points.
- **Pivot** groups values by up to three row fields and two column fields. Add up to five measures using COUNT, SUM, AVG, MIN or MAX. The grand average uses the original observations. Select a group to see its contributing rows. Narrow the view if it would exceed 50,000 cells.
- **Profile** summarizes a column with counts, distinct values, repeats, frequent values, numeric ranges and possible outliers. A suggested outlier is a place to investigate. Drill into a value to filter the grid.

These views work with the same row scope as the grid. Masked values cannot contribute to calculations or become group keys.

## Export to Excel

In **Export results**, choose **Excel workbook (.xlsx)** and the results to include. Each selected result becomes a separate sheet. RowQuill uses the filtered, visible rows and columns for that result.

Excel receives long numbers, codes such as `007` or `12E4`, timestamps with time zones and formula-like text as text when required to preserve their values. Decimals keep their displayed places. NULL is represented by a blank cell. Masked values stay masked. You can cancel writing before the workbook is published.

## Refresh and dashboards

Use **Auto refresh** on a single read query. First test and trust the target in **Connection safety**. The query must be one `SELECT` without parameters. Common aggregate, text, date and window functions are accepted, and other functions are refused. Choose an interval from 5 seconds to one hour. Production connections have a 30-second minimum. RowQuill opens a separate read-only session and starts the next countdown after the current refresh ends. Filters, sorting and charts stay while the columns stay the same. Pause, refresh now or stop from the same controls. Editing the SQL, moving the cursor, switching tabs or hiding the window stops the schedule. It also pauses after three failures in a row and never resumes on its own. After an error, the last successful data remains visible with its timestamp.

Pin a result grid, chart or pivot to a dashboard when the connection permits saving queries. To pin a filtered view, include the filter in the saved SELECT. A dashboard stores the query and view configuration. It opens without running its widgets. Select **Refresh all widgets** or refresh an individual widget. Each dashboard supports up to 12 widgets, with two concurrent refreshes and one refresh per connection profile.

## Upgrade

This milestone adds local workspace schema 8 for view rules and dashboard definitions. Back up the local workspace before opening it with a newer RowQuill build if you need to return to a previous version.
