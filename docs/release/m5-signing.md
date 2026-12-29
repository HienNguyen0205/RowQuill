# Rowquill M5 · Signed release candidates

Run **Rowquill signed packages** manually from `main`. Select Windows, macOS, or both. The workflow uploads candidates and SHA-256 checksums to the run after verification. It does not publish a GitHub Release. The regular CI workflow still produces preview artifacts and checks that previews fail the production signature gates.

## Windows

Provision an Azure Artifact Signing account with a **Public Trust** certificate profile. Complete publisher identity validation and confirm eligibility for the country and publisher type. Assign the **Certificate Profile Signer** role at the certificate profile to a Microsoft Entra application or managed identity for the release workflow. Configure its GitHub OIDC federation with issuer `https://token.actions.githubusercontent.com`, audience `api://AzureADTokenExchange` and subject `repo:HienNguyen0205/RowQuill:environment:release-windows`. [Signing account setup](https://learn.microsoft.com/en-us/azure/trusted-signing/quickstart) · [GitHub federation](https://docs.github.com/en/actions/how-tos/secure-your-work/security-harden-deployments/oidc-in-azure)

In the GitHub `release-windows` environment, add the following variables.

| Variable | Value |
| --- | --- |
| `AZURE_CLIENT_ID` | Client ID of the federated signing identity |
| `AZURE_TENANT_ID` | Tenant ID of the signing identity |
| `AZURE_SIGNING_ENDPOINT` | Account URI from the Azure portal |
| `AZURE_SIGNING_ACCOUNT` | Artifact Signing account name |
| `AZURE_SIGNING_PROFILE` | Public Trust certificate profile name |

The job signs the executable before WiX packages the MSI, then signs the MSI. It verifies both trusted Authenticode signatures and timestamps, extracts the MSI administratively, and compares the embedded executable against the one that was signed. [Artifact Signing integration](https://learn.microsoft.com/en-us/azure/trusted-signing/how-to-signing-integrations)

## macOS

Enroll in the Apple Developer Program. Create a **Developer ID Application** certificate and export it with its private key as a password-protected `.p12`. Use an App Store Connect team API key authorized to submit notarization requests. Enter the values directly in the GitHub `release-macos` environment. [Tauri signing setup](https://v2.tauri.app/distribute/sign/macos/) · [Apple notarization workflow](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow)

| Type | Name | Value |
| --- | --- | --- |
| Variable | `APPLE_TEAM_ID` | Ten-character Apple team ID |
| Variable | `APPLE_SIGNING_IDENTITY` | Full Developer ID Application identity, including the team ID |
| Variable | `APPLE_API_ISSUER_ID` | App Store Connect API issuer ID |
| Variable | `APPLE_API_KEY_ID` | App Store Connect API key ID |
| Secret | `APPLE_CERTIFICATE` | Base64-encoded `.p12` contents |
| Secret | `APPLE_CERTIFICATE_PASSWORD` | Password used when exporting the `.p12` |
| Secret | `APPLE_NOTARY_PRIVATE_KEY` | Contents of the App Store Connect `.p8` key |

The job submits each signed `.app` to Apple and staples the accepted ticket. It checks the app extracted from the final archive with code signature verification, ticket validation and Gatekeeper. XCTest then opens that copy and checks keyboard shortcuts and workspace restoration. For a submission that finishes after the wait limit, inspect its status in the Apple account before retrying.

## Verify Entra on Azure

Use a disposable Azure Database for PostgreSQL Flexible Server with Entra authentication enabled. Provision a test database with a readable fixture, a mapped non-admin PostgreSQL role, and a tenant-specific public client registration that can request the Azure PostgreSQL delegated scope using device-code sign-in. Use an authorized test account and network path. The signing identity is provisioned separately from this PostgreSQL client.

1. In an isolated Rowquill workspace, start sign-in, cancel with Esc, and retry. Complete the second sign-in directly in Microsoft's browser page.
2. Save the verified connection, then run `SELECT current_user, current_database();` and a read against the fixture. Confirm an attempted write is denied by the test role. If permissions were configured incorrectly, roll back the attempted write in the disposable fixture.
3. On Windows and macOS, opt in to remembered sign-in. Relaunch Rowquill and verify the first query succeeds. Clear the saved sign-in, relaunch, and verify a new sign-in is required. On Ubuntu, verify the session ends when the app closes.
4. Record the tested commit, OS, server major version, and outcomes. Keep OAuth codes, tokens and private keys out of the test record.

[Configure Entra for Azure PostgreSQL](https://learn.microsoft.com/en-us/azure/postgresql/flexible-server/security-entra-configure) · [Rowquill Entra spec](../superpowers/specs/rowquill-m5-enterprise-auth-spec.md)
