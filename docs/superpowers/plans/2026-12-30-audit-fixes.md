# Sửa 20 phát hiện audit Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Sửa 20 phát hiện audit bằng thay đổi nhỏ, mỗi thay đổi có kiểm thử riêng.

**Architecture:** Sửa tại chỗ trong lexer, driver và component hiện có. Code mới chỉ gồm vài hàm thuần, một lớp bọc bắt panic và hook `useWorkspacePersistence`. Bốn giai đoạn, mỗi giai đoạn phát hành được.

**Tech Stack:** Rust 2024, Tauri 2.13, tokio-postgres 0.7.19, mysql_async 0.37.1, rusqlite 0.44, React 19, TypeScript 7, vitest, Playwright.

**Spec:** `docs/superpowers/specs/2026-12-30-audit-fixes-design.md`

## Global Constraints

- PostgreSQL 16–18, MySQL 8.4, SQLite. Không thêm dependency, không thêm lệnh Tauri.
- Chuỗi giao diện mới đi qua `t()` hoặc `localizeMessage`, có bản dịch trong `src/app/locales/vi-VN.ts`. Mã lỗi mới có bản dịch trong `viErrors`, trừ `debug_failed`: bản dịch theo mã sẽ che mất thông báo của máy chủ.
- Khi bộ tách câu lệnh không chắc, nó trả về đoạn lớn hơn hoặc từ chối, không trả về mảnh bên trong.
- Giới hạn đã biết ghi bằng comment `shortcut: <giới hạn>, <khi nào nâng cấp>`.
- Làm trên nhánh riêng `audit-fixes`, không commit vào `main`. Commit message không có dòng `Co-Authored-By`. Chỉ đẩy nhánh khi người dùng đồng ý.
- Trước mỗi commit: `npm run check` và `cargo fmt --manifest-path src-tauri/Cargo.toml --check`.
- `RT` là `cargo +stable-x86_64-pc-windows-msvc test --locked --no-default-features --manifest-path src-tauri/Cargo.toml`, chạy trong "x64 Native Tools Command Prompt for VS" với `CARGO_TARGET_DIR=%TEMP%\rq-msvc-target`. Toolchain GNU mặc định trên máy này không build được `libz-sys`.
- `RC` là `cargo +stable-x86_64-pc-windows-msvc check --locked --manifest-path src-tauri/Cargo.toml --all-targets`. Chạy sau khi sửa `lib.rs` hoặc file `ipc*.rs`, vì `RT` không biên dịch feature `desktop`. Cần thư mục `dist`, tạo bằng `npm run build`.
- Kiểm thử đánh dấu **CI** cần PostgreSQL, MySQL hoặc pldebugger. Với các kiểm thử này, bước "thấy FAIL" là một commit chỉ chứa kiểm thử, đẩy trước commit sửa. Tên kiểm thử trong `schema_tools.rs` phải bắt đầu bằng `postgres_`, `mysql_` hoặc `sqlite_` để đúng job chạy.
- Trên Windows, chạy e2e với `ROWQUILL_BROWSER_CHANNEL=msedge`, từ `D:\Source\rowquill`.

## Review Focus

1. Procedure MySQL có cột tên `end` trong thân: con trỏ vẫn nhận cả câu, không nhận mảnh → Task 3.
2. Chuyển tab qua lại nhiều lần giữa hai tab cùng có lỗi: con trỏ của cả hai đứng yên → Task 6.
3. Giá trị `0x` rỗng (BLOB độ dài 0) xuất rồi nhập lại vẫn là BLOB rỗng → Task 7.
4. Cột số có `NULL` xen giữa: vẫn sắp theo số → Task 10.
5. Người dùng đổi ngôn ngữ ngay khi ứng dụng vừa mở: snippet đã lưu còn nguyên → Task 16.

## Bảng đối chiếu

| Giai đoạn | Task → phát hiện |
|---|---|
| 1. Chạy nhầm, kẹt phiên | 1 → 1; 2 → 1, 17; 3 → 2; 4 → 4; 5 → 3; 6 → 5 |
| 2. Dữ liệu sai | 7, 8 → 6; 9 → 7; 10 → 8; 11 → 16; 12 → 20 |
| 3. MySQL, bộ nhớ, gợi ý | 13 → 10, 11; 14 → 12; 15 → 13 |
| 4. Lưu trữ, giao diện, tài liệu | 16 → 9, 15, 18; 17 → 19; 18 → 14 |

Thứ tự bắt buộc: 1 → 2; 3 → 13 (thông báo của Task 3 chỉ hữu ích trọn vẹn khi MySQL chạy được `CREATE PROCEDURE`); 11 → 16 → 17 (cùng sửa `App.tsx`). Các task khác độc lập.

---

# Giai đoạn 1

### Task 1: Panic không làm treo phiên

**Files:**
- Modify: `src-tauri/src/sql_span.rs` (`statements`), `src-tauri/src/query.rs`, `src-tauri/src/session.rs:342-353`, `src/app/locales/vi-VN.ts`
- Test: `src-tauri/tests/sql_span.rs`, `mod tests` trong `src-tauri/src/query.rs`

**Interfaces:**
- Produces, trong `query.rs`:

```rust
pub(crate) async fn contained(
    run: &Run,
    work: impl Future<Output = (QueryEvent, bool)>,
) -> (QueryEvent, bool);
```

- [ ] **Step 1: Viết kiểm thử trong `tests/sql_span.rs`**

```rust
#[test]
fn trailing_unicode_whitespace_does_not_invert_the_range() {
    for sql in ["SELECT 1;\u{a0}", "SELECT 1; \u{a0}", "SELECT 1; \u{3000}\n"] {
        let end = sql.encode_utf16().count() as u32;
        for caret in [0, end] {
            let span = resolve_statement(sql, selection(caret, caret)).unwrap();
            assert_eq!((span.start_utf16, span.end_utf16), (0, 9), "{sql:?} at {caret}");
        }
    }
    let span = resolve_statement("SELECT 1\u{a0}", selection(9, 9)).unwrap();
    assert_eq!((span.start_utf16, span.end_utf16), (0, 8));
}
```

Thêm trong `mod tests` mới của `sql_span.rs`: `script_ranges("SELECT 1; \u{a0}").unwrap() == [0..9]`. Script không được gửi riêng dấu cách lạ lên máy chủ như một câu lệnh.

- [ ] **Step 2: Viết kiểm thử trong `query.rs`** `a_panic_becomes_a_failed_run_that_closes_the_session`, tạo `Run` như kiểm thử có sẵn:

```rust
let (event, closed) = contained(&run, async { panic!("boom") }).await;
assert!(closed);
let QueryEvent::Finished { status, error, session_closed, .. } = event else { panic!() };
assert_eq!(status, RunStatus::Failed);
assert_eq!(error.unwrap().code, "internal");
assert!(session_closed);
```

- [ ] **Step 3: Chạy, chờ FAIL**: `RT --test sql_span trailing_unicode` (panic hoặc sai khoảng) và `RT --lib a_panic_becomes` (chưa có `contained`).
- [ ] **Step 4: Trong `statements`, khi chưa bắt đầu câu lệnh (`start.is_none()`), bỏ qua ký tự có `char::is_whitespace()`** giống khoảng trắng ASCII. `trim_end()` ở dòng 288 giữ nguyên: câu lệnh không còn bắt đầu bằng khoảng trắng nên khoảng cắt không thể ngược.
- [ ] **Step 5: Viết `contained`** bằng `AssertUnwindSafe(work).catch_unwind()` của `futures_util::FutureExt`. Khi panic, trả `finished(run, RunStatus::Failed, started, &Progress::default(), Some(error), true)` với mã `internal` và thông báo `RowQuill hit an internal error during this query and closed the session. Verify the database before repeating a write.`
- [ ] **Step 6: Bọc khối `match &driver { … }` ở `session.rs:343-349`** bằng `query::contained(&run, async { … }).await`. Phần dọn registry phía sau giữ nguyên.
- [ ] **Step 7: Chạy lại, chờ PASS**, kèm `RT --lib --test sql_span --test sql_ide --test engines`.
- [ ] **Step 8: Commit** `Contain panics in a query run and accept trailing Unicode whitespace`

### Task 2: Lỗi mã hóa ký tự và COPY có thông báo đúng

**Files:**
- Modify: `src-tauri/src/query.rs` (`receive_query`, `ResultBatch::row`, `sql_error`, `outcome`), `src/app/locales/vi-VN.ts`
- Test (**CI**): `src-tauri/tests/query_pg.rs`

**Interfaces:**
- Produces, trong `query.rs`: `fn cells(row: &SimpleQueryRow) -> Result<Vec<Option<String>>, tokio_postgres::Error>`; `ResultBatch::accepts(&self) -> bool` (phủ định điều kiện thoát sớm hiện có của `row`)

- [ ] **Step 1: Viết hai kiểm thử.** Thêm helper `outcome(sessions, session, sql) -> (RunStatus, Option<AppError>, bool)` đọc tới `Finished`.

```rust
// text_outside_utf8_fails_without_ending_the_session
execute(&sessions, &id, "SET client_encoding = 'LATIN1'").await;
let (status, error, closed) = outcome(&sessions, &id, "SELECT chr(233)").await;
assert_eq!((status, error.unwrap().code, closed), (RunStatus::Failed, "result_encoding", false));
execute(&sessions, &id, "SET client_encoding = 'UTF8'").await;
assert_eq!(execute(&sessions, &id, "SELECT chr(233)").await.1, vec![vec![Some("é".into())]]);

// copy_streams_are_refused_and_close_the_session
for sql in ["COPY (SELECT 1) TO STDOUT", "COPY pg_temp.copied FROM STDIN"] {
    let id = connect(&sessions).await;
    execute(&sessions, &id, "CREATE TEMP TABLE copied(n integer)").await;
    let (_, error, closed) = outcome(&sessions, &id, sql).await;
    assert_eq!(error.unwrap().code, "copy_stream", "{sql}");
    assert!(closed);
    assert!(!sessions.alive(OWNER, &id));
}
```

- [ ] **Step 2: Đẩy commit kiểm thử, chờ FAIL** ở job `postgres`.
- [ ] **Step 3: Viết `cells` bằng `row.try_get`.** Trong nhánh `Row`, chỉ giải mã khi `batch.accepts()`. Lỗi giải mã đi qua đúng đường của lỗi stream: `batch.flush()`, `drain_notices`, trả `Err`.
- [ ] **Step 4: Phân loại lỗi không đến từ database trong `sql_error`:**

| Điều kiện | Mã | Thông báo |
|---|---|---|
| `error.is_closed()` | `network` | giữ nguyên |
| `source()` là `std::str::Utf8Error` | `result_encoding` | `The result contains text that is not UTF-8. Run SET client_encoding = 'UTF8' and try again.` |
| còn lại | `copy_stream` | `The server asked for a data stream, as COPY … FROM STDIN does. The console cannot provide one, so the session was closed.` |

- [ ] **Step 5: `outcome` coi `copy_stream` là phiên đã đóng** (`closed = true`), giữ cách tính cho hai trường hợp kia.
- [ ] **Step 6: Chờ PASS** ở cả ba phiên bản PostgreSQL trên CI. Tại máy: `RT --lib`.
- [ ] **Step 7: Commit** `Report result encoding and COPY stream errors accurately`

### Task 3: Con trỏ trong thân routine nhận cả câu lệnh

**Files:**
- Modify: `src-tauri/src/sql_span.rs` (`statements`), `src/app/locales/vi-VN.ts`
- Test: `src-tauri/tests/engines.rs` (cạnh `sqlite_trigger_body_never_resolves_to_a_standalone_write`)

**Interfaces:**
- Produces: `resolve_for_engine` có thể trả mã lỗi mới `compound_statement`. Chữ ký không đổi.

- [ ] **Step 1: Viết kiểm thử.** Helper `at(engine, sql, needle) -> Result<String, &'static str>` đặt con trỏ tại `needle`, trả đoạn SQL hoặc mã lỗi.

```rust
#[test]
fn a_routine_body_never_resolves_to_an_inner_statement() {
    let whole = |engine, routine: &str, needle| {
        let sql = format!("SELECT 1;\n{routine}\nSELECT 2;");
        assert_eq!(at(engine, &sql, needle).as_deref(), Ok(routine), "{routine}");
        assert_eq!(at(engine, &sql, "SELECT 2").as_deref(), Ok("SELECT 2;"), "{routine}");
    };
    use Engine::{Mysql, Postgres};
    whole(Postgres, "CREATE FUNCTION f() RETURNS void BEGIN ATOMIC\nDELETE FROM a;\nDELETE FROM b;\nEND;", "DELETE FROM b");
    whole(Postgres, "CREATE FUNCTION f() RETURNS int BEGIN ATOMIC\nSELECT CASE WHEN true THEN 1 END;\nDELETE FROM b RETURNING 1 AS end;\nEND;", "DELETE FROM b");
    whole(Postgres, "CREATE RULE r AS ON INSERT TO a DO ALSO (DELETE FROM b; DELETE FROM c);", "DELETE FROM c");
    whole(Mysql, "CREATE PROCEDURE p() BEGIN DELETE FROM a; DELETE FROM b; END;", "DELETE FROM b");
    whole(Mysql, "CREATE DEFINER='u'@'%' TRIGGER t BEFORE INSERT ON a FOR EACH ROW BEGIN IF NEW.n < 0 THEN SET NEW.n = 0; END IF; DELETE FROM b; END;", "DELETE FROM b");
    whole(Mysql, "CREATE PROCEDURE p() BEGIN CASE x WHEN 1 THEN DELETE FROM a; ELSE DELETE FROM b; END CASE; DELETE FROM c; END;", "DELETE FROM c");
    whole(Mysql, "CREATE PROCEDURE p() BEGIN SELECT start, end FROM a; DELETE FROM b; END;", "DELETE FROM b");
    whole(Mysql, "CREATE EVENT e ON SCHEDULE EVERY 1 DAY DO DELETE FROM b;", "DELETE FROM b");
}

#[test]
fn mysql_refuses_the_caret_when_a_body_has_no_clear_end() {
    for sql in [
        "CREATE TRIGGER t BEFORE INSERT ON a FOR EACH ROW IF NEW.n < 0 THEN SET NEW.n = 0; DELETE FROM b; END IF;",
        "DELIMITER //\nCREATE PROCEDURE p() BEGIN DELETE FROM a; DELETE FROM b; END//",
    ] {
        assert_eq!(at(Engine::Mysql, sql, "DELETE FROM b"), Err("compound_statement"));
    }
    assert_eq!(at(Engine::Mysql, "SELECT 1;\nDELIMITER //\nSELECT 2//", "SELECT 1").as_deref(), Ok("SELECT 1;"));
}
```

Thêm vào `mod tests` của `sql_span.rs` (Task 1), dùng `script_ranges`: script gồm hàm `BEGIN ATOMIC` hai câu và `SELECT 2;` cho ra đúng 2 đoạn.

- [ ] **Step 2: Chạy, chờ FAIL**: `RT --test engines a_routine_body` và `RT --test engines mysql_refuses`.
- [ ] **Step 3: Thêm trạng thái khối vào `statements`.** Trạng thái đặt lại khi bắt đầu một câu lệnh. Chỉ bật khi từ đầu câu là `CREATE`, hoặc `ALTER` với MySQL. Từ nằm trong chuỗi, comment hay dấu nháy định danh không được tính, vì lexer đã bỏ qua chúng.

```text
stack: Vec<Block>      Block = Case | Body
parens                 chỉ tính với PostgreSQL
fresh                  đúng ngay sau `;` bên trong khối, hoặc ngay sau từ mở Body
routine                MySQL: đã gặp PROCEDURE, FUNCTION, TRIGGER hoặc EVENT

Gặp một từ:
  PostgreSQL, BEGIN và từ kế tiếp là ATOMIC  -> push Body, bỏ qua ATOMIC, fresh = true
  MySQL và routine, BEGIN                    -> push Body, fresh = true
  CASE, khi stack khác rỗng hoặc routine     -> push Case
  END, đỉnh là Case                          -> pop; nếu từ kế tiếp là CASE thì bỏ qua từ đó
  END, đỉnh là Body, fresh                   -> pop, trừ khi từ kế tiếp là IF, LOOP, WHILE, REPEAT, CASE
  MySQL, routine, stack rỗng, gặp THEN, WHILE, LOOP, REPEAT -> Err(compound_statement)
  mọi từ, chuỗi hoặc ký hiệu khác            -> fresh = false
Gặp `;`:
  stack khác rỗng hoặc parens > 0            -> không tách, fresh = true
  còn lại                                    -> tách như hiện tại
```

Với MySQL, câu lệnh có từ đầu là `DELIMITER` trả `Err(compound_statement)`. Dùng lại `sqlite_word` để đọc từ kế tiếp. Thông báo: `Select the whole routine definition to run it. RowQuill cannot tell where this statement ends.`

- [ ] **Step 4: Chạy lại, chờ PASS**, kèm toàn bộ `RT --lib --test sql_span --test engines --test sql_ide --test sql_assist`.
- [ ] **Step 5: Commit** `Keep routine bodies whole when running at the cursor`

### Task 4: Debugger kết thúc đúng khi routine báo lỗi

**Files:**
- Modify: `src-tauri/src/debugger/mod.rs` (`Wait`, `wait_for`, `drive`, `server_error`), `src-tauri/src/ipc_debugger.rs:182-215`
- Test: `mod tests` mới trong `debugger/mod.rs`; **CI**: `src-tauri/tests/plpgsql_debugger.rs`

**Interfaces:**
- Produces:

```rust
enum Wait<T> { TargetDone(Result<(), AppError>), Data(T) }
fn routine_error(error: tokio_postgres::Error) -> AppError; // mã debug_failed
```

- [ ] **Step 1: Viết unit test `a_finished_target_is_reported_without_polling_it_again`**: gọi `wait_for` với `execution` là `std::future::ready(Ok(1))` đã `pin!` và `operation` là `std::future::pending()`. Mong `Ok(Wait::TargetDone(Ok(())))`.
- [ ] **Step 2: Viết kiểm thử CI `a_routine_error_ends_the_session_and_keeps_its_message`** theo mẫu dựng schema có sẵn, với hàm:

```sql
CREATE FUNCTION {schema}.fails(n integer) RETURNS integer LANGUAGE plpgsql AS $body$
BEGIN
  n := n + 1;
  RAISE EXCEPTION 'order % is locked', n USING ERRCODE = '55000';
END;
$body$;
```

Chạy hai lần liên tiếp, một lần chỉ `Continue`, một lần `StepOver` tới khi kết thúc. Mỗi lần: `error.code == "debug_failed"`, `error.message == "order 8 is locked"` với đối số `7`, `error.details` chứa `55000`, và không còn backend `RowQuill debug%`.

- [ ] **Step 3: Chạy, chờ FAIL**: `RT --lib a_finished_target`; đẩy commit kiểm thử cho CI.
- [ ] **Step 4: Sửa `wait_for`** để nhánh `execution` trả `Ok(Wait::TargetDone(result.map(|_| ()).map_err(routine_error)))`, không dùng `?`. `routine_error` lấy `as_db_error()`: thông báo nguyên văn, `details` là `SQLSTATE …`; không phải lỗi database thì gọi `server_error`.
- [ ] **Step 5: Sửa ba nơi gọi trong `drive`:**
  - Chờ địa chỉ: `TargetDone(result)` → `result?`, rồi lỗi `debug_extension` như cũ.
  - Chờ lệnh khi đang dừng: `TargetDone(result)` → `result?`, rồi lỗi `debug_connection` như cũ.
  - Sau khi bước: `TargetDone(result)` → `return result`. Nhánh `Err` vẫn poll `execution`, lúc này chắc chắn chưa xong; đổi `server_error` ở đó thành `routine_error`.
- [ ] **Step 6: Trong `ipc_debugger.rs`, bọc đoạn tính `end`** (từ `let resolved` tới hết `match resolved`) bằng `AssertUnwindSafe(async { … }).catch_unwind()`. Panic trả `Err` mã `internal`, thông báo `RowQuill hit an internal error while debugging. Reopen the debugger.` Các bước `finish`, `complete.send`, `updates.send` phía sau luôn chạy.
- [ ] **Step 7: Chạy lại, chờ PASS**: `RT --lib`, `RC`, và CI trên PostgreSQL 16–18.
- [ ] **Step 8: Commit** `End the debugger cleanly when the routine raises an error`

### Task 5: Chặn nạp lại trang và dọn phiên mồ côi

**Files:**
- Modify: `src-tauri/tauri.conf.json:14`, `src-tauri/src/lib.rs`, `src-tauri/src/session.rs`, `src-tauri/src/ipc_debugger.rs`, `src/main.tsx`
- Test: `src-tauri/tests/engines.rs`, `tests/e2e/workspace.spec.ts`

**Interfaces:**
- Produces: `Sessions::close_owner(&self, owner: &str)` (`pub`); `DebuggerJobs::close_owner(&self, owner: &str)` (`pub(crate)`)

- [ ] **Step 1: Viết `closing_an_owner_ends_only_its_sessions`** với file SQLite tạm: mở hai phiên cho `"test"` và một phiên cho `"other"`, chạy trên phiên đầu một truy vấn `WITH RECURSIVE` dài, gọi `sessions.close_owner("test")`. Mong truy vấn kết thúc với `RunStatus::Disconnected`; `alive` trả `false` cho hai phiên của `"test"` và `true` cho phiên của `"other"`.
- [ ] **Step 2: Viết e2e `the page context menu opens only in text fields`**: gửi `contextmenu` có `cancelable: true` lên `.statusbar` hoặc vùng không nhập liệu, mong `defaultPrevented === true`; gửi lên ô `Filter expanded tree`, mong `false`.
- [ ] **Step 3: Chạy, chờ FAIL**: `RT --test engines closing_an_owner`; `npx playwright test workspace.spec.ts`.
- [ ] **Step 4: Viết `Sessions::close_owner`**: trong một lần khóa registry, gỡ mọi phiên của `owner` và gọi `run.stop(Stop::Close)` cho truy vấn đang chạy, giống `close`. `DebuggerJobs::close_owner` gọi `close(owner, id)` cho workspace hiện tại nếu đúng chủ.
- [ ] **Step 5: Gọi từ `Builder::on_page_load`** khi `payload.event() == PageLoadEvent::Started`, với `webview.label()`. Lấy state bằng `try_state`, vì trang đầu tiên có thể tải trước khi `setup` gọi `manage`.
- [ ] **Step 6: Thêm `"browserAcceleratorKeys": false`** vào cửa sổ `main`.
- [ ] **Step 7: Trong `main.tsx`, thêm listener `contextmenu`** gọi `preventDefault()`, trừ khi target nằm trong `input, textarea, [contenteditable]` hoặc `getSelection()` khác rỗng.
- [ ] **Step 8: Chạy lại, chờ PASS**, kèm `RC` và `npx playwright test plpgsql-debugger.spec.ts operations.spec.ts`.
- [ ] **Step 9: Thử trên bản build** `npm run tauri build -- --no-bundle -- --locked` với `ROWQUILL_ACCEPTANCE_WORKSPACE` trỏ tới thư mục tạm. Gõ SQL, bấm `F5` và `Ctrl+R`: trang không nạp lại. Mở debugger hoặc công cụ phiên/khóa: `F5` vẫn hoạt động. Sao chép, dán, `Ctrl+A` trong editor vẫn hoạt động. Ghi kết quả vào mô tả PR.
- [ ] **Step 10: Commit** `Stop browser reload keys and close sessions left by a page load`

### Task 6: Con trỏ chỉ tới câu lỗi một lần

**Files:**
- Modify: `src/features/editor/SqlEditor.tsx:145-159`
- Test: `tests/e2e/workspace.spec.ts`

- [ ] **Step 1: Viết e2e `returning to a failed console keeps the caret`** với `mountFixture(page, { holdQuery: true })`:
  1. Console 1 có `SELECT bad;\nSELECT 2;`, con trỏ ở dòng 1, chạy, kết thúc bằng `finishQuery('failed', { error: { code: 'query', message: 'bad', retryable: false, sqlPosition: 7 } })`.
  2. Mong con trỏ ở dòng 1 cột 8.
  3. Bấm `Control+End`, mở Console 2, làm cho nó lỗi tương tự rồi cũng bấm `Control+End`.
  4. Chuyển 1 → 2 → 1 → 2. Mỗi lần kiểm tra con trỏ vẫn ở cuối văn bản và marker lỗi vẫn còn.

  Đọc vị trí từ `localStorage['rowquill.fixture.workspace']`, trường `selection.focusUtf16` của tab.
- [ ] **Step 2: Chạy, chờ FAIL**: `npx playwright test workspace.spec.ts -g "keeps the caret"`
- [ ] **Step 3: Thêm `const revealedIssues = new WeakSet<object>()` ở cấp module.** Trong effect của `props.issue`, vẫn đặt marker mỗi lần; chỉ gọi `setPosition` và `revealPositionInCenterIfOutsideViewport` khi `issue` chưa có trong tập, rồi thêm vào. Mỗi lần chạy lỗi tạo một object `issue` mới nên lần lỗi sau vẫn đưa con trỏ tới.
- [ ] **Step 4: Chạy lại, chờ PASS.**
- [ ] **Step 5: Commit** `Move the caret to a query error only once`

---

# Giai đoạn 2

### Task 7: Nhập đúng giá trị nhị phân, boolean và cột ON UPDATE

**Files:**
- Modify: `src-tauri/src/data_tools/import.rs` (`apply_import`, `importable`), `src/app/locales/vi-VN.ts`
- Test: `mod tests` mới trong `import.rs`, `src-tauri/tests/schema_tools.rs`

**Interfaces:**
- Produces, trong `import.rs`:

```rust
#[derive(Debug, PartialEq)]
enum Encoded<'a> { Text(&'a str), Bytes(Vec<u8>) }
fn encode<'a>(engine: Engine, data_type: &str, value: &'a str) -> Result<Encoded<'a>, AppError>;
```

- [ ] **Step 1: Viết unit test**

```rust
#[test]
fn values_follow_the_target_column_type() {
    use Engine::{Mysql, Sqlite};
    let encoded = |engine, kind, value| encode(engine, kind, value).unwrap();
    for (engine, kind) in [(Mysql, "varbinary(16)"), (Mysql, "longblob"), (Mysql, "bit(8)"), (Sqlite, "BLOB"), (Sqlite, "")] {
        assert_eq!(encoded(engine, kind, "0x6869"), Encoded::Bytes(b"hi".to_vec()), "{kind}");
        assert_eq!(encoded(engine, kind, "0x"), Encoded::Bytes(vec![]), "{kind}");
        assert_eq!(encoded(engine, kind, "plain"), Encoded::Text("plain"), "{kind}");
        assert_eq!(encode(engine, kind, "0x123").unwrap_err().code, "import_value", "{kind}");
        assert_eq!(encode(engine, kind, "0xzz").unwrap_err().code, "import_value", "{kind}");
    }
    assert_eq!(encoded(Mysql, "tinyint(1)", "true"), Encoded::Text("1"));
    assert_eq!(encoded(Sqlite, "BOOLEAN", "FALSE"), Encoded::Text("0"));
    assert_eq!(encoded(Sqlite, "INTEGER", "true"), Encoded::Text("1"));
    for (engine, kind) in [(Mysql, "varchar(80)"), (Sqlite, "TEXT")] {
        assert_eq!(encoded(engine, kind, "true"), Encoded::Text("true"));
        assert_eq!(encoded(engine, kind, "0x6869"), Encoded::Text("0x6869"));
    }
}

#[test]
fn only_generated_mysql_columns_are_refused() {
    for extra in ["auto_increment", "DEFAULT_GENERATED", "DEFAULT_GENERATED on update CURRENT_TIMESTAMP", "on update CURRENT_TIMESTAMP"] {
        assert!(importable(Engine::Mysql, Some(extra)), "{extra}");
    }
    for extra in ["VIRTUAL GENERATED · (`a` + 1)", "STORED GENERATED · (`a` + 1)"] {
        assert!(!importable(Engine::Mysql, Some(extra)), "{extra}");
    }
}
```

- [ ] **Step 2: Viết kiểm thử tích hợp.** `sqlite_binary_and_boolean_values_survive_export_and_import` (chạy tại máy) và `mysql_binary_boolean_and_timestamps_survive_export_and_import` (**CI**). Bảng nguồn có khóa chính, cột nhị phân chứa `X'6869'`, `X''`, `NULL`, và cột boolean. Xuất bằng `export_table`, đọc lại bằng `parse_import`, nhập vào bảng đích. Mong `compare_data` có `added + removed + changed == 0`; với SQLite, `typeof` của cột nhị phân là `blob`. Bản MySQL thêm `updated_at TIMESTAMP … ON UPDATE CURRENT_TIMESTAMP` có giá trị `2020-01-02 03:04:05`. Bản SQLite thêm JSON `[{"id":9,"active":true}]` và mong `WHERE active` trả dòng 9.
- [ ] **Step 3: Chạy, chờ FAIL**: `RT --lib -- values_follow only_generated` và `RT --test schema_tools sqlite_binary`.
- [ ] **Step 4: Viết `encode`** theo bảng ở mục 6 của spec, so tên kiểu không phân biệt hoa thường. Lỗi `import_value`: `Expected an even number of hexadecimal digits after 0x.` Thêm comment `shortcut:` về chuỗi chữ `0x…` trong cột `BLOB` của SQLite.
- [ ] **Step 5: Dùng `encode` ở nhánh MySQL và SQLite của `apply_import`.** Lấy `data_type` của cột đích từ `relation.columns` khi dựng ánh xạ. Lỗi đi qua `import_row(row.line, …)`. MySQL bind `MysqlValue::Bytes` cho cả hai biến thể; SQLite bind `Text` hoặc `Blob`. Nhánh PostgreSQL không đổi.
- [ ] **Step 6: Sửa `importable`**: cột MySQL bị loại khi `special` chứa `virtual generated` hoặc `stored generated`, không phân biệt hoa thường.
- [ ] **Step 7: Chạy lại, chờ PASS**: `RT --lib --test schema_tools`, và job `mysql-sqlite` trên CI.
- [ ] **Step 8: Commit** `Import binary, boolean and on-update columns without changing values`

### Task 8: Dòng CSV một cột rỗng không bị mất

**Files:**
- Modify: `src-tauri/src/export.rs` (`write_row`)
- Test: `src-tauri/tests/export.rs`, `src-tauri/tests/schema_tools.rs`

- [ ] **Step 1: Viết `a_single_empty_field_is_quoted`** trong `tests/export.rs`: một cột `note`, các dòng `["a"]`, `[""]`, `["b"]`. Mong file bằng đúng `note\r\na\r\n""\r\nb\r\n`. Với hai cột rỗng, dòng vẫn là `,\r\n`. Đọc lại bằng `parse_import(…, "csv")`, mong `preview().rows == 3`.
- [ ] **Step 2: Chạy, chờ FAIL**: `RT --test export a_single_empty`
- [ ] **Step 3: Sửa `write_row`**: sau vòng lặp, nếu chỉ có một trường và trường đó rỗng thì ghi `""` trước `\r\n`. Hàm này dùng chung cho xuất kết quả và xuất cả bảng.
- [ ] **Step 4: Chạy lại, chờ PASS**: `RT --test export --test schema_tools`
- [ ] **Step 5: Commit** `Quote a lone empty CSV field so the row survives import`

### Task 9: So sánh schema thấy đủ khác biệt

**Files:**
- Modify: `src-tauri/src/schema_tools/reader.rs:279-298, 466-473`
- Test (**CI**): `src-tauri/tests/schema_tools.rs`

- [ ] **Step 1: Viết `postgres_comparison_reports_index_and_trigger_options`.** Tạo hai schema có cùng bảng `items(id integer, note text)`, cùng tên index và trigger, khác tùy chọn:

| Đối tượng | Nguồn | Đích |
|---|---|---|
| `by_id` | `(id DESC NULLS LAST)` | `(id)` |
| `by_note` | `(note text_pattern_ops)` | `(note)` |
| `one_id` | `UNIQUE (id) NULLS NOT DISTINCT` | `UNIQUE (id)` |
| trigger `audit` | `DISABLE TRIGGER audit` | mặc định |

Mong định nghĩa nguồn lần lượt chứa `DESC NULLS LAST`, `text_pattern_ops`, `NULLS NOT DISTINCT`, ` · disabled`; cả ba index khác định nghĩa ở đích; `compare` báo thay đổi trên `items`. Nạp cùng schema hai lần thì `changes` rỗng.

- [ ] **Step 2: Viết `mysql_comparison_reports_unenforced_checks`**: `CONSTRAINT positive CHECK (id > 0) NOT ENFORCED`, mong định nghĩa kết thúc bằng ` · NOT ENFORCED`. Check mặc định không có hậu tố.
- [ ] **Step 3: Đẩy commit kiểm thử, chờ FAIL.**
- [ ] **Step 4: Sửa truy vấn index PostgreSQL** thành `UNIQUE` (nếu có) + `pg_catalog.regexp_replace(pg_catalog.pg_get_indexdef(i.indexrelid), '^.*? USING ', '')` + `tablespace=`. Bỏ các phần đã nằm trong định nghĩa: danh sách cột ghép tay, `key columns=`, `reloptions`, `WHERE`.
- [ ] **Step 5: Sửa truy vấn trigger**: nối `CASE t.tgenabled WHEN 'D' THEN ' · disabled' WHEN 'R' THEN ' · replica' WHEN 'A' THEN ' · always' ELSE '' END`.
- [ ] **Step 6: Sửa truy vấn check MySQL**: đọc thêm `t.ENFORCED`, nối ` · NOT ENFORCED` khi giá trị là `NO`.
- [ ] **Step 7: Chờ PASS**, gồm `postgres_schema_metadata_migration_and_transfers` và `mysql_schema_metadata_migration_and_transfers` có sẵn.
- [ ] **Step 8: Commit** `Compare index options, trigger state and unenforced checks`

### Task 10: Sắp xếp số theo giá trị

**Files:**
- Modify: `src/features/results/gridModel.ts`, `src/features/results/ResultGrid.tsx:16`
- Test: `src/features/results/ResultGrid.test.tsx`

**Interfaces:**
- Produces, trong `gridModel.ts`: `export const numberText: RegExp` (chuyển từ `ResultGrid.tsx`)

- [ ] **Step 1: Viết kiểm thử**

```ts
it('sorts a numeric column by value and leaves mixed columns in natural order', () => {
  const sorted = (values: (string | null)[], ascending = true) => {
    const rows = values.map(value => [value]);
    return orderedRows(rows, '', { column: 0, ascending }, [0]).map(id => rows[id][0]);
  };
  expect(sorted(['1.5', '-5', null, '10.5', '0.5', '-10', '1.25', '2', '0.45']))
    .toEqual(['-10', '-5', '0.45', '0.5', '1.25', '1.5', '2', '10.5', null]);
  expect(sorted(['9007199254740993', '9007199254740992', '-9007199254740993', '-9007199254740992']))
    .toEqual(['-9007199254740993', '-9007199254740992', '9007199254740992', '9007199254740993']);
  expect(sorted(['0.30000000000000000002', '0.30000000000000000001', '1e3', '2E-1']))
    .toEqual(['2E-1', '0.30000000000000000001', '0.30000000000000000002', '1e3']);
  expect(sorted(['item 10', 'item 2', '3'])).toEqual(['3', 'item 2', 'item 10']);
});
```

- [ ] **Step 2: Chạy, chờ FAIL**: `npx vitest run src/features/results/ResultGrid.test.tsx`
- [ ] **Step 3: Sửa `orderedRows`.** Quyết định một lần cho cả cột: `rows.every(row => row[column] == null || numberText.test(row[column]))`. Nếu là cột số, so `Number(a)` với `Number(b)` bằng `<` và `>`. Khi bằng nhau và cả hai không có số mũ, so chính xác: tách phần nguyên và phần thập phân, đệm phần thập phân bằng `0` cho cùng độ dài, ghép lại rồi so bằng `BigInt`. Xử lý `NULL` và thứ tự ổn định giữ nguyên.
- [ ] **Step 4: Chạy lại, chờ PASS**, gồm `filters and sorts by stable row IDs without rounding large integers` có sẵn và `npx playwright test results.spec.ts`.
- [ ] **Step 5: Commit** `Sort numeric result columns by value`

### Task 11: Mở file từ Git dùng nội dung mới

**Files:**
- Modify: `src/app/App.tsx` (`openGitFile`), `src/app/locales/vi-VN.ts`, `tests/e2e/mvpFixture.ts`
- Test: `tests/e2e/operations.spec.ts`

- [ ] **Step 1: Cho fixture đổi nội dung file.** Thêm `setGitFile(text: string)` vào `__rowquillFixture`; `open_git_sql` trả nội dung này, mặc định `SELECT 30;`.
- [ ] **Step 2: Viết e2e `opening a Git file refreshes a clean tab and keeps edits`**: mở `orders.sql`; đặt nội dung thành `SELECT 40;`; mở lại từ Git, mong editor có `SELECT 40;` và tab không có chấm `Unsaved changes`. Gõ `SELECT 41;`, đặt nội dung thành `SELECT 50;`, mở lại, mong editor giữ `SELECT 41;` và thông báo `This file differs from the version on disk. Your unsaved edits were kept.`
- [ ] **Step 3: Chạy, chờ FAIL**: `npx playwright test operations.spec.ts -g "refreshes a clean tab"`
- [ ] **Step 4: Sửa nhánh `existing`** trong `openGitFile`. Chuẩn hóa bằng `importSqlText(file.text)`. Tab sạch (`text === savedText`) nhận `text`, `savedText`, `eol` mới, và `selection` được giới hạn trong độ dài văn bản mới. Tab có sửa mà `text` khác nội dung mới thì hiện thông báo qua `t()`.
- [ ] **Step 5: Chạy lại, chờ PASS**, gồm kiểm thử `reviews Git layers by keyboard and reopens an existing SQL draft`.
- [ ] **Step 6: Commit** `Refresh a clean tab when its file is opened from Git`

### Task 12: Giữ CRLF khi sửa ô

**Files:**
- Modify: `src/features/table/TableTab.tsx` (`CellEditor`)
- Test: `src/features/table/TableTab.test.tsx`

- [ ] **Step 1: Viết `keeps Windows line endings in an edited cell`** theo mẫu dựng `page` có sẵn, thêm cột `note` kiểu `text`, giá trị `'one\r\ntwo'`. Sửa ô thành `'one\ntwo\nthree'`, áp dụng, rồi kiểm tra đối số của `ipc.applyTableEdits` có giá trị `'one\r\ntwo\r\nthree'`. Với ô `'one\ntwo'`, giá trị gửi đi giữ `\n`.
- [ ] **Step 2: Chạy, chờ FAIL**: `npx vitest run src/features/table/TableTab.test.tsx`
- [ ] **Step 3: Trong `onSubmit` của `CellEditor`**, nếu `initial` chứa `\r\n` thì gửi `value.replace(/\r?\n/g, '\r\n')`.
- [ ] **Step 4: Chạy lại, chờ PASS.**
- [ ] **Step 5: Commit** `Keep CRLF line endings in edited cells`

---

# Giai đoạn 3

### Task 13: Console MySQL chạy lệnh không prepare được và giữ phiên khi có tham số

**Files:**
- Modify: `src-tauri/src/driver/mysql.rs` (`query_error`, `receive`, `receive_prepared`), `README.md`, `src/app/locales/vi-VN.ts`
- Test (**CI**): `src-tauri/tests/engines.rs`

**Interfaces:**
- Produces: `receive_prepared` đổi thành `async fn receive_rows<P: Protocol>(result: QueryResult<'_, '_, P>, run: &Run, progress: &mut Progress) -> Result<(), Error>`, dùng chung cho hai giao thức

- [ ] **Step 1: Viết ba kiểm thử** với `mysql_fixture`, `query`, `start`, `finish` có sẵn:

```rust
// mysql_placeholders_keep_the_session: chạy `SET autocommit = 0` và một INSERT trước.
for sql in ["SELECT ?", "SELECT :id"] {
    let (finished, _) = finish(&sessions, start(&sessions, &session, sql)).await;
    let QueryEvent::Finished { status, error, session_closed, .. } = finished else { panic!() };
    assert_eq!((status, error.unwrap().code, session_closed), (RunStatus::Failed, "mysql_parameters", false));
}
assert_eq!(sessions.transaction_status("test", &session).await, SessionStatus::InTransaction);

// mysql_runs_statements_that_cannot_be_prepared
query(&sessions, &session, "START TRANSACTION").await;
assert_eq!(sessions.transaction_status("test", &session).await, SessionStatus::InTransaction);
query(&sessions, &session, "ROLLBACK").await;
query(&sessions, &session, &format!("CREATE PROCEDURE {name}() BEGIN SELECT 1 AS a; SELECT 2 AS b; END")).await;
query(&sessions, &session, &format!("CALL {name}()")).await;

// mysql_text_fallback_never_runs_a_second_statement: bảng có một dòng.
for sql in ["START TRANSACTION; DELETE FROM {table}", "LOCK TABLES {table} WRITE; DELETE FROM {table}"] {
    let (finished, _) = finish(&sessions, start(&sessions, &session, &sql.replace("{table}", &table))).await;
    assert!(matches!(finished, QueryEvent::Finished { status: RunStatus::Failed, .. }), "{finished:?}");
}
assert_eq!(query(&sessions, &session, &format!("SELECT COUNT(*) FROM {table}")).await, vec![vec![Some("1".into())]]);
```

Trong `mysql_session_reports_transaction_state`, thay `eprintln!` ở dòng 636 bằng assert `Succeeded` và `InTransaction`.

- [ ] **Step 2: Đẩy commit kiểm thử, chờ FAIL** ở job `mysql-sqlite`. Kiểm thử thứ ba phải PASS cả trước và sau khi sửa.
- [ ] **Step 3: Tham số.** Sau `conn.prep`, nếu `statement.num_params() > 0` thì đóng statement và trả `Error::Driver(DriverError::StmtParamsMismatch { required, supplied: 0 })` với `closed = false`. `query_error` đổi riêng biến thể này thành `mysql_parameters`: `This SQL contains placeholders such as ? or :name. Replace them with values before running it.`
- [ ] **Step 4: Lệnh không prepare được.** Khi `prep` trả `Error::Server` có `code == 1295`, gọi `conn.query_iter(sql)` rồi `receive_rows`. Comment nêu lý do: máy chủ đã phân tích toàn bộ văn bản như một câu lệnh trước khi trả 1295. Mọi lỗi `prep` khác giữ nguyên.
- [ ] **Step 5: Chờ PASS.** Nếu kiểm thử thứ ba hỏng, bỏ Step 4 và hai kiểm thử liên quan, ghi giới hạn vào README, báo người dùng.
- [ ] **Step 6: README**: sau dòng 27, thêm một câu nêu console MySQL chạy một câu lệnh mỗi lần, hỗ trợ `START TRANSACTION` và `CREATE PROCEDURE`, không hiểu lệnh `DELIMITER` của client `mysql`.
- [ ] **Step 7: Commit** `Run MySQL statements that cannot be prepared and keep sessions on placeholders`

### Task 14: Duyệt bảng PostgreSQL đọc từng dòng

**Files:**
- Modify: `src-tauri/src/postgres/table.rs:401-435`
- Test (**CI**): `src-tauri/tests/table_edits_pg.rs`

- [ ] **Step 1: Viết `a_page_over_the_size_limit_leaves_the_connection_usable`**: bảng 101 dòng, mỗi dòng `repeat('x', 1000000)`. `browse` với `page_size` 100 trả lỗi `table_page_size`; ngay sau đó, cùng client, `page_size` 10 trả 10 dòng và `next_cursor == Some(10)`; `page_size` 101 trên bảng 101 dòng nhỏ trả `next_cursor == None`. Kiểm thử này PASS cả trước khi sửa: nó giữ hành vi, không đo bộ nhớ.
- [ ] **Step 2: Thay `client.query` bằng `client.query_raw(sql.as_str(), params)`**, đọc bằng `try_next`. Dừng khi đã đủ `page_size` dòng và còn một dòng nữa (đặt `next_cursor`), hoặc khi tổng byte vượt 32 MiB (trả lỗi hiện có). Bỏ biến `raw`.
- [ ] **Step 3: Chờ PASS**: `npm run test:pg` trên CI.
- [ ] **Step 4: Đo một lần** trên PostgreSQL thử nghiệm có sẵn hoặc bỏ qua nếu không có: bảng 101 dòng `bytea` 10 MB, ghi mức RAM đỉnh của tiến trình trước và sau vào mô tả PR.
- [ ] **Step 5: Commit** `Stream table pages so the size limit bounds memory`

### Task 15: Gợi ý mọi bảng đã nạp

**Files:**
- Modify: `src-tauri/src/catalog.rs`, `src-tauri/src/ipc.rs:186-203`, `src/features/editor/completion.ts`
- Test: `mod tests` trong `catalog.rs`, `src/features/editor/completion.test.ts` (mới)

**Interfaces:**
- Produces: `Catalog::relations(&self, connection_id: &str) -> Vec<RelationColumns>` với `columns` rỗng

- [ ] **Step 1: Viết `relations_are_not_cut_like_search_results`** trong `catalog.rs`: chèn trực tiếp một `Entry` có 300 bảng `table_000`…`table_299` và một `sequence`. Mong `relations("a").len() == 300`, có `table_299`, không có sequence; `relations("b")` rỗng; `search(&["a".into()], "")` vẫn trả 100.
- [ ] **Step 2: Viết `asks again while the list is cut`** trong `completion.test.ts`: mock `../../ipc/client` với `completeSql` trả 150 mục, đăng ký provider qua một đối tượng `monaco` giả. Mong kết quả có `incomplete: true`; với 149 mục, `incomplete: false`.
- [ ] **Step 3: Chạy, chờ FAIL**: `RT --lib relations_are_not_cut` và `npx vitest run src/features/editor/completion.test.ts`
- [ ] **Step 4: Viết `relations`** từ các trang trong cache, lọc `Table` và `View`, bỏ trùng, sắp theo schema rồi tên. Dùng nó thay `catalog.search(…, "")` và đoạn lọc trong `complete_sql`.
- [ ] **Step 5: Trả `incomplete: items.length >= 150`** trong `completion.ts`. Giá trị 150 khớp `take(150)` ở `sql_assist.rs:673`; ghi comment chỉ tới dòng đó.
- [ ] **Step 6: Chạy lại, chờ PASS**, kèm `RC` và `RT --test sql_assist`.
- [ ] **Step 7: Commit** `Complete every loaded table name`

---

# Giai đoạn 4

### Task 16: Tách và sửa phần lưu workspace

Thực hiện sau Task 11. Hai commit: chuyển code trước, đổi hành vi sau.

**Files:**
- Create: `src/app/useWorkspacePersistence.ts`, `src/app/useWorkspacePersistence.test.tsx`
- Modify: `src/app/App.tsx:88-95, 120-177, 202-207`, `src/app/locales/vi-VN.ts`, `tests/e2e/mvpFixture.ts`
- Test: `tests/e2e/workspace.spec.ts`

**Interfaces:**
- Produces:

```ts
export function useWorkspacePersistence(options: {
  activeId: string;
  tabs: ConsoleTab[];
  layout: WorkspaceLayout;
  restore(snapshot: WorkspaceSnapshot): void;
  notify(message: string): void;
}): {
  ready: boolean;
  settings: ProductivitySettings;
  locale(): Locale;               // đọc từ ref, dùng được trong handler đóng cửa sổ
  updateSettings(update: (previous: ProductivitySettings) => ProductivitySettings): void;
  losesSql(): boolean;            // Step 6
  flush(): Promise<void>;         // lưu ngay workspace và cài đặt, ném lỗi nếu thất bại
};
```

- [ ] **Step 1: Ghi mốc.** `npm run check` và `npm run test:e2e` PASS trước khi sửa.
- [ ] **Step 2: Chuyển nguyên hành vi** các ref `latestSnapshot`, `workspaceTimer`, `canPersist`, `writeWorkspace`, `currentSettings`, `writeSettings`, ba effect khôi phục, đọc cài đặt, tự lưu, và `updateSettings`. Listener `onWindowClose` ở lại `App.tsx`, vì nó phụ thuộc phiên và công cụ dữ liệu; nó gọi `flush()` ở đúng chỗ hai lệnh ghi hiện tại. Handler này giữ closure của lần render đầu, nên `locale`, `losesSql`, `flush` chỉ đọc ref.
- [ ] **Step 3: Chạy `npm run check` và `npm run test:e2e`, chờ PASS** mà không sửa file kiểm thử nào.
- [ ] **Step 4: Commit** `Move workspace persistence out of App`
- [ ] **Step 5: Viết kiểm thử cho hook** bằng `renderHook` và `vi.mock('../ipc/client')` có `desktopAvailable: true`:

| Kiểm thử | Kiểm tra |
|---|---|
| `never overwrites a workspace it could not read` | `restoreWorkspace` lỗi, sửa tab, chờ 400 ms: `saveWorkspace` không được gọi. `losesSql()` là `true` khi một console có `text !== savedText`, `false` khi không có |
| `never overwrites settings it could not read` | `productivitySettings` lỗi, gọi `updateSettings`: `settings` đổi, `saveProductivitySettings` không được gọi, `notify` nhận thông báo ở Step 6. `flush()` không ghi cài đặt |
| `replays an early change over the loaded settings` | gọi `updateSettings` đổi `locale` khi promise đọc chưa xong, rồi trả về cài đặt có một snippet: `settings` có cả snippet và `locale` mới, được lưu một lần |
| `returns to the stored settings when the new ones are too large` | `saveProductivitySettings` từ chối với `{ code: 'settings_size' }`: `settings` bằng bản cũ, `notify` được gọi, `flush()` sau đó hoàn tất |
| `keeps a change when saving fails for another reason` | từ chối với mã khác: `settings` giữ bản mới |

- [ ] **Step 6: Sửa hook.**
  - `losesSql()` trả `true` khi không khôi phục được workspace và có console, không phải tab bảng hoặc preview, có `text !== savedText`.
  - Cài đặt có ba trạng thái: đang đọc, đã đọc, lỗi đọc. Khi đang đọc, `updateSettings` áp dụng ngay cho giao diện và giữ hàm cập nhật lại; khi đọc xong, chạy các hàm đó trên bản vừa đọc rồi lưu một lần. Khi lỗi đọc, không ghi.
  - Thông báo lỗi đọc: `RowQuill could not read your saved snippets and shortcuts. Changes in this session will not be saved.`
  - Giữ bản cài đặt lưu thành công gần nhất. Lỗi `settings_size` đưa `settings` về bản đó nếu chưa có thay đổi mới hơn.
- [ ] **Step 7: Hỏi khi đóng cửa sổ.** Trong `onWindowClose`, sau câu hỏi về thay đổi bảng, nếu `losesSql()` thì hỏi `RowQuill could not restore the saved workspace, so these tabs will not be saved. Close and lose unsaved SQL?`; từ chối thì `preventDefault()`.
- [ ] **Step 8: Viết e2e `asks before losing SQL when the workspace could not be restored`**: thêm tùy chọn `failRestore` cho `mountFixture`. Gõ SQL, đóng cửa sổ, từ chối: không có `plugin:window|destroy`. Chấp nhận: có. Trường hợp không sửa gì: không có hộp thoại.
- [ ] **Step 9: Chạy `npm run check` và `npm run test:e2e`, chờ PASS.**
- [ ] **Step 10: Commit** `Keep saved settings and SQL when local storage cannot be read`

### Task 17: Explorer không vẽ lại khi gõ SQL

Thực hiện sau Task 16.

**Files:**
- Modify: `src/features/explorer/Explorer.tsx`, `src/app/App.tsx:557-562`
- Create: `src/app/useStableHandlers.ts`
- Test: `src/features/explorer/Explorer.test.tsx`

**Interfaces:**
- Produces:

```ts
// Trả về cùng một object qua mọi lần render; mỗi hàm gọi bản mới nhất của handler.
export function useStableHandlers<T extends Record<string, (...args: never[]) => unknown>>(handlers: T): T;
```

- [ ] **Step 1: Viết hai kiểm thử.** `stable handlers call the latest version`: sau `rerender`, object trả về giữ nguyên định danh và gọi hàm của lần render cuối. `does not render again when only its parent changes`: bọc `Explorer` trong `Profiler`, render lại component cha với cùng `profiles`, `activeId`, `searchOpen` và handler ổn định; mong `onRender` không được gọi thêm.
- [ ] **Step 2: Chạy, chờ FAIL**: `npx vitest run src/features/explorer/Explorer.test.tsx`
- [ ] **Step 3: Viết `useStableHandlers`**: giữ handler mới nhất trong một ref, tạo object bọc một lần bằng `useState`. Tập tên handler cố định sau lần render đầu.
- [ ] **Step 4: Xuất `Explorer` qua `memo`** và truyền các callback từ `App.tsx` qua `useStableHandlers`. `onDebug` vẫn là `undefined` khi không chạy trong desktop, nên truyền riêng.
- [ ] **Step 5: Chạy lại, chờ PASS**, kèm `npm run test:e2e`.
- [ ] **Step 6: Commit** `Skip Explorer renders while typing SQL`

### Task 18: Sửa liên kết tài liệu

Cần người dùng xác nhận quyết định đầu tiên ở mục 6 của spec trước khi làm.

**Files:**
- Create (khôi phục): `docs/superpowers/specs/rowquill-m5-debugger-spec.md`, `docs/superpowers/specs/rowquill-m5-enterprise-auth-spec.md`
- Modify: `README.md:76-84`, `docs/release/v1-checklist.md:3`

- [ ] **Step 1: Khôi phục hai file**: `git checkout 9bdb29c -- docs/superpowers/specs/rowquill-m5-debugger-spec.md docs/superpowers/specs/rowquill-m5-enterprise-auth-spec.md`, rồi đổi `Rowquill` thành `RowQuill` trong nội dung.
- [ ] **Step 2: Xóa sáu liên kết ở README** tới product specification, implementation plan, M2, M3, M4 và M5 operations. Giữ liên kết debugger, Entra và `docs/release`.
- [ ] **Step 3: Sửa `v1-checklist.md:3`**: bỏ liên kết tới product specification, giữ nội dung về nền tảng và phiên bản ứng viên.
- [ ] **Step 4: Kiểm tra mọi liên kết tương đối.** Lệnh sau không in gì:

```bash
for f in README.md docs/release/*.md; do
  grep -oE '\]\([^)#]+' "$f" | cut -c3- | grep -v '^http' | while read -r link; do
    [ -e "$(dirname "$f")/$link" ] || echo "$f -> $link"
  done
done
```

- [ ] **Step 5: Commit** `Restore setup guides and drop links to removed specs`

---

## Kiểm tra cuối

- [x] Tại máy: `npm run check`, `npm run test:e2e`, `cargo fmt --manifest-path src-tauri/Cargo.toml --check`, `RT --lib --test sql_span --test ipc_contract --test export --test workspace --test sql_assist --test sql_ide --test engines --test schema_tools --test operations --test cross_source --test enterprise_auth`, `RC`.
- [ ] CI xanh ở cả bốn job, gồm clippy `-D warnings`.
- [x] Trên Windows, bằng tay với bản build: dán `SELECT 1;` kèm dấu cách không ngắt rồi chạy; `F5` không nạp lại trang; đặt con trỏ trong thân `CREATE FUNCTION … BEGIN ATOMIC` thì cả câu được tô sáng.
- [x] Đối chiếu lại 20 mục trong spec, ghi mục nào chỉ được CI xác nhận.

## Kết quả xác minh cục bộ

- Windows MSVC build được ứng dụng desktop. Kiểm thử với PostgreSQL 16.16 có `pldebugger`, MySQL 8.4 qua TLS và SQLite. Ca MySQL dùng tham số kiểm tra cả mã lỗi lẫn trạng thái giao dịch trước và sau lần chạy.
- Vitest qua 50 ca, Playwright qua 53 ca trên Edge và Rust qua 122 ca. Clippy MSVC qua với `-D warnings`.
- Trên WebView2, đã chạy SQL có dấu cách không ngắt, xác nhận F5 và Ctrl+R giữ trang, F5 làm mới Sessions and locks, Ctrl+A và sao chép/dán hoạt động, vùng tô sáng nhận toàn bộ `BEGIN ATOMIC` và lần tải lại cưỡng bức đóng phiên cũ.
- Trên fixture PostgreSQL gồm 101 dòng `bytea` 10 MiB, working set đỉnh là 2.982,7 MiB với cách gom trang cũ và 84,4 MiB khi đọc từng dòng. Cả hai phép đo dùng cùng dữ liệu và ngưỡng 32 MiB.
- Đã khôi phục hướng dẫn Debugger và Entra theo xác nhận. Các liên kết tương đối trong README, checklist phát hành và hai hướng dẫn đều trỏ tới file có thật.
- Các task dùng chung file được gom commit. Các bước CI từ xa và ma trận PostgreSQL 17–18 còn chờ xác minh riêng.
