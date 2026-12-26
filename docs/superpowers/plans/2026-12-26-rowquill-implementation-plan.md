# Rowquill Implementation Plan

> **For agentic workers:** Use `superpowers:executing-plans` to implement the tasks in order. Checkboxes track deliverables.

**Mục tiêu** — Đưa Rowquill từ repo trống đến SQL client desktop cho PostgreSQL, sau đó mở rộng theo các luồng dùng hằng ngày của DataGrip.

**Kiến trúc** — Tauri quản lý cửa sổ và IPC. Rust quản lý hồ sơ, credential, session, catalog và kết quả. React và Monaco hiển thị workspace, với lưới ảo hóa và các lệnh dùng chung giữa menu, phím tắt và palette.

**Stack** — Rust stable, Tokio, `tokio-postgres`, `tokio-postgres-rustls`, `rusqlite`, Tauri 2, React, TypeScript, Vite, Monaco Editor, TanStack Virtual, Vitest và Playwright.

**Đặc tả** — [Đặc tả sản phẩm và kỹ thuật Rowquill](../specs/2026-12-26-rowquill-product-spec.md).

## Ràng buộc chung

- MVP và v1 hỗ trợ Windows 11 x64. Các nền tảng khác nằm sau v1.
- Phiên bản PostgreSQL cam kết hỗ trợ là 16, 17 và 18.
- Rust sở hữu kết nối, session, SQL, metadata, lưu trữ và xuất dữ liệu. Giao diện dùng Tauri 2, React, TypeScript và Monaco.
- App hoạt động local-first. Kết nối đi trực tiếp từ máy người dùng tới máy chủ cơ sở dữ liệu. Không yêu cầu tài khoản Rowquill.
- MVP có giao diện `en-US`. v1 bổ sung `vi-VN`. Chuỗi giao diện dùng khóa bản dịch từ MVP.
- Lịch sử và nội dung khôi phục tab lưu cục bộ. Người dùng có thể tắt lưu lịch sử theo connection. Mật khẩu lưu trong Windows Credential Manager khi người dùng bật ghi nhớ.

## Mốc bàn giao và giả định

| Mốc | Thời gian lũy kế | Công việc | Bàn giao |
| --- | --- | --- | --- |
| Bản nội bộ | Tuần 2–3 | T01–T04 | App Windows mở được, lưu profile, kết nối PostgreSQL, chạy một câu và hiển thị kết quả đầu tiên. |
| MVP | Tuần 6–10 | T01–T08 | Bản cài Windows có khám phá schema, nhiều tab, cancel, grid, CSV, history và khôi phục. Đạt A1–A6 và A10. |
| v1 | Tháng 4–7 | T09–T13 | Trình làm việc PostgreSQL có table editor, SQL tools, execution plan, SSH và giao diện tiếng Việt. Đạt thêm A7–A9. |
| Mở rộng | Sau khi v1 đạt nghiệm thu | Các đợt M2–M5 | Thêm engine và các luồng nâng cao theo bảng phạm vi trong spec. |

Ước tính cho một dev full-time quen Rust và frontend desktop. So với MVP 4–8 tuần ở đánh giá ban đầu, mốc này bổ sung installer và thử nghiệm trên máy sạch, khôi phục workspace, accessibility và benchmark lưới. Sau T04, dùng tốc độ thực tế và các lỗi driver để cập nhật tiến độ. T01–T04 là đường găng. Khi đã cố định `ObjectRef` và hợp đồng lưới, T05, T06 và T07 có thể phát triển độc lập trên các mẫu dữ liệu đã thống nhất.

## Bản đồ module và cách chạy kiểm thử

| Đường dẫn | Trách nhiệm |
| --- | --- |
| `src/app/` | Shell, tab model, action registry, keymap, layout và i18n. |
| `src/features/{connections,explorer,editor,results,history,table,explain}/` | Các luồng UI, thành phần và test theo tính năng. |
| `src/ipc/{client.ts,contracts.ts}` | Mô hình wire và lớp gọi Tauri, thay thế được bằng fixture ở test UI. |
| `src-tauri/src/{lib.rs,ipc.rs,error.rs}` | Ghép ứng dụng, command, phân quyền IPC và lỗi. |
| `src-tauri/src/{profiles.rs,secrets.rs,storage.rs,workspace.rs}` | Connection profiles, credential và SQLite cục bộ. |
| `src-tauri/src/{session.rs,query.rs,sql_span.rs,catalog.rs,export.rs}` | Vòng đời session, điều phối truy vấn, statement boundaries, metadata và xuất dữ liệu. |
| `src-tauri/src/postgres/` | Driver, catalog, browse bảng, write batch và chuyển dữ liệu PostgreSQL sang wire model. |
| `src-tauri/tests/` | Kiểm thử Rust trên PostgreSQL thật và fixture hợp đồng JSON. |
| `tests/e2e/`, `tests/fixtures/`, `scripts/` | Playwright cho UI, bộ dữ liệu PostgreSQL/TLS, smoke test app đóng gói và benchmark Windows. |

| Lệnh chuẩn | Kết quả mong đợi |
| --- | --- |
| `npm ci` | Cài đúng dependency từ lockfile. |
| `npm run check` | Typecheck và Vitest đều đạt. |
| `cargo test --locked --manifest-path src-tauri/Cargo.toml --lib` | Unit tests Rust đạt. |
| `npm run test:pg` | Chạy Rust integration với `ROWQUILL_TEST_PG_URL` trỏ tới fixture PostgreSQL. Thiếu URL thì báo lỗi và thoát khác 0. CI chạy riêng trên 16, 17 và 18. |
| `npm run test:e2e` | Playwright chạy các luồng UI với fixture IPC. Kịch bản app đóng gói được chạy qua Windows smoke checklist. |
| `cargo fmt --manifest-path src-tauri/Cargo.toml --check` | Mã Rust đã format. |
| `cargo clippy --locked --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings` | Không có cảnh báo Clippy. |
| `npm run tauri build -- --bundles msi -- --locked` | Tạo installer Windows x64 với lockfile Rust. |

Các script npm và fixture nêu trên được tạo trong các task bên dưới. Có hai mức kiểm thử độc lập. Playwright kiểm tra hành vi UI nhanh bằng fixture. Integration Rust và Windows smoke kiểm tra driver, WebView, IPC và native dialogs trên bản thật. Mỗi task đi từ case thất bại đến khi chạy đạt rồi tạo một commit riêng khi thực thi kế hoạch.

## Đối chiếu nghiệm thu với task

| Tiêu chí spec | Task chịu trách nhiệm | Bằng chứng |
| --- | --- | --- |
| A1 | T02, T05, T08 | Ma trận TLS và mở bảng từ bản cài Windows. |
| A2 | T04, T08 | Kiểm hai session có bảng tạm và cancel độc lập. |
| A3 | T03, T08 | Fixture statement boundaries và vị trí lỗi trên editor thật. |
| A4 | T04, T06, T08 | Luồng 100.000 hàng và đối chiếu CSV. |
| A5 | T02, T07, T08 | Kiểm SQLite, Credential Manager, opt-out history và mở lại workspace. |
| A6 | T01, T05–T08 | Kết quả thử với 5 người và kịch bản chỉ dùng bàn phím. |
| A7 | T09, T13 | Conflict trên hai client, PK nhiều cột và diff còn nguyên. |
| A8 | T10, T11, T13 | Script lỗi giữa chừng, completion theo scope và xác nhận ANALYZE. |
| A9 | T12, T13 | Host key, tunnel mất kết nối, locale và IME. |
| A10 | T06, T08, T13 | Benchmark bản release và báo cáo p95 ở mỗi mốc. |

## Review Focus

| Trường hợp dễ sai | Kết quả cần giữ | Task |
| --- | --- | --- |
| Cancel A đến muộn khi A vừa hoàn tất | Không gửi cancel vào query kế tiếp trên cùng connection. | T04 |
| Unicode trước vùng chọn, dollar quote chứa dấu chấm phẩy | Chạy đúng một câu và ánh xạ lỗi đúng caret. | T03 |
| Grid bị đóng khi chưa ACK hai batch | Tác vụ được thu hồi và không làm nghẽn session vô hạn. | T04 |
| Refresh schema trước khi một request cũ trả về | Catalog giữ snapshot mới, trạng thái lỗi ở đúng node. | T05 |
| Hàng có PK nhiều cột đã đổi bởi client khác | Rollback toàn bộ đợt và giữ diff có thể xem lại. | T09 |

## Giai đoạn 1 · Bản nội bộ

### T01 · Bootstrap ứng dụng và shell Windows

**Tạo** `package.json`, `package-lock.json`, `vite.config.ts`, `src/main.tsx`, `src/app/{Shell.tsx,actions.ts,strings.ts,theme.css}`, `src/ipc/{client.ts,contracts.ts}`, `src-tauri/{Cargo.toml,Cargo.lock,tauri.conf.json,capabilities/default.json}`, `src-tauri/src/{lib.rs,main.rs,error.rs,ipc.rs}` và `.github/workflows/ci.yml`.

**Hợp đồng** `WorkspaceShell` nhận trạng thái `activeTabId`, layout và action registry. `ActionRegistry.register(action: Action)` dùng `Action { id, labelKey, shortcut?, isEnabled, run }`. IPC expose `app_info() -> AppInfo`, `AppError { code, message, details?, retryable, sqlPosition? }` và chỉ cấp quyền cho cửa sổ `main`.

- [ ] Thêm `src/app/Shell.test.tsx` với `renders_workspace_and_cycles_focus`, kiểm thứ tự explorer → editor → results khi dùng `F6` và focus trở về sau `Esc`. Chạy `npm run check`, xác nhận test thất bại khi shell chưa có.
- [ ] Tạo shell, cặp theme và token từ spec. Cài chrome editor, explorer và results bằng component đủ nhãn truy cập. Gắn command registry và chuỗi `en-US` ngay ở màn hình đầu.
- [ ] Chạy lại `npm run check` và bộ Rust unit. Chạy `npm run tauri dev` và mở cửa sổ ở 100%, 125%, 150%. Cài CI cho format, lint, typecheck và unit. Commit `chore: bootstrap Rowquill desktop workspace`.

### T02 · Hồ sơ kết nối, SQLite và Credential Manager

**Tạo** `src-tauri/src/{profiles.rs,storage.rs,secrets.rs}`, `src-tauri/src/postgres/{mod.rs,connection.rs}`, `src-tauri/migrations/001_init.sql`, `src/features/connections/{ConnectionDialog.tsx,connections.ts,ConnectionDialog.test.tsx}`, `src-tauri/tests/profiles_pg.rs`, `tests/fixtures/postgres/` và `scripts/test-pg.mjs`. **Sửa** `src-tauri/src/{lib.rs,ipc.rs}` và `src/ipc/contracts.ts`.

**Hợp đồng** `ConnectionProfile { id, label, host, port, database, user, tls, environment, group?, saveHistory }`. `test_connection(profile, password?) -> ConnectionTest`, `save_profile(profile, credential) -> ConnectionProfile`, `list_profiles() -> Vec<ConnectionProfile>`. `credential` nhận `keep`, `forget` hoặc `set`. Trường hợp `set` mang `remember` và password. Password chỉ được chuyển vào command, không serialize lại trong profile.

- [ ] Viết `tls_rejects_wrong_hostname_and_untrusted_ca` với cert fixture sai hostname và CA sai, `profile_roundtrip_excludes_secret` với password sentinel, cùng test cho trạng thái chờ/lỗi của form. Chạy `npm run check` và `npm run test:pg`, xác nhận lần chạy đỏ.
- [ ] Dùng SQLite migration và credential reference `rowquill/<connectionId>`. Dùng trust store của Windows và CA người dùng cung cấp khi cần, kiểm hostname mặc định. Cài timeout 10 giây và lỗi ổn định `authentication`, `tls`, `network`, `timeout`. Credential không ghi nhớ chỉ sống trong bộ nhớ phiên ứng dụng. Nếu lưu credential lỗi, form hiện rõ trạng thái và cho người dùng thử lại.
- [ ] Chạy lại các test, kiểm tra file SQLite và log với sentinel. Thử form với TLS hợp lệ trên Windows. Commit `feat: persist and test PostgreSQL connections`.

### T03 · Editor SQL và chọn câu chạy

**Tạo** `src-tauri/src/sql_span.rs`, `src/features/editor/{SqlEditor.tsx,sqlEditor.test.tsx}` và `tests/fixtures/sql/statements.json`. **Sửa** `src/app/Shell.tsx`, `src-tauri/src/ipc.rs` và `src/ipc/contracts.ts`.

**Hợp đồng** `resolve_statement(text: &str, selection: TextSelection) -> Result<StatementSpan, AppError>`. `TextSelection { anchorUtf16, focusUtf16 }`. `StatementSpan { startUtf16, endUtf16 }`. `editor_position(sql: &str, statement_start_utf16: u32, server_position: u32) -> u32` xử lý vị trí 1-based của PostgreSQL.

- [ ] Tạo test `finds_statement_with_nested_comment_and_dollar_quote`, `rejects_mvp_multi_statement_selection`, `maps_server_position_after_emoji` và `run_shortcut_ignores_ime_composition`. Kiểm fixture có dấu `;` bên trong chuỗi, comment lồng và `$$...$$`. Chạy unit Rust và `npm run check` để xác nhận lỗi.
- [ ] Tạo scanner nhận dạng PostgreSQL, chỉ dùng để quyết định biên và vị trí. Đăng ký Monaco model theo tab id, worker cục bộ và action `Run statement`. Hiển thị vùng chạy tại caret. Nối thao tác mở/lưu file SQL với native picker. Hiện lý do khi editor chưa có câu để chạy.
- [ ] Chạy lại cả hai bộ test. Kiểm ranh giới với vùng chọn ngược chiều, văn bản nhiều dòng và vùng chọn sau emoji. Commit `feat: add SQL editor and statement selection`.

### T04 · Session, streaming và hủy query

**Tạo** `src-tauri/src/{session.rs,query.rs}`, `src-tauri/src/postgres/query.rs`, `src-tauri/tests/{query_pg.rs,ipc_contract.rs}`, `src/features/results/ResultsPreview.tsx` và `tests/fixtures/ipc/query-events.json`. **Sửa** `src-tauri/src/ipc.rs`, `src/ipc/{client.ts,contracts.ts}` và SQL editor.

**Hợp đồng** `open_session(connectionId) -> SessionId`, `close_session(sessionId)`, `start_query(sessionId, runId, sql, channel) -> Result<(), AppError>`, `ack_rows(runId, batchSeq)`, `cancel_query(runId)`. ID run do client tạo và đăng ký trước khi server phát event, Rust kiểm tra trùng và quyền theo cửa sổ. `Rows { runId, resultIndex, batchSeq, rows }`, mỗi ô là `string | null`.

- [ ] Thêm `console_sessions_keep_temp_tables_isolated`, `late_cancel_cannot_cancel_next_run` và `abandoned_run_releases_batches_and_session`. Fixture cho cancel trễ dùng barrier, kiểm query kế tiếp chưa bắt đầu khi cancel cũ đang được gửi. Chạy `npm run test:pg` để thấy lỗi.
- [ ] Cài worker tuần tự theo session, mở khi console chạy lần đầu. Dùng `simple_query_raw` cho console và giữ đúng các nhãn cột theo vị trí. Dùng `cancel_token` và giữ khóa vòng đời run đến khi tác vụ gửi cancel và đọc terminal event hoàn tất. Khi một cancel đã gửi nhưng lần chạy kết thúc mà chưa xác định tác động, đóng session và mở lại theo luồng F1 trước khi gửi SQL mới. Xử lý timeout hoặc mất kết nối bằng cách báo trạng thái thực tế và giữ SQL trong editor.
- [ ] Giới hạn 256 hàng/batch, hai batch chưa ACK, 10.000 hàng hoặc 32 MiB hàng đã serialize, timeout truy vấn 120 giây mặc định. Nếu hàng kế tiếp vượt ngân sách byte, bỏ hàng đó và các hàng sau khỏi preview, tiếp tục đọc thông báo/server terminal. Tính thời gian chờ ACK vào vòng đời có thể cancel. Channel đóng hoặc tab đóng thì hủy tác vụ và thu hồi bộ nhớ.
- [ ] Chạy matrix PostgreSQL và kiểm hợp đồng event Rust/TypeScript. Demo hai console và một lệnh cancel trên app thật. Commit `feat: run and cancel queries in isolated sessions`.

## Giai đoạn 2 · MVP

### T05 · Explorer, tìm đối tượng và gợi ý cơ bản

**Tạo** `src-tauri/src/{catalog.rs,postgres/catalog.rs}`, `src-tauri/tests/catalog_pg.rs`, `src/features/explorer/{Explorer.tsx,objectSearch.ts,Explorer.test.tsx}` và `src/features/editor/completion.ts`.

**Hợp đồng** `list_children(parent: ObjectRef, refresh: bool) -> CatalogPage`, `search_objects(connectionId, query) -> Vec<ObjectRef>`. `CatalogPage { parent, generation, objects }`. `ObjectRef { connectionId, database, schema?, kind, name }`. Metadata đi qua kết nối riêng với console.

- [ ] Viết `refresh_ignores_stale_response`, `quotes_mixed_case_and_dotted_names` và `catalog_keeps_other_nodes_available_after_permission_error`. Với snapshot thế hệ 3 đến sau 4, kiểm vẫn hiển thị dữ liệu 4. Chạy integration và UI test để xác nhận đỏ.
- [ ] Cài tải lười, `Ctrl+P`, sao chép tên đủ schema, làm mới và mở preview bằng `ObjectRef` xác thực từ catalog. Thêm gợi ý từ khóa và tên trong snapshot theo connection. Đánh dấu phạm vi tìm kiếm và lỗi ngay trong node.
- [ ] Chạy lại test trên các phiên bản PostgreSQL. Kiểm thao tác cây chỉ bằng bàn phím. Commit `feat: browse and search PostgreSQL objects`.

### T06 · Lưới kết quả, inspector và CSV

**Tạo** `src/features/results/{ResultGrid.tsx,CellInspector.tsx,gridModel.ts,ResultGrid.test.tsx}`, `src-tauri/src/export.rs`, `src-tauri/tests/export.rs`, `tests/e2e/results.spec.ts` và `tests/fixtures/postgres/large-result.sql`. **Thay** preview ở T04 bằng lưới chính.

**Hợp đồng** `ExportSpec { runId, resultIndex, rowIds, columnIds, neutralizeFormulas, nullMarker }`. `export_result_csv(spec, path) -> ExportReport`. Row IDs và column IDs dựa trên vị trí ổn định của kết quả đã thu thập; Rust kiểm giới hạn và thứ tự trước khi ghi. Dialog hiện số hàng đúng với snapshot tại thời điểm mở.

- [ ] Viết `renders_duplicate_columns_nulls_and_exact_large_numbers`, `exports_visible_subset_in_display_order` và `cancelled_export_preserves_existing_target`. Fixture có nhãn cột trùng, `NULL`, chuỗi rỗng, công thức, newline, Unicode và số `9223372036854775807`. Chạy Rust export test và `npm run check`, xác nhận đỏ.
- [ ] Dùng TanStack Virtual cho hàng và cột, ACK sau khi model nhận batch. Cài các density, selection, filter/sort local, inspector, TSV và số hàng đã tải. Vòng đời cache kết quả được giới hạn theo tab ở Rust. Xuất CSV ở backend, hỗ trợ marker, đổi tên file tạm khi hoàn tất và giữ file cũ nếu lỗi.
- [ ] Chạy test và Playwright, kiểm A4 bằng fixture 100.000 hàng. Bắt đầu đo ngân sách A10 trên bản release. Commit `feat: add virtualized results and CSV export`.

### T07 · Lịch sử, nhiều tab, khôi phục và command palette

**Tạo** `src-tauri/src/workspace.rs`, `src-tauri/migrations/002_workspace.sql`, `src/features/history/HistoryPanel.tsx`, `src/app/{workspaceModel.ts,CommandPalette.tsx,workspaceModel.test.ts}` và `tests/e2e/workspace.spec.ts`.

**Hợp đồng** `save_workspace(snapshot: WorkspaceSnapshot)`, `restore_workspace() -> WorkspaceSnapshot`, `list_history(connectionId?, cursor?) -> HistoryPage`, `clear_history(connectionId?)`. `WorkspaceSnapshot` nối tab với `connectionId`, đường dẫn tệp tùy chọn, selection, bản nháp và tỉ lệ vùng. Session tạo mới sau khi mở lại app.

- [ ] Viết `restores_unsaved_tabs_and_layout_without_restoring_session`, `history_disabled_profile_does_not_append` và `palette_displays_shortcut_and_disabled_reason`. Chạy unit và test UI để xác nhận đỏ.
- [ ] Cài lưu draft theo debounce và flush khi đóng app. Bỏ payload SQL khỏi log ứng dụng. Cài history filter và mở lại query dưới dạng draft. Nối action registry với palette, phím tắt và menu. Lưu theme, mật độ và bố cục.
- [ ] Chạy playbook bàn phím từ F6 đến chạy query và xuất file, chạy lại test. Kiểm A5 bằng việc đóng hẳn và mở lại process. Commit `feat: restore SQL workspaces and add command palette`.

### T08 · Phát hành và kiểm thử MVP

**Tạo** `tests/e2e/mvp.spec.ts`, `tests/fixtures/postgres/acceptance.sql`, `scripts/bench-windows.ps1` và `docs/release/mvp-checklist.md`. **Sửa** bundle config và CI.

- [ ] Thêm kiểm thử `connect_browse_run_export_restore` và matrix PostgreSQL 16/17/18. Fixture có schema nhiều bảng, DSN xấu, chứng chỉ sai và query chậm. Cố định ngưỡng A10 trong script đo.
- [ ] Build installer `.msi` x64. Cài và chạy trên Windows 11 sạch, với quyền phù hợp của người dùng thử, xác minh WebView2, Credential Manager, native file picker, IPC thật và các luồng A1–A5. Ghi kết quả cho 100%, 125%, 150%, theme sáng/tối và Narrator.
- [ ] Chạy A6 với 5 người, lấy thời gian và bước vướng. Đo p95 A10 trên 20 lần. Sửa lỗi chặn công việc rồi đo lại. Matrix, Windows smoke, A6 và A10 là điều kiện chốt bản MVP. Commit `release: verify and package PostgreSQL MVP`.

## Giai đoạn 3 · v1 PostgreSQL

### T09 · Duyệt bảng trên server và chỉnh sửa có đối chiếu

**Tạo** `src-tauri/src/postgres/{table.rs,edits.rs}`, `src-tauri/tests/table_edits_pg.rs` và `src/features/table/{TableTab.tsx,EditDiff.tsx,TableTab.test.tsx}`.

**Hợp đồng** `browse_table(request: TableBrowseRequest) -> TablePage`, `apply_table_edits(request: EditBatch) -> EditReport`. `TableBrowseRequest` mang `TableRef`, filters có kiểu, sort columns, cursor và page size. `RowIdentity { originalPk, rowVersion }`. `EditReport` xác định `committed`, `conflict`, `failed` hoặc `unknown` nếu mất kết nối khi commit.

- [ ] Viết `rolls_back_batch_when_composite_pk_row_changes`, `binds_values_and_rejects_unknown_sort_column` và `read_only_grid_profile_rejects_mutations`. Case conflict cần hai client và hai hàng, xác nhận hàng còn lại giữ nguyên trong database và diff còn cả hai thay đổi. Chạy matrix khi chưa có implementation.
- [ ] Cài server paging, điều kiện lọc có bind parameter, sort deterministic và fallback chỉ đọc. Cài editor theo kiểu, danh sách thay đổi và diff. Dùng transaction riêng, PK gốc và `xmin::text` của lần đọc. Một thao tác lỗi rollback cả đợt. Chỉ báo commit thành công khi server xác nhận.
- [ ] Chạy matrix và test UI với insert/update/delete, composite PK, read-only và conflict. Hoàn thành A7. Commit `feat: edit PostgreSQL table rows with conflict detection`.

### T10 · Script, transaction và execution plan

**Tạo** `src-tauri/src/postgres/explain.rs`, `src-tauri/tests/script_pg.rs`, `src/features/explain/{ExplainPanel.tsx,ExplainPanel.test.tsx}` và `src/features/editor/TransactionControls.tsx`.

**Hợp đồng** mở rộng `start_query` bằng `mode: statement | script`. `transaction_action(sessionId, action: begin | commit | rollback) -> SessionStatus`. `explain_query(sessionId, sql, analyzeConfirmed: bool) -> ExplainPlan`. `SessionStatus` gồm `idle`, `inTransaction`, `failedTransaction`, `unknown`, `disconnected`.

- [ ] Thêm `script_keeps_first_result_and_stops_before_third_statement`, `failed_transaction_state_clears_after_rollback` và `analyze_requires_explicit_confirmation`. Script fixture chạy `SELECT 1`, một lỗi server và một câu cập nhật, kiểm cập nhật chưa chạy. Chạy Rust integration và UI test để xác nhận đỏ.
- [ ] Chạy câu lần lượt trên session hiện hữu và phát `resultIndex` riêng. Sau khi đọc xong kết quả, lấy trạng thái `idle`, `idle in transaction` hoặc `idle in transaction (aborted)` từ `pg_stat_activity` bằng kết nối phụ cùng role và database, định danh target bằng PID và `backend_start`. Hết thời hạn kiểm tra, thiếu quyền, thiếu phiên hoặc trạng thái không khớp thì hiện `unknown` hoặc `disconnected` nếu đã xác nhận mất kết nối. Với `unknown`, cho rollback theo yêu cầu và yêu cầu xác nhận rõ ràng trước khi commit. Cài `EXPLAIN (FORMAT JSON)` và cây plan, có bước xác nhận khi chạy `ANALYZE`. [PostgreSQL activity states](https://www.postgresql.org/docs/18/monitoring-stats.html#MONITORING-PG-STAT-ACTIVITY-VIEW)
- [ ] Chạy lại test, gồm script chứa dollar quote, query không hỗ trợ explain, transaction lỗi và quyền hạn chế. Nghiệm thu phần script/plan của A8. Commit `feat: run SQL scripts and inspect execution plans`.

### T11 · SQL assistance, DDL và năng suất

**Tạo** `src-tauri/src/sql_assist.rs`, `src/features/editor/{SnippetsPanel.tsx,SqlAssist.test.ts}`, `src/features/explorer/{ObjectDetails.tsx,ObjectDetails.test.tsx}`, `src/app/{KeymapSettings.tsx,SplitWorkspace.tsx}` và `src-tauri/migrations/003_productivity.sql`.

**Hợp đồng** `complete_sql(request: CompletionRequest) -> Vec<CompletionItem>`, `get_object_details(object: ObjectRef) -> ObjectDetails`. `CompletionRequest` mang text snapshot, cursor UTF-16, connectionId và catalog generation. `CompletionItem` chứa label, kind, replacement range và insert text. Phản hồi cũ bị loại khi editor hoặc catalog đã chuyển snapshot.

- [ ] Viết `completion_resolves_inner_cte_and_alias_scope`, `ddl_details_follow_foreign_key`, `formatter_preserves_literals_and_comments` và test keymap khi xung đột phím. Fixture gồm CTE lồng, alias trùng tên và query gõ dở. Chạy unit để xác nhận đỏ.
- [ ] Dùng parser PostgreSQL cho câu hoàn chỉnh, fallback theo token và scope khi đang gõ. Cài formatter, snippets, bookmark, tìm usage trong workspace và jump-to-object. Cài DDL theo loại, PK/FK/index/constraint/sequence/function, refresh schema, copy identity và jump FK. Tạo lệnh mở bản nháp `SELECT` và `COUNT(*)` có tên bảng được quote đầy đủ. Thêm split workspace, keymap tùy chỉnh và mở rộng palette sang history/snippets.
- [ ] Chạy lại unit, integration và Playwright. Nghiệm thu phần completion của A8 và các lệnh bằng bàn phím. Commit `feat: add schema-aware SQL assistance and workspace tools`.

### T12 · SSH, môi trường và bản địa hóa

**Tạo** `src-tauri/src/ssh.rs`, `src/features/connections/SshSettings.tsx`, `src/app/locales/vi-VN.ts`, `src-tauri/tests/ssh_pg.rs` và `tests/e2e/locale.spec.ts`.

**Hợp đồng** `open_tunnel(config: SshConfig) -> TunnelHandle`. `SshConfig` chứa host/port/user, phương thức xác thực và nguồn known-hosts. `TunnelHandle` gắn tuổi thọ với nhóm kết nối và giữ nguyên hostname PostgreSQL dùng kiểm TLS bên trong tunnel.

- [ ] Thêm `known_host_change_is_rejected`, `tunnel_loss_disconnects_existing_sessions`, `postgres_tls_uses_target_hostname` và `vietnamese_palette_matches_and_preserves_ime`. Chạy integration fixture SSH cục bộ và UI test để xác nhận đỏ.
- [ ] Dùng thư viện SSH có kiểm known-hosts. Gắn thông tin xác thực vào Credential Manager. Cài timeout có thể chỉnh, nhãn môi trường, UI khóa sửa grid và locale `vi-VN`, bao gồm menu, palette, errors, trợ giúp và dấu tiếng Việt.
- [ ] Chạy bộ test, thử app thật với host key đổi, tunnel chết và bộ gõ tiếng Việt. Hoàn thành A9. Commit `feat: add SSH connections and Vietnamese localization`.

### T13 · Nghiệm thu và phát hành v1

**Tạo** `docs/release/v1-checklist.md` và `tests/e2e/v1.spec.ts`. **Sửa** CI/bundle version, trợ giúp trong app và kế hoạch fixture nếu cần bao phủ nhóm tính năng mới.

- [ ] Chạy A1–A10 trên bản đóng gói và matrix PostgreSQL 16, 17, 18. Bổ sung kiểm thử phiên bản nâng cấp từ SQLite của MVP để giữ profile, history và draft.
- [ ] Chạy các kịch bản sử dụng thật gồm sửa xung đột, script có lỗi, bảng lớn, mất mạng khi commit, tunnel lỗi và chạy chỉ bằng bàn phím. Soát UI với kết quả rỗng, text dài, thiếu quyền và lỗi TLS. Đóng các lỗi có thể làm người dùng chạy nhầm, mất dữ liệu sửa đang chờ hoặc báo sai trạng thái truy vấn.
- [ ] Ghi kết quả và phiên bản hỗ trợ vào release notes, lưu installer và báo cáo kiểm thử. Commit `release: verify PostgreSQL v1 workflows`.

## Giai đoạn 4 · Tăng độ tương đồng với DataGrip

| Đợt | Việc làm theo thứ tự | Đầu ra kiểm tra được |
| --- | --- | --- |
| M2 · Đa engine | Dùng MySQL để xác định interface driver dựa trên hai engine thực. Thêm SQLite. Dùng capability theo engine để bật đúng lệnh. Đánh giá ADO.NET/ODBC hoặc driver Rust cho SQL Server, và driver phù hợp cho Oracle theo nhu cầu. | Mỗi engine có bộ test profile, introspection, query, cancel nếu hỗ trợ, decode và grid. Một workspace mở nhiều engine cùng lúc. |
| M3 · Công cụ dữ liệu | Thêm ER diagram, so sánh schema, preview migration, data compare, import CSV/JSON và export theo luồng. | So sánh hai schema tạo diff lặp lại được. Diagram điều hướng tới bảng và FK. Import có preview, ánh xạ cột, báo dòng lỗi và kết quả áp dụng. |
| M4 · Chiều sâu IDE | Đưa semantic inspection, quick fixes và refactor có preview vào PostgreSQL trước. Mở rộng theo bộ dialect và tăng độ sâu completions cho các engine đã phát hành. | Fixture scope phức tạp, symbol resolution và rename cho thấy thay đổi đúng phạm vi. Preview cho phép loại từng thay đổi. |
| M5 · Vận hành và mở rộng nền tảng | Xếp hạng tích hợp Git, debugger theo engine, hỗ trợ macOS/Linux, quản lý session/lock, xác thực doanh nghiệp và cross-source query dựa trên phản hồi dùng thật. | Mỗi hạng mục có spec riêng, nguồn dữ liệu và quyền rõ ràng, test matrix theo engine và nền tảng. |

Tách spec thực thi theo từng đợt M2–M5 khi có dữ liệu sử dụng v1. Theo dõi độ tương đồng bằng ma trận tính năng theo engine và kịch bản hoàn thành. Đánh giá UI bằng thời gian hoàn thành, số bước dùng chuột và số lần người thử cần trợ giúp trên bốn luồng kết nối, truy vấn, sửa dữ liệu và xem execution plan.
