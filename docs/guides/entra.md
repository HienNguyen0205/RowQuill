# Sign in to Azure PostgreSQL with Microsoft Entra ID

[Documentation](../README.md) · [Connections](connections.md) · [Test a real tenant](../development/testing.md#verify-entra-on-azure)

Use this method for **Azure Database for PostgreSQL Flexible Server** in the Azure public cloud. RowQuill connects directly to `<server>.postgres.database.azure.com` on port `5432` and verifies the hostname using the system trust store.

## Administrator setup

1. Enable [Microsoft Entra authentication on the server](https://learn.microsoft.com/en-us/azure/postgresql/flexible-server/security-entra-configure). Map the intended identity to a PostgreSQL role and grant the permissions the user needs.
2. Register a public client application. Enable **Allow public client flows**, grant delegated access to Azure PostgreSQL and check that tenant policy permits [device code sign-in](https://learn.microsoft.com/en-us/entra/identity-platform/v2-oauth2-device-code).
3. Share the tenant ID, application ID, server hostname, database and mapped role name with the user. RowQuill requests the [Azure PostgreSQL scope](https://learn.microsoft.com/en-us/python/api/overview/azure/postgresql-auth-readme) `https://ossrdbms-aad.database.windows.net/.default`.

## Connect in RowQuill

1. Choose **New connection → PostgreSQL**. Set **Authentication method** to **Microsoft Entra ID · Azure PostgreSQL**.
2. Enter the values supplied by the administrator. Select **Sign in and test → Open Microsoft sign-in**.
3. Enter the displayed user code on the Microsoft page for the sign-in you started. Return to RowQuill and save the verified connection. To cancel and retry, press `Esc`.
4. Run `SELECT current_user, current_database();` to check the mapped role and database.

Changing the tenant, application, server, database or role requires verification again. Finish any open transaction before replacing a sign-in, clearing credentials or removing a connection.

## Saved sign-in

RowQuill exchanges the device code over HTTPS and uses the access token to authenticate to PostgreSQL. The Rust process keeps the device code and access token in memory. The UI displays the user code and the profile retains public configuration.

- **Windows and macOS** — **Stay signed in on this device** requests `offline_access`. If Microsoft issues a refresh token, RowQuill stores it in the OS credential store and can refresh an expiring token on the next connection.
- **Ubuntu** — Sign-in lasts until you exit the application.

Each sign-in is tied to its verified destination. Use **Clear saved sign-in** to remove local tokens while keeping the profile. **Remove connection…** also clears the associated saved sign-in. Keep codes and tokens out of issue reports and screenshots.
