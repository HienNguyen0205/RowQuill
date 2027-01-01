# Install RowQuill and run your first query

[Documentation](README.md) · [Tiếng Việt](getting-started.vi.md)

Use a test connection or a local SQLite file for this walkthrough. The [sample store](#try-the-sample-store) works without a server.

## Before you upgrade

Quit RowQuill and copy its [local data directory](guides/connections.md#local-data) to a safe place. The Windows preview below opens workspace schema 4. Builds with the 1.1 data-grid features migrate the workspace to schema 5 for favorites and pinned columns. If you return to an older build, restore its compatible backup with RowQuill closed. Back up your databases and SQL files separately.

## Windows 11 x64

1. Open [v1.0.0-preview.3](https://github.com/HienNguyen0205/RowQuill/releases/tag/v1.0.0-preview.3). Download the MSI and the matching `.msi.sha256` file to the same folder.
2. Open PowerShell in that folder and run the check below. Stop if it fails.
3. Run the installer if you trust the source. Open **RowQuill** from Start. The desktop app uses Microsoft Edge WebView2.

```powershell
$msi = 'RowQuill_1.0.0_x64_en-US.msi'
$expected = ((Get-Content -LiteralPath "$msi.sha256" -Raw).Trim() -split '\s+')[0]
if ((Get-FileHash -LiteralPath $msi -Algorithm SHA256).Hash -ne $expected) {
    throw 'Checksum mismatch'
}
```

This preview is **unsigned**. A matching checksum verifies the download against the published file. Publisher identity remains unverified. The installer filename uses the internal version `1.0.0`, so check the release tag when comparing previews.

## macOS and Ubuntu

Open a successful [RowQuill CI run](https://github.com/HienNguyen0205/RowQuill/actions/workflows/ci.yml?query=branch%3Amain) on `main`. Sign in to GitHub to download an artifact. Extract it and compare the package hash with the included SHA-256 file. These builds follow the selected commit and may differ from the Windows release.

| Platform | Artifact | Install |
| --- | --- | --- |
| macOS 15, Apple silicon | `rowquill-preview-macos` | Extract `RowQuill.app.tar.gz` and move **RowQuill.app** to Applications. |
| macOS 15, Intel | `rowquill-preview-macos-intel` | Use the Intel archive and follow the same steps. |
| Ubuntu 24.04 x64 | `rowquill-preview-linux-x64` | Run `sudo apt install ./<filename>.deb` with the downloaded filename. |

Use `shasum -a 256 RowQuill.app.tar.gz` on macOS or `sha256sum ./*.deb` on Ubuntu. The macOS previews lack Developer ID notarization. If local policy blocks a preview, [build from source](development/README.md) or use an approved package.

## Connect and run

1. Choose **New connection**. Pick PostgreSQL, MySQL or SQLite. Enter your [connection details](guides/connections.md) and choose **Test connection**. Save the profile.
2. Select the connection and press `Ctrl+T` to open a console. On macOS use `Cmd` in place of `Ctrl` here.
3. Paste the SQL below and press `Ctrl+Enter`. Enter `42` for `:customer_id` and choose **Continue**.

```sql
SELECT :customer_id AS customer_id, 'Ready' AS status;
```

The grid should show one row with `42` and `Ready`. To switch languages, choose **Settings → Tiếng Việt**.

## Try the sample store

Reproduce the [README screenshot](../README.md) with 12 fictional customers, 6 products and 96 orders. Use an **empty, writable** SQLite file. The setup script creates tables and inserts sample data.

1. With the SQLite CLI installed, run `sqlite3 shop.sqlite "VACUUM;"` in a new empty directory. You can also create an empty SQLite database with another tool.
2. In RowQuill, create a **SQLite** connection named **Paper Store** pointing to `shop.sqlite`. Open a console for it.
3. Copy [shop.sql](examples/shop.sql) into the editor and press `Ctrl+Shift+Enter` to run the entire script **once**. If you already have the repository, open the file with `Ctrl+O` and confirm the selected connection before running it.
4. Run [sales.sql](examples/sales.sql) with `Ctrl+Enter`. Expect 12 rows. Lina Costa leads with 7 paid orders worth 732.00.
5. Expand **Paper Store → main** in the explorer. Open `orders` with `Enter`. In order `1001`, select the `customer_id` value `8` and press `F4`. A new tab shows Luca Rossi.

**Try a comparison.** Return to the sales query and choose **Pin result**. Change `'paid'` to `'pending'` and run it again. Choose **Compare** and match by `customer`. Expect 12 changed rows, none added or removed. The fictional names are unique in this sample. Prefer a stable ID for real data.

[Explore table edits](guides/tables.md) · [Understand comparisons](guides/compare.md) · [Troubleshooting](troubleshooting.md)
