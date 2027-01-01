# Compare data and query plans

[Documentation](../README.md) · [Sample store](../getting-started.md#try-the-sample-store)

| Question | Tool | Input |
| --- | --- | --- |
| Did my SQL rewrite change any rows? | [Pin result](#query-results) | Two loaded result sets |
| Did the database change how it ran the SQL? | [Compare with](#execution-plans) | A current plan and a saved plan |
| Which records differ between environments? | [Compare table data](#table-data) | Tables with matching columns and primary keys |
| Which columns are missing on the target? | [Compare schemas](#schemas) | Two schema snapshots |
| Which rows match across databases? | [Cross-source query](#join-two-connections) | Two saved connections and compatible keys |

## Query results

1. Run the original query and choose **Pin result**. The tab keeps one snapshot, even if you switch its connection.
2. Run the second query in the same tab. Check both row counts and any truncation warnings.
3. Choose **Compare**. Match by a shared column when it uniquely identifies a row. Otherwise compare whole rows. Row order is ignored and duplicate counts matter.

For example, rows `A, A, B` and `B, A, A` match in whole-row mode. Rows `A, B` differ because one copy of `A` is missing. A match only covers the rows loaded into RowQuill.

You can copy pinned cells. Export the live result if you need a file. Unpinning, closing the tab or quitting discards the snapshot.

## Execution plans

Open **SQL tools → Explain**. PostgreSQL and MySQL show engine-specific plan details. SQLite displays a tree without costs. For single-table MySQL `UPDATE` or `DELETE`, use **Explain** for a flat plan.

> [!WARNING]
> **Explain analyze** executes the statement on PostgreSQL or MySQL. Review the SQL and target before approving the prompt.

1. Choose **Save plan** before changing the query or index.
2. Run **Explain** again on the same connection.
3. Choose **Compare with** and select the baseline. Compare scans, join order and estimates. Different data or parameter values can also change a plan.

The workspace stores up to 100 plans, each up to 1 MiB. Saved plans include SQL and may contain filter values in plain text. RowQuill rejects plans when it detects password references. Removing a connection leaves its saved plans in place. Use **Delete** on unwanted plans before removing the profile.

## Table data

Open the source table's context menu and choose **Compare table data**. Select the target and choose **Compare**. Select a changed key to inspect the values on each side.

Both tables need matching column names, types and primary keys. Keys must be unique and non-NULL. Each input is limited to 2,000 rows and 4 MiB. The change preview shows up to 100 entries.

## Schemas

Open **Tools → Schema tools**. Follow a relationship in the diagram to focus its referenced table. Choose **Compare schemas**, verify the source and target and run **Compare**.

Review items marked **Manual review** separately. **Migration preview** shows the supported additive changes. **Open migration draft** places the proposed SQL in an editor for the target. Check the destination, dependencies and deployment plan before running any SQL.

## Join two connections

Open **Tools → Cross-source query**. For example, select `orders.customer_id` on one connection and `customers.id` on the other.

1. Choose a table and key on each side. Both keys must be integers or both must be variable-length text.
2. Choose **Preview sources** and check both targets and counts. Preview again if a source changes.
3. Choose **Run join**. The local inner join returns matching pairs. NULL keys never match and duplicate keys can produce multiple rows.

The join reads up to 2,000 rows per side and returns up to 5,000 matches. Check for sampling or truncation before drawing conclusions. Use the grid's column selector and **Export results** to share a subset.
