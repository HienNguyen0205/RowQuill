# Database management

Open **Tools** in RowQuill to reach the schema, search, data and connection management tools. Use a disposable database when testing a generated draft or restoring a backup.

## Design and review SQL

- **ER diagram** shows tables and foreign-key edges. Move a table with the pointer or arrow keys. Save the layout for the current schema, auto-arrange the tables, or export the diagram as SVG or PNG. Diagram exports contain schema details.
- **Visual query builder** starts from tables in the selected schema. Give each source a distinct alias, specify the join columns, and pick the output fields and predicates. Preview shows SQL and named parameters. Save the design separately and open the generated SQL in a console.
- **Table designer** stages explicit schema edits, including renames. Review the before and after definitions, SQL and warnings before opening a draft. Changes that require an unsupported table rebuild are listed for manual work.
- **Index advice** uses the selected execution plan and visible index metadata. Open the proposed index as a draft when the evidence is sufficient. Compare a fresh plan with the original after testing the index.

## Find or move rows

**Database search** works within the schema, tables and columns you select. **Contains** treats characters such as `%` and `_` literally. Review the scope before running. Results include counts and samples. A lower-bound count means the search reached its count limit. You can cancel and see which tables are still pending. A sample value longer than 512 characters ends with `…`. RowQuill does not use a shortened value to open a row.

Open a table tab before choosing **Data generator** or **Data transfer**. The generator creates repeatable fixture data from the chosen seed and rules. Number columns receive whole numbers in the range you enter. Preview the data and review each write separately. Direct generation is available only on non-production targets. Each table is imported in its own transaction.

Transfer appends rows into an existing table, validates the selected mapping and uses a destination transaction. One transfer copies up to 100,000 rows or 128 MiB, and the source read must finish within 10 minutes. A failed row rolls back the whole transfer and the message gives its number. A reported unknown commit outcome requires inspecting the destination before another attempt.

## Back up and restore

In **Backup and restore**, choose a profile and review the backup path and database client version. SQLite uses its backup API. PostgreSQL uses `pg_dump` and `pg_restore`, and MySQL uses `mysqldump` and `mysql`. For a server connection, verify its fingerprint and select the matching client executable. Direct TLS connections require the CA certificate in the connection profile for these clients.

Backups contain original values. The connection setting **Allow backups with original data** controls permission for the backup, including on a profile with data masking. The default is off for Production and masked profiles. Keep the archive next to its `.rowquill.json` manifest. Restore validates the SHA-256 digest against the manifest. Use a trusted archive and an empty local or development destination with a role limited to that destination. After a cancelled or failed server restore, inspect the destination before trying again.

PostgreSQL restore uses a single transaction and leaves ownership and grants to the destination. MySQL uses the SQL dump format and destination DDL can commit implicitly. An archive can hold up to 64 GiB. A server operation stops after 6 hours. After a restore, RowQuill compares the number of tables with the manifest and reports a difference. It does not compare rows.

A MySQL backup includes stored routines and events. The account needs `SHOW_ROUTINE` to read a routine that another account defined, and `EVENT` to read events. If the client stops, the dialog shows its error lines with the password removed. [PostgreSQL connection settings](https://www.postgresql.org/docs/18/libpq-connect.html) · [MySQL client options](https://dev.mysql.com/doc/refman/8.4/en/mysql-command-options.html) · [MySQL dump format](https://dev.mysql.com/doc/refman/8.4/en/mysqldump-sql-format.html)

## Review permissions

Open **Users and roles** and select the connection, then choose an account. RowQuill shows visible accounts, role memberships and table grants, with inherited privileges linked to their source. SQLite access is controlled through the database file.

Preview the grant, revocation or account change. Confirm the exact name when the operation requires it, then open the draft. Execute it in the SQL console under the connection's normal safety controls. Reload permissions afterward to verify the outcome.

## Upgrade

This milestone adds workspace schema 9 for diagram layouts, query designs and the original-data backup setting. Close RowQuill and make a workspace backup before upgrading if you need a path back to a previous build.
