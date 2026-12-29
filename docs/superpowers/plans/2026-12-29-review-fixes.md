# Xử lý 17 phát hiện review Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Sửa 17 phát hiện F1–F17 bằng các thay đổi nhỏ, mỗi thay đổi có kiểm thử riêng.

**Architecture:** Sửa tại chỗ, tái sử dụng cơ chế đã có (`JoinCancellation`, `BEGIN READ ONLY; SET LOCAL ...`, `window.confirm`). Bốn giai đoạn phát hành độc lập; refactor `App.tsx` làm cuối cùng khi đã có kiểm thử bảo vệ.

**Tech Stack:** Rust 2024, Tauri 2, tokio-postgres, mysql_async 0.37, rusqlite 0.44, React 19, TypeScript 7, vitest, Playwright.

**Spec:** `docs/superpowers/specs/2026-12-29-review-fixes-design.md`

## Global Constraints

- PostgreSQL 16–18, MySQL 8.4, SQLite.
- Chỉ thêm một dependency: `tauri-plugin-single-instance` 2, `optional = true`, trong feature `desktop`.
- Lệnh Tauri mới hoặc đổi tên phải cập nhật đủ: `src-tauri/build.rs`, `src-tauri/src/lib.rs`, `src-tauri/capabilities/default.json`, `src/ipc/client.ts`, `tests/e2e/mvpFixture.ts`. Thư mục `src-tauri/gen/schemas` do build sinh ra.
- Chuỗi giao diện mới đi qua `t()` và có bản dịch trong `src/app/locales/vi-VN.ts`.
- Trường hồ sơ mới có `#[serde(default = ...)]`.
- Giới hạn đã biết ghi bằng comment `shortcut: <giới hạn>, <khi nào nâng cấp>`.
- Trước mỗi commit: `npm run check` và `cargo fmt --manifest-path src-tauri/Cargo.toml --check`.
- `RT` là viết tắt của `cargo test --locked --no-default-features --manifest-path src-tauri/Cargo.toml`. Kiểm thử có `--ignored` cần fixture trong `tests/fixtures/postgres/start-ci.sh` hoặc `tests/fixtures/mysql/start-ci.sh`.
- Máy phát triển hiện tại không chạy được `RT`. Chạy trên máy có MSVC, hoặc đẩy nhánh làm việc để CI chạy. Chỉ đẩy nhánh khi người dùng đồng ý. Với CI, gộp bước "thấy FAIL" bằng một commit chỉ chứa kiểm thử.
- Làm trên nhánh riêng, không commit vào `main`. Trên Windows, chạy e2e với `ROWQUILL_BROWSER_CHANNEL=msedge`.

## Review Focus

1. Người dùng từ chối hộp xác nhận khi đóng cửa sổ: phiên, tab và workspace còn nguyên → Task 2.
2. Hủy export khi file đích đã tồn tại: nội dung cũ còn nguyên, không sót file tạm → Task 4.
3. Câu lệnh PostgreSQL lỗi sau khi phát NOTICE: thông báo vẫn hiện → Task 8.
4. Bảng SQLite có cột tên `rowid`: phân trang dùng tên khác, không sắp xếp nhầm cột → Task 13.
5. Hồ sơ lưu từ phiên bản cũ, thiếu `queryTimeoutSeconds`: mở được với giá trị 120 → Task 15.

## Bảng đối chiếu

| Giai đoạn | Task → phát hiện |
|---|---|
| 1 | 1, 2 → F1; 3, 4 → F2; 5 → F3; 6 → F13; 7 → F4; 8 → F7 |
| 2 | 9 → F6; 10 → F8; 11 → F9; 12 → F10; 13 → F11; 14 → F15 |
| 3 | 15, 16 → F5; 17 → F12; 18 → F16; 19 → F17 |
| 4 | 20 → F14 |

Thứ tự bắt buộc: 1 → 2 → 11 → 20; 3 → 4 → 10; 6 → 7. Các task khác độc lập.

---

# Giai đoạn 1

### Task 1: MySQL báo trạng thái transaction

**Files:**
- Modify: `src-tauri/src/driver/mysql.rs` (impl `Session`), `src-tauri/src/session.rs:54`, `src/app/App.tsx:714`
- Test: `src-tauri/tests/engines.rs`

**Interfaces:**
- Produces: `mysql::Session::status(&self) -> SessionStatus` (async, `pub(crate)`)

- [ ] **Step 1: Viết kiểm thử `mysql_session_reports_transaction_state`** với `#[tokio::test]` và `#[ignore = "requires a disposable MySQL server with TLS on loopback"]`. Dùng `mysql_fixture`, `query`, `start`, `finish`, owner `"test"`:

```rust
query(&sessions, &session, "SELECT 1").await;
assert_eq!(sessions.transaction_status("test", &session).await, SessionStatus::Idle);
query(&sessions, &session, "SET autocommit = 0").await;
query(&sessions, &session, &format!("INSERT INTO {table} VALUES (1)")).await;
assert_eq!(sessions.transaction_status("test", &session).await, SessionStatus::InTransaction);
finish(&sessions, start(&sessions, &session, "SELECT missing_column")).await;
assert_eq!(sessions.transaction_status("test", &session).await, SessionStatus::InTransaction);
query(&sessions, &session, "COMMIT").await;
assert_eq!(sessions.transaction_status("test", &session).await, SessionStatus::Idle);
let (begin, _) = finish(&sessions, start(&sessions, &session, "START TRANSACTION")).await;
eprintln!("MySQL START TRANSACTION: {begin:?}"); // Spec mục 7: ghi nhận, không assert.
```

- [ ] **Step 2: Chạy, chờ FAIL** (`Unknown` khác `Idle`): `RT --test engines -- --ignored mysql_session_reports_transaction_state --nocapture`
- [ ] **Step 3: Viết `Session::status`.** Đọc `conn.last_ok_packet()`; nếu `None` thì `conn.ping()` trong `timeout` 4 giây rồi đọc lại; ping lỗi hoặc quá giờ thì trả `Disconnected`. Có `StatusFlags::SERVER_STATUS_IN_TRANS` (từ `mysql_async::consts`) thì trả `InTransaction`, còn lại `Idle`. Gọi hàm này ở `session.rs:54`.
- [ ] **Step 4: Giữ nhãn thanh trạng thái.** Ở `App.tsx:714`, với MySQL có phiên, cả `unknown` và `idle` đều hiện `Console session open`.
- [ ] **Step 5: Chạy lại, chờ PASS.** Ghi kết quả của dòng `START TRANSACTION` vào mô tả PR.
- [ ] **Step 6: Commit** `Report MySQL transaction state from the server status flag`

### Task 2: Hỏi trước khi bỏ transaction hoặc truy vấn đang chạy

**Files:**
- Modify: `src/app/workspaceModel.ts`, `src/app/App.tsx` (`onWindowClose`, `closeTab`, `assignConnection`, `saveConnection`, `requireClosedEntraTransactions`), `src/app/locales/vi-VN.ts`
- Test: `src/app/workspaceModel.test.ts`, `tests/e2e/workspace.spec.ts`

**Interfaces:**
- Produces: `holdsWork(status: SessionStatus | undefined, hasSession: boolean, running: boolean): boolean` trong `workspaceModel.ts`
- Produces: `requireClosedTransactions(connectionId: string): Promise<void>` trong `App.tsx`, thay `requireClosedEntraTransactions`, dùng cho mọi loại kết nối

- [ ] **Step 1: Viết kiểm thử đơn vị**

```ts
it('a console holds work while a query runs or a transaction may be open', () => {
  expect(holdsWork(undefined, false, true)).toBe(true);
  expect(holdsWork('idle', true, false)).toBe(false);
  expect(holdsWork('inTransaction', false, false)).toBe(false);
  for (const status of ['inTransaction', 'failedTransaction', 'unknown'] as const) expect(holdsWork(status, true, false)).toBe(true);
});
```

- [ ] **Step 2: Viết ba kiểm thử e2e** với `mountFixture(page, { entraTransaction: true })`, chạy `BEGIN;` và chờ chữ `In transaction` như trong `enterprise-auth.spec.ts`. Trả lời hộp thoại bằng `page.once('dialog', ...)`, đọc lệnh đã gọi từ `__rowquillFixture.invocations`:

```ts
// 'keeps an open transaction when closing its tab is declined': dismiss
expect(message).toBe('This console has a running query or an open transaction. Close it and lose uncommitted work?');
expect(invocations).not.toContain('close_session');
await expect(page.getByText('In transaction', { exact: true }).first()).toBeVisible();
// 'keeps the window open when discarding a transaction is declined': dismiss, gọi __rowquillFixture.close()
expect(message).toBe('Some consoles have a running query or an open transaction. Close Rowquill and lose uncommitted work?');
expect(invocations).not.toContain('plugin:window|destroy');
// 'closes the window after the transaction prompt is accepted': accept
await expect.poll(readInvocations).toContain('plugin:window|destroy');
```

- [ ] **Step 3: Chạy, chờ FAIL**: `npx vitest run src/app/workspaceModel.test.ts` và `npx playwright test workspace.spec.ts`
- [ ] **Step 4: Viết `holdsWork` và dùng ở ba nơi.**
  - `closeTab`: hỏi trước các câu hỏi đã có.
  - `assignConnection`: hỏi `Changing the connection closes this session. Lose uncommitted work?`. Từ chối thì giữ kết nối cũ.
  - `onWindowClose`: hỏi sau bước kiểm tra `tableWrites` và `sessionTools`. Effect này có dependency rỗng, nên đọc tab qua ref mới `openTabs` được gán mỗi lần render.
- [ ] **Step 5: Đổi `requireClosedEntraTransactions` thành `requireClosedTransactions`.** Trạng thái `inTransaction` hoặc `failedTransaction` thì ném `Commit or roll back open transactions before changing this connection.`; trạng thái `unknown` thì hỏi `The transaction state could not be verified. Continue and lose uncommitted work?`, từ chối thì ném cùng lỗi. `saveConnection` gọi hàm này cho mọi lần `reconnect`, bỏ điều kiện Entra.
- [ ] **Step 6: Chạy lại, chờ PASS**, kèm `npx playwright test enterprise-auth.spec.ts` (câu `Commit or roll back open transactions` vẫn khớp).
- [ ] **Step 7: Commit** `Ask before discarding an open transaction or running query`

### Task 3: Giới hạn chờ khóa cho import và lần đọc dữ liệu

**Files:**
- Modify: `src-tauri/src/data_tools/import.rs:450-499`, `src-tauri/src/data_tools/mod.rs:149-235`, `src-tauri/src/data_tools/cross_source.rs:258`
- Test: `src-tauri/tests/schema_tools.rs`, unit test trong `data_tools/mod.rs`

**Interfaces:**
- Produces, trong `data_tools/mod.rs`:

```rust
#[derive(Default)]
struct ReadOptions { stop: Option<Arc<AtomicBool>>, bounded: bool }
fn read_setup(engine: Engine, options: &ReadOptions) -> &'static str; // Task 10 đổi kiểu trả về thành String
async fn scan<T: Sink>(profile, credentials, sql: String, sink: T, options: ReadOptions) -> Result<T, AppError>;
```

- [ ] **Step 1: Viết unit test cho `read_setup`**

```rust
assert_eq!(read_setup(Engine::Postgres, &ReadOptions::default()), "BEGIN READ ONLY; SET LOCAL lock_timeout = '4s'");
assert_eq!(read_setup(Engine::Postgres, &bounded), "BEGIN READ ONLY; SET LOCAL lock_timeout = '4s'; SET LOCAL statement_timeout = '24s'");
assert_eq!(read_setup(Engine::Mysql, &ReadOptions::default()), "SET SESSION lock_wait_timeout = 4");
assert_eq!(read_setup(Engine::Mysql, &bounded), "SET SESSION lock_wait_timeout = 4, SESSION max_execution_time = 24000");
```

- [ ] **Step 2: Viết kiểm thử khóa** `postgres_import_stops_waiting_for_a_lock` và `mysql_import_stops_waiting_for_a_lock` (`#[ignore]`). Kết nối thứ hai giữ `BEGIN; LOCK TABLE ... IN ACCESS EXCLUSIVE MODE` (PostgreSQL) hoặc `LOCK TABLES ... WRITE` qua `mysql_async::Conn::query_drop` (MySQL):

```rust
let result = timeout(Duration::from_secs(10), apply_import(&profile, credentials, &table, file, mapping())).await;
assert!(result.expect("import must not wait forever").is_err());
```

- [ ] **Step 3: Thêm hai tên kiểm thử vào CI.** Job `postgres` đang lọc đúng một tên trong `schema_tools`; đổi bộ lọc thành `postgres_`. Job `mysql-sqlite` đổi `--skip` thành `--skip postgres_`.
- [ ] **Step 4: Chạy, chờ FAIL** (hết 10 giây): `RT --test schema_tools -- --ignored import_stops`
- [ ] **Step 5: Sửa import.** PostgreSQL: chạy `SET LOCAL lock_timeout = '5s'` trước `LOCK TABLE`. MySQL: chạy `SET SESSION lock_wait_timeout = 5, SESSION innodb_lock_wait_timeout = 5` ngay sau khi kết nối.
- [ ] **Step 6: Gộp `scan` và `scan_controlled` thành một `scan`.** `CancelPgRead` luôn giữ kết nối PostgreSQL, kể cả khi không có `stop`, để future bị bỏ thì truy vấn được hủy. `cross_source` truyền `bounded: true` và `stop`. Export và compare truyền `ReadOptions::default()`.
- [ ] **Step 7: Chạy lại, chờ PASS**, kèm `RT --lib` và `RT --test cross_source -- --include-ignored`.
- [ ] **Step 8: Commit** `Bound lock waits for imports and table reads`

### Task 4: Hủy export và đóng cửa sổ khi công cụ dữ liệu đang chạy

**Files:**
- Modify: `src-tauri/src/data_tools/mod.rs` (`export_table`), `src-tauri/src/data_tools/cross_source.rs` (`JoinCancellation`), `src-tauri/src/ipc_tools.rs:213`, năm nơi của lệnh mới, `src/features/schema/DataTools.tsx`, `src/app/App.tsx:135`, `src/app/locales/vi-VN.ts`
- Test: `src-tauri/tests/schema_tools.rs`, `tests/e2e/schema-tools.spec.ts`

**Interfaces:**
- Consumes: `ReadOptions`, `scan` (Task 3)
- Produces:

```rust
impl JoinCancellation { pub(crate) async fn requested(&self); } // chờ `notified`
pub async fn export_table(profile, credentials, object, path, neutralize: bool, cancel: &JoinCancellation) -> Result<ExportReport, AppError>;
#[derive(Default)] pub(crate) struct ExportJobs(Mutex<HashMap<String, Arc<JoinCancellation>>>); // khóa là nhãn cửa sổ
#[tauri::command] pub(crate) fn cancel_table_export(window: WebviewWindow, jobs: State<'_, ExportJobs>);
```

- Produces: `cancelTableExport(): Promise<void>` trong `client.ts`; tùy chọn `slowExport?: boolean` trong `mountFixture`

- [ ] **Step 1: Viết kiểm thử Rust** `cancelled_export_keeps_the_previous_file` (SQLite, `CREATE TABLE` 10.005 dòng):

```rust
std::fs::write(&csv, "previous").unwrap();
let cancel = JoinCancellation::default();
cancel.cancel();
let error = export_table(&profile, Default::default(), &bulk, &csv, false, &cancel).await.err().unwrap();
assert_eq!(error.code, "export_cancelled");
assert_eq!(std::fs::read_to_string(&csv).unwrap(), "previous");
// Thăm dò tối đa 2 giây: thư mục chỉ còn CSV và file SQLite.
```

- [ ] **Step 2: Viết kiểm thử `postgres_cancelled_export_stops_the_server_query`** (`#[ignore]`). View `SELECT g AS id, pg_sleep(0.05)::text AS note FROM generate_series(1, 2000) g`; gọi `cancel()` sau 1 giây. Export phải trả lỗi trong 2 giây; trong 5 giây tiếp theo `pg_stat_activity` không còn dòng `active` nào chứa tên view (trừ `pg_backend_pid()`).
- [ ] **Step 3: Viết hai kiểm thử e2e** với `slowExport: true`: `export_table_csv` chờ mãi, chỉ bị từ chối với `{ code: 'export_cancelled', message: 'The export was cancelled.' }` khi có `cancel_table_export`.
  - Bấm `Cancel export`: `role="alert"` hiện `The export was cancelled.` và nút `Choose CSV destination` bấm lại được.
  - Gọi `__rowquillFixture.close()` khi đang export. Từ chối: `invocations` không có `cancel_table_export` và `plugin:window|destroy`. Đồng ý: có cả hai, theo thứ tự đó. Câu hỏi: `A data tool is still running. Stop it and close Rowquill?`
- [ ] **Step 4: Chạy, chờ FAIL**: `RT --test schema_tools cancelled_export` và `npx playwright test schema-tools.spec.ts`
- [ ] **Step 5: Sửa `export_table`.** Tạo cờ `StopReads` và truyền vào `ReadOptions.stop` với `bounded: false`. Dùng `tokio::select!` có `biased`: nhánh đầu là `cancel.requested()` trả lỗi `export_cancelled`, nhánh sau là toàn bộ việc đọc metadata, ghi file tạm và `persist`.
- [ ] **Step 6: Thêm `ExportJobs` và lệnh hủy.** `export_table_csv` đăng ký job trước khi mở hộp chọn file và gỡ bằng `Drop`. Đã có job cho cửa sổ thì trả lỗi `export_busy`. Hủy khi không có job thì không làm gì.
- [ ] **Step 7: Sửa giao diện.** `DataTools` hiện nút `Cancel export` khi `mode === 'export' && busy`. `onWindowClose` tách `dataToolBusy` khỏi điều kiện từ chối: hỏi, đồng ý thì `await ipc.cancelTableExport()` rồi đi tiếp.
- [ ] **Step 8: Chạy lại, chờ PASS.**
- [ ] **Step 9: Commit** `Let users cancel exports and leave while a data tool runs`

### Task 5: Lọc và sắp xếp PostgreSQL dùng được index

**Files:**
- Modify: `src-tauri/src/postgres/table.rs:318-346`
- Test: unit test trong `table.rs`; `src-tauri/tests/table_edits_pg.rs`

**Interfaces:**
- Produces: `fn filter_term(name: &str, parameter: Option<&str>) -> String`; `fn sort_term(expression: &str, descending: bool, nullable: bool) -> String`

- [ ] **Step 1: Viết unit test**

```rust
assert_eq!(filter_term("r.\"id\"", Some("$1")), "r.\"id\" = $1");
assert_eq!(filter_term("r.\"id\"", None), "r.\"id\" IS NULL");
assert_eq!(sort_term("r.\"id\"", true, false), "r.\"id\" DESC");
assert_eq!(sort_term("r.\"id\"", true, true), "r.\"id\" DESC NULLS LAST");
```

- [ ] **Step 2: Viết kiểm thử tích hợp `filters_and_sorts_keep_null_rows_in_place`.** Bảng `(id integer PRIMARY KEY, note text)` với `(1,'a'), (2,NULL), (3,'b')`. Lọc `note = NULL` trả id `2`. Lọc `note = 'a'` trả id `1`. Lọc đồng thời `note = NULL` và `id = '2'` trả id `2` (kiểm tra số thứ tự tham số). Sắp xếp `note DESC` trả `3, 1, 2`.
- [ ] **Step 3: Chạy unit test, chờ FAIL** (chưa có hàm): `RT --lib postgres::table`. Kiểm thử tích hợp phải PASS cả trước và sau khi sửa.
- [ ] **Step 4: Viết hai hàm và dùng trong `browse`.** Bộ lọc NULL không đẩy phần tử nào vào `params`. `nullable` lấy từ `column.nullable`.
- [ ] **Step 5: Chạy lại, chờ PASS**, kèm `npm run test:pg`.
- [ ] **Step 6: Commit** `Use index-friendly PostgreSQL grid filters and sorts`

### Task 6: CI Windows chạy ứng dụng và Credential Manager

**Files:**
- Create: `scripts/smoke-windows.mjs`
- Modify: `.github/workflows/ci.yml` (job `desktop`)

**Interfaces:**
- Produces: `node scripts/smoke-windows.mjs <đường dẫn rowquill.exe>`, thoát mã 0 khi đạt

- [ ] **Step 1: Viết script.** Tạo thư mục tạm, chạy exe với `ROWQUILL_ACCEPTANCE_WORKSPACE`, thăm dò tối đa 30 giây bằng `node:sqlite` (`DatabaseSync`, `readOnly: true`). Đạt khi câu SQL dưới trả `'1:0'`. Tiến trình thoát sớm hoặc quá giờ thì in giá trị cuối và thoát mã 1. Luôn dừng tiến trình con và xóa đúng thư mục tạm đã tạo.

```sql
SELECT json_array_length(snapshot, '$.tabs') || ':' || json_extract(snapshot, '$.layout.explorerHidden') FROM workspace WHERE singleton = 1
```

- [ ] **Step 2: Kiểm tra script bắt được lỗi.** Chạy với `C:\Windows\System32\where.exe`, chờ mã thoát 1.
- [ ] **Step 3: Thêm hai bước vào job `desktop`.** Sau bước `cargo test` hiện có: `cargo test --locked --manifest-path src-tauri/Cargo.toml --test profiles_pg windows_credential_manager_roundtrip -- --exact`. Sau bước `tauri build`: `node scripts/smoke-windows.mjs src-tauri/target/release/rowquill.exe` với `timeout-minutes: 3`.
- [ ] **Step 4: Đẩy nhánh, chờ job `desktop` PASS.** Nếu Credential Manager không dùng được trên runner, dừng lại và báo người dùng kèm log; không thêm `continue-on-error`.
- [ ] **Step 5: Commit** `Exercise the Windows app and Credential Manager in CI`

### Task 7: Chỉ một cửa sổ ứng dụng

**Files:**
- Modify: `src-tauri/Cargo.toml`, `src-tauri/Cargo.lock`, `src-tauri/src/lib.rs:45-47`, `scripts/smoke-windows.mjs`

**Interfaces:**
- Consumes: `scripts/smoke-windows.mjs` (Task 6)

- [ ] **Step 1: Thêm bước kiểm tra vào script, chỉ khi có `process.env.CI`** vì nó dùng thư mục dữ liệu thật. Chạy exe hai lần, không đặt `ROWQUILL_ACCEPTANCE_WORKSPACE`; lần hai chạy sau lần một 5 giây. Đạt khi tiến trình thứ hai thoát trong 15 giây và tiến trình thứ nhất còn chạy.
- [ ] **Step 2: Chạy trên CI, chờ FAIL** (tiến trình thứ hai không thoát).
- [ ] **Step 3: Đăng ký plugin trước mọi plugin khác.** Thêm `tauri-plugin-single-instance = { version = "2", optional = true }` và `"dep:tauri-plugin-single-instance"` vào feature `desktop`. Trong `run()`, chỉ đăng ký khi không có `ROWQUILL_ACCEPTANCE_WORKSPACE`. Callback lấy cửa sổ `main`, gọi `unminimize()`, `show()`, `set_focus()` và bỏ qua lỗi của ba lệnh này.
- [ ] **Step 4: Chạy lại, chờ PASS** trên `desktop` và `platform-preview`.
- [ ] **Step 5: Commit** `Focus the running window instead of opening a second instance`

### Task 8: Không mất NOTICE của PostgreSQL

**Files:**
- Modify: `src-tauri/src/query.rs:272-325`
- Test: `src-tauri/tests/query_pg.rs`

**Interfaces:**
- Produces: `fn drain_notices(run: &Run, notices: &mut broadcast::Receiver<String>)`; `fn skipped_notices(run: &Run, count: u64)` phát `Message` với nội dung `{count} earlier server messages were skipped.`

- [ ] **Step 1: Viết kiểm thử `notices_survive_fast_and_failed_statements`.** Thêm helper `messages(sessions, session, sql) -> Vec<String>` gom `QueryEvent::Message`:

```rust
for _ in 0..200 {
    assert_eq!(messages(&sessions, &session, "DO $$ BEGIN RAISE NOTICE 'kept'; END $$").await.len(), 1);
}
let failed = messages(&sessions, &session, "DO $$ BEGIN RAISE NOTICE 'before error'; RAISE EXCEPTION 'stop'; END $$").await;
assert!(failed.iter().any(|message| message.contains("before error")));
```

- [ ] **Step 2: Chạy, chờ FAIL**: `RT --test query_pg notices_survive`. Lỗi phụ thuộc thời điểm: bản mô phỏng mất 20/200 lần. Nếu PASS, tăng vòng lặp lên 2.000 một lần để xác nhận rồi trả về 200.
- [ ] **Step 3: Viết hai hàm.** Vòng lặp trên `try_recv()`: `Ok` thì phát; `Err(Lagged(n))` thì gọi `skipped_notices` và **đi tiếp**; `Empty` hoặc `Closed` thì dừng. Gọi `drain_notices` ở cả hai đường: khi luồng kết thúc và trước `return Err(error)`. Nhánh `recv()` trong `select!` cũng xử lý `Lagged`.
- [ ] **Step 4: Chạy lại, chờ PASS**, kèm `RT --test script_pg`.
- [ ] **Step 5: Commit** `Deliver every PostgreSQL notice before a statement finishes`

---

# Giai đoạn 2

### Task 9: Server tự dừng các lần đọc quá giờ

**Files:**
- Modify: `src-tauri/src/postgres/connection.rs`, `src-tauri/src/postgres/table.rs:119`, `src-tauri/src/driver/mod.rs:44-88`, `src-tauri/src/driver/mysql.rs` (`children`, `browse`, `details`)
- Test: `src-tauri/tests/details_pg.rs`, `src-tauri/tests/engines.rs`

**Interfaces:**
- Produces: `postgres::connection::begin_read(client: &Client, statement_seconds: u16) -> Result<(), AppError>` (async, `pub(crate)`); `mysql::connect_read(profile, password: Option<&str>, statement_seconds: u16) -> Result<Conn, AppError>` (async)

- [ ] **Step 1: Viết `browse_stops_on_the_server`** trong `details_pg.rs`. View `SELECT 1 AS id, pg_sleep(60)::text AS wait`:

```rust
let error = timeout(Duration::from_secs(18), driver::browse(&profile, credentials, &request)).await.expect("server timeout").err().unwrap();
assert_eq!(error.code, "query_timeout");
// pg_stat_activity: không còn truy vấn active chứa tên view.
```

- [ ] **Step 2: Viết `mysql_browse_stops_on_the_server`** (`#[ignore]`) với view `SELECT 1 AS id, SLEEP(60) AS wait`: `driver::browse` kết thúc trong 18 giây và `information_schema.PROCESSLIST` không còn truy vấn đó. Không assert loại kết quả, vì `SLEEP` bị ngắt có thể trả giá trị thay vì lỗi [Unverified].
- [ ] **Step 3: Chạy, chờ FAIL**: `npm run test:pg` và `RT --test engines -- --ignored mysql_browse_stops`
- [ ] **Step 4: Viết hai hàm.** `begin_read` chạy `BEGIN READ ONLY; SET LOCAL lock_timeout = '4s'; SET LOCAL statement_timeout = '{statement_seconds}s'`. `connect_read` chạy `SET SESSION lock_wait_timeout = 4, SESSION max_execution_time = {statement_seconds * 1000}`. Duyệt bảng dùng `15`, chi tiết và cây đối tượng dùng `8`.
- [ ] **Step 5: Đổi SQLSTATE 57014** trong `table_error` thành `AppError::new("query_timeout", "PostgreSQL stopped this request because it ran too long or was cancelled.", true)`.
- [ ] **Step 6: Chạy lại, chờ PASS**, kèm `RT --test engines -- --include-ignored`.
- [ ] **Step 7: Commit** `Stop abandoned catalog and table reads on the server`

### Task 10: So sánh dữ liệu cùng múi giờ

**Files:**
- Modify: `src-tauri/src/data_tools/mod.rs`
- Test: unit test trong `data_tools/mod.rs`; `src-tauri/tests/schema_tools.rs`

**Interfaces:**
- Consumes: `ReadOptions`, `read_setup` (Task 3)
- Produces: trường `canonical_time: bool` trong `ReadOptions`; `read_setup(...) -> String`

- [ ] **Step 1: Viết unit test.** Với `canonical_time: true`, thiết lập PostgreSQL kết thúc bằng `; SET LOCAL TimeZone = 'UTC'; SET LOCAL DateStyle = 'ISO, YMD'; SET LOCAL IntervalStyle = 'postgres'`; MySQL kết thúc bằng `, SESSION time_zone = '+00:00'`. Bốn assert của Task 3 giữ nguyên.
- [ ] **Step 2: Viết `postgres_comparison_ignores_role_time_zones`** (`#[ignore]`). Hai bảng `(id integer PRIMARY KEY, at timestamptz)` cùng dữ liệu. Tạo role đăng nhập tạm, `ALTER ROLE ... SET TimeZone = 'Asia/Tokyo'`, cấp quyền `SELECT`. So sánh bằng hai hồ sơ: `diff.changed == 0`, `diff.equal == 1`. Xóa role và bảng ở cuối.
- [ ] **Step 3: Chạy, chờ FAIL** (`changed == 1`): `RT --lib data_tools` và `RT --test schema_tools -- --ignored postgres_comparison`
- [ ] **Step 4: Thêm trường và bật nó chỉ ở hai lời gọi trong `compare_data`.** Thêm comment một dòng giải thích vì sao export không dùng: `TIMESTAMP` của MySQL không kèm offset.
- [ ] **Step 5: Chạy lại, chờ PASS.**
- [ ] **Step 6: Commit** `Compare table data in one time zone and date format`

### Task 11: Xóa mọi loại kết nối

**Files:**
- Modify: `src-tauri/src/profiles.rs:574`, `src-tauri/src/ipc_entra.rs:227`, năm nơi của lệnh đổi tên, `src/features/connections/ConnectionDialog.tsx`, `src/features/connections/EntraSignIn.tsx`, `src/features/explorer/Explorer.tsx:187`, `src/app/App.tsx`, `src/app/locales/vi-VN.ts`
- Test: `profiles.rs` (module test), `tests/e2e/workspace.spec.ts`, `tests/e2e/enterprise-auth.spec.ts`

**Interfaces:**
- Consumes: `requireClosedTransactions` (Task 2)
- Produces: `Profiles::remove_profile(&self, id: &str) -> Result<(), AppError>`; lệnh `remove_connection` và `removeConnection(connectionId: string): Promise<void>`; prop `onRemove(profile: ConnectionProfile)` của `Explorer`; prop `onRemove?: (connectionId: string) => Promise<void>` của `ConnectionDialog`

- [ ] **Step 1: Viết `removes_an_ordinary_profile_and_its_secrets`.** Lưu hồ sơ không có `entra` cùng mật khẩu database và SSH:

```rust
profiles.remove_profile(id).unwrap();
assert_eq!(profiles.get(id).unwrap_err().code, "profile_missing");
assert!(store.get(id).unwrap().is_none());
assert!(store.get(&format!("ssh/{id}")).unwrap().is_none());
assert_eq!(profiles.remove_profile(id).unwrap_err().code, "profile_missing");
```

- [ ] **Step 2: Viết e2e `removes_a_connection_from_the_explorer_and_keeps_its_sql`.** Mở menu của `Local PostgreSQL` bằng `Shift+F10`, bấm `Remove connection…`. Từ chối: mục vẫn còn. Đồng ý: mục biến mất, SQL trong console còn nguyên. Câu hỏi: `Remove this connection and its saved credentials? Query history is kept.`
- [ ] **Step 3: Chạy, chờ FAIL**: `RT --lib profiles` và `npx playwright test workspace.spec.ts`
- [ ] **Step 4: Đổi tên và mở rộng phía Rust.** Bỏ kiểm tra `entra.is_some()`; hồ sơ không tồn tại trả cùng lỗi `profile_missing` như `get`.
- [ ] **Step 5: Đổi tên và mở rộng phía TypeScript.** `removeEnterpriseConnection` thành `removeConnection`, dùng `requireClosedTransactions`. Chuyển nút xóa từ `EntraSignIn` xuống chân `ConnectionDialog` cho mọi hồ sơ đã lưu. Hỏi xác nhận tại nơi bấm nút. Lỗi từ menu Explorer hiện qua `setNotice`.
- [ ] **Step 6: Chạy lại, chờ PASS**; `rg "remove_entra_connection|remove_entra_profile|onRemoveEntra" src src-tauri/src src-tauri/build.rs src-tauri/capabilities tests` không còn kết quả.
- [ ] **Step 7: Commit** `Remove any saved connection with its credentials`

### Task 12: Lịch sử không lưu mật khẩu và có giới hạn

**Files:**
- Modify: `src-tauri/src/workspace.rs:169`, `src/features/history/HistoryPanel.tsx`, `src/app/locales/vi-VN.ts`
- Test: `src-tauri/tests/workspace.rs`

**Interfaces:**
- Produces: `const HISTORY_LIMIT: i64 = 5_000`; `fn mentions_password(sql: &str) -> bool`

- [ ] **Step 1: Viết hai kiểm thử**

```rust
// history_skips_statements_that_contain_a_password
for sql in ["ALTER ROLE app PASSWORD 'x'", "create user a identified by 'x'", "CREATE USER a IDENTIFIED WITH caching_sha2_password BY 'x'",
    "SELECT dblink('host=h password=x')"] { workspace.record(&profile, sql).unwrap(); }
workspace.record(&profile, "SELECT password_hash FROM users").unwrap();
assert_eq!(all_items(&workspace), ["SELECT password_hash FROM users"]);
// history_keeps_the_newest_statements: ghi 5.003 câu "SELECT {n}", n từ 1
// đọc hết các trang: 5.000 mục, mới nhất "SELECT 5003", cũ nhất "SELECT 4"
```

- [ ] **Step 2: Chạy, chờ FAIL**: `RT --test workspace history_`
- [ ] **Step 3: Sửa `record`.** `mentions_password` tách từ tại ký tự không phải chữ, số hoặc `_`, so khớp không phân biệt hoa thường với `password` và `identified`. Sau `INSERT`, trong cùng transaction chạy:

```sql
DELETE FROM query_history WHERE id <= (SELECT id FROM query_history ORDER BY id DESC LIMIT 1 OFFSET 5000)
```

- [ ] **Step 4: Thêm ghi chú vào `HistoryPanel`**: `Statements that mention a password are not saved. The newest 5,000 statements are kept.`
- [ ] **Step 5: Chạy lại, chờ PASS.**
- [ ] **Step 6: Commit** `Keep passwords out of query history and cap its size`

### Task 13: Phân trang có thứ tự xác định

**Files:**
- Modify: `src-tauri/src/driver/mod.rs:144-233`, `src-tauri/src/driver/sqlite.rs:396`, `src-tauri/src/driver/mysql.rs:539`
- Test: unit test trong `driver/mod.rs`; `src-tauri/tests/engines.rs`

**Interfaces:**
- Produces: `page_query(engine, request, qualified, columns, primary_key, row_id: Option<&str>) -> Result<(String, Vec<String>), AppError>`; `sqlite::row_id(conn: &Connection, table: &str, columns: &[Column]) -> Result<Option<&'static str>, AppError>`

- [ ] **Step 1: Viết unit test cho mệnh đề `ORDER BY`** (sắp xếp theo `grp`, cột `grp`, `note`):

| Trường hợp | Kỳ vọng |
|---|---|
| SQLite, `row_id = Some("rowid")` | `ORDER BY "grp" ASC, "rowid"` |
| SQLite, khóa chính `note`, `row_id = Some("rowid")` | `ORDER BY "grp" ASC, "note", "rowid"` |
| SQLite, không khóa, không row id | `ORDER BY "grp" ASC, "grp" COLLATE BINARY, "note" COLLATE BINARY` |
| MySQL, không khóa | `` ORDER BY `grp` ASC, `` rồi `CAST(CAST(x AS CHAR CHARACTER SET utf8mb4) AS BINARY)` cho từng cột |
| MySQL, khóa chính `note` | `` ORDER BY `grp` ASC, `note` `` |

- [ ] **Step 2: Viết kiểm thử tích hợp.**
  - `sqlite_row_id_avoids_shadowed_names`: bảng `(rowid TEXT, note TEXT)` với 25 dòng `rowid` trùng nhau; duyệt trang 10 dòng, sắp xếp theo `rowid`, thu đủ 25 `note` khác nhau. View và bảng `WITHOUT ROWID` duyệt không lỗi.
  - `mysql_paging_is_stable_without_a_key` (`#[ignore]`): bảng không khóa với cột `VARCHAR`, `JSON`, `POINT`, 25 dòng cùng `grp`, thu đủ 25 dòng khác nhau.
- [ ] **Step 3: Chạy, chờ FAIL** ở unit test: `RT --lib driver`
- [ ] **Step 4: Viết `row_id` và phần thêm tiêu chí.** `row_id` trả tên đầu tiên trong `rowid`, `_rowid_`, `oid` không trùng tên cột (không phân biệt hoa thường), chỉ khi `pragma_table_list` báo `schema = 'main'`, `type = 'table'`, `wr = 0`. Không có khóa và không có row id thì thêm mọi cột; cột MySQL có `input_type = None` dùng tên trần. Xóa nhánh `ORDER BY 1`. Thêm comment `shortcut:` về `max_sort_length` 1.024 byte.
- [ ] **Step 5: Chạy lại, chờ PASS**, kèm `RT --test engines -- --include-ignored`. Nếu MySQL từ chối sắp xếp `JSON` hoặc `POINT`, bỏ cột đó khỏi tiêu chí phụ và ghi giới hạn vào cùng comment.
- [ ] **Step 6: Commit** `Give every table page a deterministic order`

### Task 14: Hiển thị số REAL của SQLite

**Files:**
- Modify: `src-tauri/src/driver/sqlite.rs:327`, `src-tauri/src/data_tools/mod.rs:256`
- Test: `src-tauri/tests/engines.rs`

- [ ] **Step 1: Viết `sqlite_real_values_keep_their_type`**: `SELECT 1.0, 1e300, 0.1` trả `["1.0", "1e300", "0.1"]`.
- [ ] **Step 2: Chạy, chờ FAIL** (`1` khác `1.0`): `RT --test engines sqlite_real`
- [ ] **Step 3: Đổi `value.to_string()` thành `format!("{value:?}")`** ở cả hai nơi.
- [ ] **Step 4: Chạy lại, chờ PASS**, kèm `RT --test cross_source` và `RT --test schema_tools`.
- [ ] **Step 5: Commit** `Show SQLite REAL values as real numbers`

---

# Giai đoạn 3

### Task 15: Giới hạn thời gian truy vấn theo kết nối

**Files:**
- Modify: `src-tauri/src/profiles.rs` (`ConnectionProfile`, `validate`), `src-tauri/src/query.rs`, `src-tauri/src/session.rs`, `src-tauri/src/driver/mysql.rs:190`, `src-tauri/src/driver/sqlite.rs:196`, `src-tauri/src/ipc_cross_source.rs:436`, `src-tauri/src/postgres/connection.rs:353`, `src/ipc/contracts.ts`, `src/features/connections/connections.ts`, `src/features/connections/ConnectionDialog.tsx:215`, `src/app/locales/vi-VN.ts`
- Test: `profiles.rs`, `src-tauri/tests/query_pg.rs`, `src-tauri/tests/engines.rs`, `src/features/connections/ConnectionDialog.test.tsx`

**Interfaces:**
- Produces: `ConnectionProfile.query_timeout_seconds: u32` (JSON `queryTimeoutSeconds`, mặc định 120, hợp lệ 10–86.400); `Run::new(id: String, owner: String, timeout: Duration, send: EventSink)`; `Run.timeout: Duration`; `Session.query_timeout: Duration`

- [ ] **Step 1: Viết kiểm thử.**
  - `profiles.rs`: JSON thiếu trường đọc ra `120`; `9` và `86_401` bị `validate` từ chối; `10` và `86_400` hợp lệ.
  - `query_pg.rs` và `engines.rs` (SQLite): hồ sơ đặt `10`, chạy `SELECT pg_sleep(30)` hoặc CTE đệ quy không dừng. Kết thúc trong 10 đến 16 giây. Bản PostgreSQL có `error.message == "The query exceeded its 10-second time limit."`
  - `ConnectionDialog.test.tsx`: ô `Query timeout (seconds)` hiện `120`, sửa thành `600` thì `onSave` nhận `queryTimeoutSeconds: 600`; `connectionRequiresReconnect` trả `true` khi giá trị này đổi.
- [ ] **Step 2: Chạy, chờ FAIL**: `RT --lib profiles`, `RT --test engines timeout`, `npx vitest run src/features/connections`
- [ ] **Step 3: Sửa phía Rust.** Xóa `QUERY_TIMEOUT`; ba nơi `sleep` dùng `run.timeout`; `timeout_error(limit: Duration)`. `Sessions::explain` thay `120` bằng `command.observer.profile.query_timeout_seconds`.
- [ ] **Step 4: Sửa phía TypeScript.** Ô số nằm ngoài khối chỉ dành cho engine mạng để SQLite cũng có. Hồ sơ cũ thiếu trường thì so sánh và hiển thị như `120`.
- [ ] **Step 5: Chạy lại, chờ PASS**; `rg "QUERY_TIMEOUT|120-second" src-tauri/src` không còn kết quả.
- [ ] **Step 6: Commit** `Let each connection choose its query time limit`

### Task 16: Báo ngay khi đủ giới hạn hiển thị

**Files:**
- Modify: `src-tauri/src/query.rs` (`QueryEvent`, `ResultBatch`), `src/ipc/contracts.ts:166`, `src/features/results/results.ts`, `src/features/results/ResultsPreview.tsx:29`, `src/app/locales/vi-VN.ts`, `tests/fixtures/ipc/query-events.json`
- Test: `src-tauri/tests/ipc_contract.rs`, `src-tauri/tests/query_pg.rs`, `src/features/results/ResultsPreview.test.tsx`

**Interfaces:**
- Produces: `QueryEvent::Truncated { run_id: String }`, JSON `{ "type": "truncated", "runId": "..." }`

- [ ] **Step 1: Viết kiểm thử.** Thêm sự kiện vào `ipc_contract.rs` và fixture JSON, trước `finished`. Trong `large_result_reports_the_preview_limit`, đếm `Truncated`: đúng 1 và tới trước `Finished`. Trong `ResultsPreview.test.tsx`, trạng thái `running` với `truncated: true` hiện `The preview limit is reached. The query is still running; cancel it if you do not need the remaining rows.`; trạng thái `succeeded` không hiện câu này.
- [ ] **Step 2: Chạy, chờ FAIL**: `npx vitest run src/features/results` và `RT --test ipc_contract`
- [ ] **Step 3: Phát sự kiện** ở cả hai nơi `ResultBatch::row` đặt `truncated = true`, qua một hàm riêng tư chung. `updateResult` trả `{ ...result, truncated: true }`.
- [ ] **Step 4: Chạy lại, chờ PASS**, kèm `npx playwright test results.spec.ts`.
- [ ] **Step 5: Commit** `Tell users as soon as a result reaches the preview limit`

### Task 17: Cache cột cho autocomplete

**Files:**
- Modify: `src-tauri/src/catalog.rs`, `src-tauri/src/sql_assist.rs` (`RelationColumns` thêm `Clone`), `src-tauri/src/ipc.rs:173-262`
- Test: unit test trong `catalog.rs`

**Interfaces:**
- Produces:

```rust
impl Catalog {
    /// Trả các mục còn hạn và bỏ chúng khỏi `references`.
    pub fn cached_columns(&self, connection_id: &str, references: &mut BTreeSet<(Option<String>, String)>, now: Instant) -> Vec<ResolvedColumns>;
    /// Không lưu nếu `revision` đã đổi kể từ lúc bắt đầu tải.
    pub fn remember_columns(&self, connection_id: &str, revision: u64, columns: &[ResolvedColumns], now: Instant);
}
```

- [ ] **Step 1: Viết `column_cache_expires_and_follows_the_connection`.** Với một mục đã lưu: đọc sau 59 giây thì có và `references` rỗng; sau 61 giây thì không có và `references` còn nguyên; sau `clear(connection_id)` thì không có; kết nối khác không đọc được; `remember_columns` với `revision` cũ không lưu gì.
- [ ] **Step 2: Chạy, chờ FAIL**: `RT --lib catalog`
- [ ] **Step 3: Viết hai hàm.** Bảng băm nằm trong `Snapshot`, khóa `(connection_id, schema yêu cầu, tên)`. `clear` và nhánh `refresh` của `list_children_with_credentials` xóa mọi mục của kết nối đó. Mục hết hạn bị xóa khi đọc.
- [ ] **Step 4: Dùng trong `sql_columns`.** Hàm nhận thêm `&Catalog`; chỉ lấy mật khẩu và kết nối khi còn `references` chưa có. `inspect_sql` nhận thêm `State<'_, Catalog>`; giao diện không đổi.
- [ ] **Step 5: Chạy lại, chờ PASS**, kèm `RT --test sql_assist` và `RT --test engines`.
- [ ] **Step 6: Commit** `Reuse resolved columns for autocomplete and SQL inspection`

### Task 18: MySQL tin kho chứng chỉ hệ điều hành

**Files:**
- Modify: `src-tauri/src/driver/mysql.rs:24-35`
- Test: unit test trong `mysql.rs`; `src-tauri/tests/engines.rs` (kiểm thử TLS có sẵn)

**Interfaces:**
- Produces: `fn usable_roots(certificates: Vec<CertificateDer<'static>>) -> Vec<Vec<u8>>`

- [ ] **Step 1: Viết `unreadable_system_certificates_are_skipped`**: `usable_roots(vec![CertificateDer::from(vec![1, 2, 3])])` trả danh sách rỗng.
- [ ] **Step 2: Chạy, chờ FAIL** (chưa có hàm): `RT --lib unreadable_system`
- [ ] **Step 3: Viết hàm và nối kết quả vào danh sách `with_root_certs`.** Giữ chứng chỉ khi `RootCertStore::empty().add(cert.clone()).is_ok()`. Nguồn là `rustls_native_certs::load_native_certs().certs`. Comment một dòng: mysql_async dừng kết nối ở chứng chỉ đầu tiên không đọc được.
- [ ] **Step 4: Chạy lại, chờ PASS**, kèm `RT --test engines -- --ignored mysql_connection_metadata` (sai tên máy chủ vẫn bị từ chối).
- [ ] **Step 5: Commit** `Trust operating system certificates for MySQL TLS`

### Task 19: Hoàn thiện giao diện tiếng Việt

**Files:**
- Modify: `src/features/history/HistoryPanel.tsx`, `src/features/editor/SnippetsPanel.tsx`, `src/features/results/CellInspector.tsx`, `src/app/locales/vi-VN.ts`
- Test: `tests/e2e/locale.spec.ts`

- [ ] **Step 1: Viết `vietnamese_panels_are_translated`.** Chọn `vi-VN`, mở từng phần rồi kiểm tra: hộp thoại `Lịch sử truy vấn` có ô `Tìm trong lịch sử` và nút `Đóng lịch sử`; hộp thoại `Đoạn SQL mẫu và dấu trang` có ô `Tên đoạn SQL mẫu`; khung `Xem ô dữ liệu` có nút `Sao chép giá trị ô`.
- [ ] **Step 2: Chạy, chờ FAIL**: `npx playwright test locale.spec.ts`
- [ ] **Step 3: Dùng `useMessage()` cho mọi chữ và `aria-label` cố định trong ba file**, thêm bản dịch. `NULL` giữ nguyên.
- [ ] **Step 4: Chạy lại, chờ PASS**, kèm toàn bộ `npm run test:e2e` (nhãn tiếng Anh không đổi).
- [ ] **Step 5: Commit** `Translate history, snippets and the cell inspector`

---

# Giai đoạn 4

### Task 20: Tách phiên console khỏi `App.tsx`

**Files:**
- Create: `src/app/useConsoleSessions.ts`
- Modify: `src/app/App.tsx`, `src/app/workspaceModel.ts` (nhận `ConsoleTab` chuyển từ `App.tsx` để hook không import ngược)

**Interfaces:**
- Consumes: `holdsWork` (Task 2)
- Produces:

```ts
export function useConsoleSessions(options: {
  profiles: ConnectionProfile[];
  changeTab(id: string, update: (tab: ConsoleTab) => ConsoleTab): void;
  notify(message: string): void;
  t(message: string): string;
}): {
  hasSession(id: string): boolean;
  isBusy(id: string): boolean; // truy vấn hoặc công cụ SQL đang chạy
  holdsWork(tab: ConsoleTab): boolean;
  liveStatuses(ids: string[]): Promise<SessionStatus[]>;
  run(tab: ConsoleTab, mode?: QueryMode): Promise<void>;
  cancel(id: string): void;
  transaction(tab: ConsoleTab, action: TransactionAction): Promise<void>;
  explain(tab: ConsoleTab, sql: string, mode: ExplainMode, confirmed?: boolean): void;
  close(id: string): void; // bỏ truy vấn, acknowledgement và phiên
};
```

- [ ] **Step 1: Ghi lại mốc.** `npm run check` và `npm run test:e2e` phải PASS trước khi sửa.
- [ ] **Step 2: Chuyển nguyên văn** `forgetSession`, `runStatement`, `consoleTool`, `transaction`, `executeExplain`, `cancelStatement` và các ref `sessions`, `runs`, `sessionTools`, `acknowledgements` sang hook. `prepareExplain` ở lại `App.tsx` vì nó đọc vùng chọn của editor.
- [ ] **Step 3: Thay mọi chỗ dùng ref trong `App.tsx`** bằng hàm của hook. Đóng tab, đổi kết nối, lưu, xóa kết nối đều gọi `close(id)`.
- [ ] **Step 4: Chạy `npm run check` và `npm run test:e2e`, chờ PASS** mà không sửa file kiểm thử nào.
- [ ] **Step 5: Commit** `Move console session handling out of App`

---

## Kiểm tra cuối

- [ ] `npm run check`, `npm run test:e2e`, `cargo fmt --manifest-path src-tauri/Cargo.toml --check` sạch.
- [ ] CI xanh ở cả bốn job, gồm clippy `-D warnings`.
- [ ] Trên Windows, bằng tay: mở ứng dụng lần hai thì cửa sổ cũ hiện lên; đóng tab khi đang `BEGIN` thì được hỏi; hủy một export lớn thì file cũ còn nguyên.
- [ ] Cập nhật yêu cầu F4 (giới hạn 120 giây cấu hình được) trong `docs/superpowers/specs/2026-12-26-rowquill-product-spec.md`.
