# Rowquill: đặc tả xử lý 17 phát hiện từ đợt review

Trạng thái: chờ duyệt. Mốc code: `6a42e4a`. Plan: `docs/superpowers/plans/2026-12-29-review-fixes.md`.

Nhãn chứng cứ dùng trong tài liệu:

- Không có nhãn: đọc trực tiếp từ code hoặc đã đo.
- **[Inference]**: suy ra từ code, chưa tái hiện trong ứng dụng thật.
- **[Unverified]**: chưa kiểm chứng, plan có bước kiểm tra.

## 1. Mục đích

Đợt review chấm 7,5/10 và nêu 17 phát hiện. Ba nhóm rủi ro chính:

1. Người dùng mất việc đang làm mà không được báo (transaction mở, bản nháp, NOTICE).
2. Ứng dụng treo hoặc để truy vấn chạy tiếp trên server.
3. Dữ liệu hiển thị sai hoặc thiếu (phân trang, so sánh dữ liệu).

Mục tiêu là xử lý cả 17 mục bằng thay đổi nhỏ, tái sử dụng cơ chế đã có trong repo, mỗi mục có kiểm thử riêng.

## 2. Phạm vi

### Mục tiêu

- Mọi thao tác làm mất transaction đang mở đều hỏi trước hoặc bị chặn kèm lý do.
- Import, export và các lần đọc nền có giới hạn thời gian chờ khóa; export hủy được.
- Bộ lọc và sắp xếp bảng PostgreSQL dùng được index.
- Phân trang có thứ tự xác định; so sánh dữ liệu không phụ thuộc múi giờ phiên.
- Lịch sử truy vấn không lưu câu lệnh có mật khẩu và có giới hạn số dòng.
- CI Windows chạy thử ứng dụng đã build và kiểm thử Credential Manager.

### Ngoài phạm vi

- Khôi phục transaction sau khi đóng ứng dụng.
- Hủy giữa chừng khi import. Import tối đa 2.000 dòng trong một transaction và có giới hạn chờ khóa.
- Xóa mật khẩu trong bản nháp của tab hoặc trong lịch sử đã lưu từ trước. Người dùng xóa bằng "Clear history".
- Phân trang bằng khóa (keyset). `OFFSET` vẫn giữ nguyên.
- Hai cảnh báo DOMPurify trong Monaco. Chờ bản Monaco mới.
- `BEGIN` trên console MySQL, xem mục 7.

### Không được để xảy ra

- Hộp xác nhận hiện khi không có gì để mất, khiến người dùng bấm OK theo thói quen.
- Người dùng không thể đóng cửa sổ vì một công cụ đang treo.
- Bản sửa đổi ý nghĩa dữ liệu CSV đã xuất.
- Một chứng chỉ hỏng trong kho của hệ điều hành làm hỏng mọi kết nối MySQL.

## 3. Ràng buộc

- Giữ PostgreSQL 16–18, MySQL 8.4, SQLite; Rust edition 2024; React 19; TypeScript 7.
- Chỉ thêm một dependency: `tauri-plugin-single-instance` 2, tùy chọn, trong feature `desktop`.
- Mỗi lệnh Tauri mới hoặc đổi tên phải cập nhật đủ năm nơi: `src-tauri/build.rs`, `src-tauri/src/lib.rs`, `src-tauri/capabilities/default.json`, `src/ipc/client.ts`, `tests/e2e/mvpFixture.ts`.
- Mỗi chuỗi giao diện mới đi qua `t()` và có bản dịch trong `src/app/locales/vi-VN.ts`.
- Mật khẩu không xuất hiện trong SQLite, lịch sử hoặc log (yêu cầu A5 của đặc tả sản phẩm).
- Hồ sơ kết nối cũ phải đọc được: trường mới có giá trị mặc định khi thiếu.
- Máy phát triển hiện tại không build được kiểm thử Rust vì thiếu trình biên dịch C. Kiểm thử Rust chạy trên CI hoặc máy có MSVC.

## 4. Các hướng tiếp cận

| Hướng | Nội dung | Ưu điểm | Nhược điểm |
|---|---|---|---|
| A. Sửa tại chỗ, refactor sau **(chọn)** | Mỗi phát hiện một bản sửa nhỏ. Tách `App.tsx` ở cuối. | Diff nhỏ, dễ duyệt, phát hành được sau từng giai đoạn. Refactor có kiểm thử mới bảo vệ. | Code trong `App.tsx` bị sửa hai lần. |
| B. Refactor trước | Tách `App.tsx` và lớp driver rồi mới sửa lỗi. | Bản sửa nằm ở cấu trúc sạch hơn. | Lỗi mất dữ liệu phải chờ. Refactor khi chưa có kiểm thử cho hành vi đó. |
| C. Trừu tượng hóa chung | Một lớp "tác vụ" dùng chung cho hủy, timeout và tiến độ của mọi thao tác. | Thống nhất về lâu dài. | Thêm nhiều code chưa ai yêu cầu. Đổi cả phần đang chạy đúng. |

Chọn A vì bốn mục "Must" cần ra trước và cơ chế cần dùng đã có sẵn: `JoinCancellation`, `BEGIN READ ONLY; SET LOCAL ...`, `window.confirm`, `pg_table::parameter`.

## 5. Yêu cầu theo từng phát hiện

Mức độ: M = Must, S = Should, N = Nice. Mã `F` dùng để đối chiếu với plan.

### Giai đoạn 1: trước khi phát hành rộng

**F1 (M). Transaction đang mở bị mất mà không báo** [Inference]

- Một console "đang giữ việc" khi có truy vấn đang chạy, hoặc có phiên với trạng thái `inTransaction`, `failedTransaction` hoặc `unknown`. `failedTransaction` được tính vì người dùng vẫn có thể quay về savepoint.
- Đóng tab, đổi kết nối của tab và đóng cửa sổ: hỏi xác nhận. Người dùng từ chối thì không có gì thay đổi.
- Sửa kết nối (loại cần kết nối lại), xóa đăng nhập Entra và xóa kết nối: chặn kèm thông báo khi server báo transaction đang mở hoặc đã lỗi; hỏi xác nhận khi trạng thái là `unknown`.
- MySQL hiện luôn báo `unknown`. Phải đọc cờ `SERVER_STATUS_IN_TRANS` từ gói OK gần nhất. Có cờ thì báo `inTransaction`, không có thì báo `idle`. Khi chưa có gói OK (câu lệnh vừa lỗi) thì ping một lần rồi đọc lại; ping lỗi hoặc quá 4 giây thì báo `disconnected`.
- Thanh trạng thái MySQL giữ nhãn "Console session open" cho cả `unknown` và `idle`, vì nhãn "Auto-commit" sai khi `autocommit=0`.

**F2 (M). Import và export có thể treo** [Inference]

- Import PostgreSQL chờ khóa tối đa 5 giây. Import MySQL chờ metadata lock và row lock tối đa 5 giây.
- Export chờ khóa tối đa 4 giây nhưng không giới hạn tổng thời gian đọc.
- Hộp thoại export có nút Cancel. Khi hủy, file đích cũ còn nguyên.
- Đóng cửa sổ khi công cụ dữ liệu đang chạy: hỏi xác nhận thay vì từ chối. Nếu đồng ý thì hủy export trước khi thoát.

**F3 (M). Bộ lọc và sắp xếp PostgreSQL không dùng được index**

- Lọc theo giá trị dùng `=`, lọc theo NULL dùng `IS NULL`.
- Chỉ thêm `NULLS LAST` khi cột cho phép NULL. Thứ tự hiển thị không đổi.
- Số đo trên PGlite, 200.000 dòng: lọc 29 ms xuống 0,17 ms; sắp xếp `DESC` theo khóa chính 143 ms xuống 0,12 ms. PGlite dùng PostgreSQL 19 bản WASM, không phải 16–18.
- Giới hạn còn lại: sắp xếp `DESC` trên cột cho phép NULL vẫn cần `NULLS LAST`, nên index thường không giúp được.

**F4 (M). Hai cửa sổ ứng dụng ghi đè bản nháp của nhau** [Inference]

- Mở ứng dụng lần hai thì cửa sổ đang có được khôi phục và đưa lên trước; tiến trình thứ hai thoát.
- Khi đặt `ROWQUILL_ACCEPTANCE_WORKSPACE`, bỏ qua giới hạn này để script kiểm thử vẫn chạy.
- Đã cân nhắc khóa file bằng thư viện chuẩn: không cần dependency nhưng không đưa được cửa sổ cũ lên trước.

**F7 (S). NOTICE của PostgreSQL bị mất**

- Bản sao mô phỏng mất thông báo trong 20/200 lần chạy.
- Mọi NOTICE nhận được trước khi câu lệnh kết thúc phải tới tab Messages, kể cả khi câu lệnh lỗi.
- Kênh chứa 64 thông báo. Khi tràn, hiện một dòng cho biết số thông báo đã bỏ qua.

**F13 (S). CI Windows chưa chạy ứng dụng**

- Đính chính báo cáo review: kiểm thử `windows_credential_manager_roundtrip` đã có trong `profiles_pg.rs`. Vấn đề là không có job Windows nào chạy nó.
- Job `desktop` chạy kiểm thử đó và một script mở `rowquill.exe`, chờ workspace được lưu, rồi kiểm tra F4.
- Credential Manager có dùng được trên runner GitHub hay không: [Unverified].

### Giai đoạn 2: đúng dữ liệu

**F6 (S). Ứng dụng hết giờ nhưng truy vấn vẫn chạy trên server** [Inference]

- Duyệt bảng: giới hạn mỗi câu lệnh 15 giây trên server. Chi tiết đối tượng và cây đối tượng: 8 giây. Chờ khóa: 4 giây.
- PostgreSQL dùng `BEGIN READ ONLY` với `SET LOCAL`, để thiết lập không rò sang phiên khác khi đi qua connection pooler.
- MySQL dùng `max_execution_time` (chỉ áp dụng cho `SELECT`) và `lock_wait_timeout`. SQLite đã tự dừng sau 12 giây.
- PostgreSQL trả SQLSTATE 57014 thì hiện thông báo dễ hiểu.

**F8 (S). So sánh dữ liệu báo khác biệt giả do múi giờ**

- Khi so sánh, hai phía dùng cùng thiết lập: PostgreSQL `TimeZone=UTC`, `DateStyle='ISO, YMD'`, `IntervalStyle=postgres`; MySQL `time_zone='+00:00'`.
- Không áp dụng cho xuất CSV và cross-source. Giá trị `TIMESTAMP` của MySQL không kèm offset, nên đổi múi giờ sẽ âm thầm đổi ý nghĩa của file.

**F9 (S). Không xóa được kết nối thường**

- Xóa được mọi loại kết nối từ menu của Explorer và từ hộp thoại sửa kết nối, luôn có xác nhận.
- Xóa hồ sơ kèm mật khẩu database, mật khẩu SSH và đăng nhập Entra trong một thao tác. Lịch sử truy vấn được giữ.
- Console có SQL được giữ lại ở trạng thái chưa gán kết nối.

**F10 (S). Lịch sử lưu mật khẩu và không có giới hạn**

- Bỏ qua cả câu lệnh nếu có từ nguyên vẹn `PASSWORD` hoặc `IDENTIFIED`, không phân biệt hoa thường. `password_hash` vẫn được lưu.
- Chấp nhận bỏ sót một số câu vô hại, ví dụ `SELECT password FROM users`. Panel lịch sử ghi rõ quy tắc này.
- Giới hạn đã biết: không nhận ra mật khẩu nằm trong URL như `postgres://user:secret@host`.
- Giữ 5.000 câu lệnh mới nhất tính trên mọi kết nối.

**F11 (S). Phân trang không ổn định**

- Phạm vi rộng hơn báo cáo review: bảng không có khóa chính mà người dùng đã sắp xếp thì không có tiêu chí phụ nào.
- SQLite: thêm row id khi bảng có row id và tên đó không bị cột che. Áp dụng cả khi có khóa chính, vì khóa chính không phải INTEGER trong SQLite có thể chứa NULL lặp.
- Các trường hợp còn lại không có khóa chính (bảng MySQL, view, bảng SQLite không dùng được row id): thêm mọi cột làm tiêu chí phụ. MySQL so sánh theo byte để collation không gộp các giá trị khác nhau.
- Giới hạn cần theo dõi: tài liệu MySQL cho phép chỉ so sánh `max_sort_length` byte đầu (mặc định 1.024). Khi thử trên MySQL 8.4, các khóa nhị phân này được so sánh đầy đủ. Ghi bằng comment `shortcut:`.
- Hành vi sắp xếp của JSON và geometry: [Unverified], kiểm tra trên CI MySQL.

**F15 (N). Số REAL của SQLite hiển thị sai dạng**

- `1.0` hiện là `1.0`, `1e300` hiện là `1e300` thay vì 301 ký tự. Áp dụng cho console, bảng, xuất CSV và so sánh.
- Dạng số mũ vẫn khác văn bản của SQLite (`1.0e+300`). Cross-source không bị ảnh hưởng vì khóa kiểu REAL vốn đã bị từ chối.

### Giai đoạn 3: giới hạn, tốc độ, nền tảng

**F5 (S). Giới hạn 120 giây cố định và không báo khi đủ dòng**

- Mỗi kết nối có `queryTimeoutSeconds`, mặc định 120, cho phép 10 đến 86.400. Áp dụng cho Run, Run script và Explain trên cả ba engine.
- Thông báo hết giờ nêu đúng số giây đã cấu hình. Đổi giá trị này cần kết nối lại.
- Khi đạt 10.000 dòng hoặc 32 MiB, giao diện báo ngay rằng truy vấn vẫn đang chạy và có thể hủy.

**F12 (S). Autocomplete mở kết nối mới cho mỗi yêu cầu**

- Lưu danh sách cột theo kết nối, schema và tên bảng trong 60 giây. Không lưu kết quả rỗng.
- Xóa khi làm mới Explorer, khi sửa hoặc xóa kết nối.

**F16 (N). TLS của MySQL bỏ qua kho chứng chỉ hệ điều hành**

- Dùng chứng chỉ của hệ điều hành cùng CA tùy chỉnh, giống PostgreSQL. Lọc bỏ chứng chỉ không đọc được trước khi đưa cho driver.

**F17 (N). Giao diện tiếng Việt còn thiếu**

- Dịch panel lịch sử, panel đoạn SQL mẫu và khung xem ô dữ liệu.

### Giai đoạn 4: refactor

**F14 (S). `App.tsx` làm quá nhiều việc**

- Chuyển phiên, truy vấn đang chạy, transaction và Explain sang hook `useConsoleSessions`. Hành vi không đổi; mọi kiểm thử hiện có và kiểm thử của F1 phải qua mà không sửa.

## 6. Quyết định cần người duyệt xem lại

Đây là lựa chọn của người viết, chưa được người dùng xác nhận:

| Quyết định | Giá trị | Nếu đổi |
|---|---|---|
| Số câu lệnh lịch sử được giữ | 5.000, tính chung | Một hằng số |
| Câu lệnh có mật khẩu | Bỏ cả câu, không che một phần | Che một phần cần bộ phân tích cho từng engine |
| Khoảng thời gian chờ truy vấn | 10–86.400 giây, mặc định 120 | Hai hằng số |
| Thời hạn cache cột | 60 giây | Một hằng số |
| Chờ khóa khi import / khi đọc | 5 giây / 4 giây | Theo giá trị đã có trong repo |
| Đóng cửa sổ khi đang export hoặc import | Hỏi, không chặn | Chặn như cũ có thể giữ người dùng lại |
| Dependency mới | `tauri-plugin-single-instance` | Khóa file, không đưa được cửa sổ cũ lên trước |

Người thực hiện tự quyết: tên biến cục bộ, cách chia hàm riêng tư, câu chữ tiếng Việt của bản dịch, vị trí nút theo mẫu giao diện sẵn có.

## 7. Phát hiện mới, chưa đưa vào plan

Console MySQL chạy mọi câu lệnh qua prepared statement (`driver/mysql.rs`, hàm `receive`). Một báo cáo của dự án khác cho biết MySQL 8.4.11 trả lỗi 1295 cho `BEGIN` và `START TRANSACTION` theo cách này: <https://github.com/0xErwin1/dbflux/issues/701>. **[Unverified]** với Rowquill. Nếu đúng, người dùng chỉ mở được transaction MySQL bằng `SET autocommit=0`.

Task 1 của plan có bước ghi nhận hành vi này trên CI. Cách sửa cần quyết định riêng, vì chạy lại bằng text protocol làm mất cơ chế chặn nhiều câu lệnh trong một lần chạy.

## 8. Điều kiện hoàn thành

- Mỗi mục F1–F17 có kiểm thử thất bại trước khi sửa và qua sau khi sửa. Ngoại lệ: F14 là refactor, F13 là cấu hình CI.
- `npm run check`, `npm run test:e2e`, `cargo fmt --check` và clippy với `-D warnings` đều sạch.
- Bốn job CI (`desktop`, `platform-preview`, `postgres`, `mysql-sqlite`) đều xanh.
- Kiểm tra bằng tay trên Windows: mở ứng dụng lần hai, đóng tab khi đang `BEGIN`, hủy một lần export lớn.
