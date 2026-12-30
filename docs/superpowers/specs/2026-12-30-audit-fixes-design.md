# RowQuill: đặc tả sửa 20 phát hiện từ đợt audit

Trạng thái: chờ duyệt. Mốc code: `52ef992`. Plan: `docs/superpowers/plans/2026-12-30-audit-fixes.md`.

Nhãn chứng cứ:

- Không có nhãn: đọc trực tiếp từ code hoặc nguồn thư viện đang dùng.
- **[Đã chạy]**: đã tái hiện.
- **[Inference]**: suy ra từ code, chưa tái hiện.
- **[Unverified]**: chưa kiểm chứng, plan có bước kiểm tra.

Số 1–20 giữ nguyên số trong báo cáo audit.

## 1. Mục đích

Đợt audit chấm 7,5/10. Rủi ro nằm ở bốn nhóm:

1. Ứng dụng chạy một câu lệnh khác với câu người dùng định chạy (2, 5).
2. Phiên hoặc công cụ bị kẹt, giao dịch vẫn giữ khóa (1, 3, 4, 17).
3. Dữ liệu ghi hoặc hiển thị sai mà không báo (6, 7, 8, 16, 20).
4. Mất SQL, snippet hoặc giao dịch đang làm (3, 9, 10, 15).

Mục tiêu là sửa đủ 20 mục bằng thay đổi nhỏ, tại chỗ, mỗi mục có kiểm thử riêng.

## 2. Phạm vi

### Mục tiêu

- Chạy theo con trỏ không trả về một mảnh nằm trong thân routine.
- Mọi lần chạy kết thúc bằng một sự kiện `finished`, kể cả khi code của ứng dụng panic.
- Xuất rồi nhập lại một bảng giữ nguyên giá trị nhị phân, boolean, dấu thời gian và chuỗi rỗng.
- Hai schema khác nhau ở index, trigger hoặc check thì công cụ so sánh báo khác.
- Lỗi đọc dữ liệu cục bộ không dẫn đến việc ghi đè hoặc bỏ SQL mà không hỏi.
- Console MySQL chạy được `START TRANSACTION` và `CREATE PROCEDURE`.

### Ngoài phạm vi

- Bảy phát hiện nhỏ đã bỏ khỏi báo cáo: kiểu cột PostgreSQL không nhập được, thứ tự khóa chính khi duyệt MySQL, `geomcollection`, `\r\r\n` khi lưu file, lệnh Tauri đồng bộ, `Enter` trên tiêu đề cột, quyền file 0600.
- Hỗ trợ thật cho `COPY … FROM STDIN` và lệnh `DELIMITER` của client `mysql`.
- Trình phân tích cú pháp SQL đầy đủ cho từng engine.
- Khôi phục kết quả truy vấn sau khi trang nạp lại.
- Tách tiếp `App.tsx` ngoài phần lưu trữ.

### Không được để xảy ra

- Bộ tách câu lệnh đoán sai theo hướng nguy hiểm. Khi không chắc, nó trả về đoạn lớn hơn hoặc từ chối, không trả về mảnh bên trong.
- Đường chạy mới của MySQL cho phép hai câu lệnh trong một lần chạy.
- Hộp xác nhận hiện khi không có gì để mất.
- Bản sửa làm đổi nội dung CSV của bảng nhiều cột đã xuất trước đây.

## 3. Ràng buộc

- PostgreSQL 16–18, MySQL 8.4, SQLite; Rust edition 2024; React 19; TypeScript 7.
- Không thêm dependency. `futures-util` đã có sẵn cho `catch_unwind`.
- Không thêm lệnh Tauri.
- Chuỗi giao diện mới đi qua `t()`; mã lỗi mới có bản dịch trong `viErrors` của `src/app/locales/vi-VN.ts`.
- Mật khẩu không xuất hiện trong thông báo lỗi.
- Kiểm thử Rust không cần database chạy được trên máy phát triển bằng toolchain MSVC. Kiểm thử cần MySQL, PostgreSQL hoặc pldebugger chạy trên CI.

## 4. Các hướng tiếp cận

| Hướng | Ưu điểm | Nhược điểm |
|---|---|---|
| **A. Sửa tại chỗ, mỗi mục một commit** (chọn) | Diff nhỏ, hoàn tác từng mục, dùng lại cơ chế có sẵn | Bộ tách câu lệnh vẫn là lexer, có trường hợp phải từ chối |
| B. Dùng `sqlparser` để tách câu lệnh | Hiểu cấu trúc tốt hơn | Thư viện không phủ hết cú pháp của máy chủ; một câu không phân tích được sẽ không chạy được |
| C. Chỉ sửa 1–6 trước | Phát hành nhanh nhất | Người dùng yêu cầu sửa tất cả; các mục còn lại vẫn ghi sai dữ liệu |

Plan xếp 1–6 vào hai giai đoạn đầu, nên có thể dừng và phát hành sau từng giai đoạn.

## 5. Hành vi sau khi sửa

### Giai đoạn 1: chạy nhầm và kẹt phiên

**1. Panic làm tab treo [Đã chạy ở Inspect]**

- Câu lệnh kết thúc bằng khoảng trắng Unicode, ví dụ dấu cách không ngắt, chạy và Inspect bình thường.
- Nếu tác vụ chạy truy vấn panic, tab nhận `finished` với trạng thái `failed`, mã `internal`, phiên bị đóng. Phiên bị đóng vì trạng thái kết nối không còn đáng tin.
- Kết quả có chữ không phải UTF-8 (sau `SET client_encoding`) báo lỗi `result_encoding`, nêu cách đặt lại `client_encoding`. Phiên và giao dịch giữ nguyên.

**2. `Ctrl+Enter` trong thân routine [Đã chạy bộ tách]**

- PostgreSQL: con trỏ trong `CREATE FUNCTION … BEGIN ATOMIC … END` hoặc `CREATE RULE … DO (…; …)` trả về cả câu `CREATE`.
- MySQL: con trỏ trong `CREATE`/`ALTER` của procedure, function, trigger hoặc event có `BEGIN … END` trả về cả câu.
- MySQL: ứng dụng từ chối với mã `compound_statement` và yêu cầu chọn cả câu lệnh trong hai trường hợp: thân routine dùng `IF`, `WHILE`, `LOOP` hoặc `REPEAT` mà không có `BEGIN`; hoặc con trỏ nằm sau một dòng `DELIMITER`.
- Chọn đoạn SQL rồi chạy vẫn như cũ.

**3. `F5` nạp lại ứng dụng [Đã chạy trên bản đóng gói]**

- `F5` và `Ctrl+R` không còn nạp lại trang. `F5` trong debugger và công cụ phiên/khóa vẫn hoạt động.
- Menu chuột phải của WebView chỉ hiện trong ô nhập hoặc khi có chữ được chọn, vì menu mặc định có mục tải lại **[Unverified]**.
- Nếu trang vẫn bị nạp lại, phía Rust đóng mọi phiên và phiên gỡ lỗi của cửa sổ đó ngay khi trang mới bắt đầu tải.

**4. Debugger khóa khi routine báo lỗi**

- Routine báo lỗi thì debugger kết thúc, hiện nguyên văn thông báo của PostgreSQL kèm SQLSTATE, với mã `debug_failed`. Mở lại debugger được ngay.
- Lỗi `42883`, `55000`, `42501` do chính routine gây ra không còn bị báo thành lỗi extension hoặc thiếu quyền debugger.
- Panic trong debugger trả về lỗi `internal` và giải phóng trạng thái bận.

**5. Con trỏ nhảy về câu lỗi**

- Con trỏ chỉ được đưa tới vị trí lỗi một lần cho mỗi lần chạy lỗi. Chuyển tab đi và về giữ nguyên vị trí con trỏ. Gạch đỏ tại vị trí lỗi vẫn còn.

**17. `COPY … STDIN/STDOUT`**

- Báo mã `copy_stream`, nói rõ console không cung cấp luồng dữ liệu và phiên đã đóng. Phiên thật sự được đóng, vì máy chủ đang chờ dữ liệu và không nhận truy vấn tiếp theo **[Inference]**.

### Giai đoạn 2: dữ liệu sai

**6. Nhập CSV/JSON**

| Tình huống | Hành vi mới |
|---|---|
| Cột nhị phân (MySQL `binary`, `varbinary`, `*blob`, `bit`; SQLite khai báo chứa `BLOB` hoặc không khai báo kiểu), giá trị bắt đầu bằng `0x` | Giải mã thành byte. Phần hex sai thì lỗi ở dòng đó và rollback |
| Cột nhị phân, giá trị không bắt đầu bằng `0x` | Ghi nguyên văn như trước |
| `true`/`false` vào MySQL `tinyint(1)` hoặc SQLite khai báo chứa `BOOL` hay `INT` | Ghi `1`/`0`, cho cả CSV và JSON |
| Cột MySQL có `ON UPDATE CURRENT_TIMESTAMP` | Chọn được khi ánh xạ. Chỉ cột `VIRTUAL GENERATED` và `STORED GENERATED` bị loại |
| Dòng CSV một cột có chuỗi rỗng | Xuất thành `""`, nhập lại đủ dòng |

Giới hạn đã biết: một chuỗi chữ thật sự bắt đầu bằng `0x` trong cột `BLOB` của SQLite không phân biệt được với giá trị nhị phân đã xuất. Code ghi giới hạn này bằng comment `shortcut:`.

**7. So sánh schema**

- PostgreSQL: định nghĩa index gồm `DESC`, `NULLS FIRST/LAST`, operator class, collation, `INCLUDE`, `NULLS NOT DISTINCT`, `WITH`, `WHERE`. Trigger ghi thêm trạng thái khi khác mặc định: `disabled`, `replica`, `always`.
- MySQL: check bị tắt có thêm ` · NOT ENFORCED`.

**8. Sắp xếp số**

- Cột mà mọi giá trị khác `NULL` đều là số thì sắp theo giá trị số: `-10, -5, 0.45, 0.5, 1.25, 1.5, 2, 10.5`. Số nguyên và số thập phân dài không bị làm tròn khi so sánh.
- Cột có ít nhất một giá trị không phải số giữ cách sắp hiện tại. `NULL` giữ vị trí như hiện nay.

**16. Mở file từ Git**

- Tab chưa sửa: nạp nội dung vừa đọc. Tab đang sửa và nội dung trên đĩa khác: giữ bản đang sửa, hiện thông báo `This file differs from the version on disk. Your unsaved edits were kept.`

**20. Xuống dòng CRLF**

- Sửa ô có `\r\n` thì giá trị mới dùng `\r\n`. Ô trộn cả hai kiểu xuống dòng sẽ thành `\r\n` hết khi có chỉnh sửa. Ô không sửa giữ nguyên.

### Giai đoạn 3: MySQL, bộ nhớ, gợi ý

**10. Tham số trong SQL của MySQL**

- SQL chứa `?` hoặc `:ten` báo mã `mysql_parameters`, yêu cầu thay bằng giá trị. Phiên và giao dịch giữ nguyên.

**11. Lệnh MySQL không prepare được**

- Vẫn prepare trước. Chỉ khi máy chủ trả mã 1295 thì chạy lại đúng văn bản đó bằng giao thức văn bản.
- Mã 1295 chỉ xuất hiện sau khi máy chủ đã phân tích toàn bộ văn bản như một câu lệnh **[Unverified]**. Kiểm thử trên MySQL 8.4 phải chứng minh `START TRANSACTION; DELETE …` không xóa dòng nào. Nếu kiểm thử này không đạt thì bỏ mục 11, chỉ ghi giới hạn vào README.

**12. Bộ nhớ khi duyệt bảng PostgreSQL**

- Đọc từng dòng, dừng ngay khi vượt 32 MiB. Thông báo và số dòng mỗi trang không đổi. Một dòng đơn lẻ rất lớn vẫn phải nạp trọn.

**13. Gợi ý tên bảng**

- Gợi ý dùng mọi bảng và view đã nạp trong Explorer. Khi danh sách chạm giới hạn 150, trình soạn thảo hỏi lại sau mỗi phím gõ thay vì lọc danh sách đã cắt. Hộp tìm kiếm đối tượng vẫn giới hạn 100.

### Giai đoạn 4: lưu trữ, giao diện, tài liệu

**9, 15, 18. Lưu workspace và cài đặt**

- Phần khôi phục và lưu chuyển sang hook `useWorkspacePersistence`, có kiểm thử cho nhánh lỗi.
- Không đọc được workspace cũ: ứng dụng không ghi đè. Khi đóng, nếu có SQL chưa lưu thì hỏi `RowQuill could not restore the saved workspace, so these tabs will not be saved. Close and lose unsaved SQL?`
- Không đọc được cài đặt: thay đổi có hiệu lực trong phiên nhưng không ghi xuống đĩa, kèm một thông báo.
- Thay đổi cài đặt trước khi đọc xong được áp lại lên bản vừa đọc.
- Cài đặt vượt 1 MiB: quay về bản đã lưu gần nhất và báo lỗi. Cửa sổ đóng được.

**14. Liên kết tài liệu hỏng**

- Khôi phục hai file có hướng dẫn cho người dùng: cài debugger và cài Entra.
- Bỏ sáu liên kết còn lại trong README và một liên kết trong `docs/release/v1-checklist.md`, vì file đích là đặc tả nội bộ đã bị xóa ở `70c8c5f`.

**19. Explorer vẽ lại khi gõ**

- Gõ trong editor không vẽ lại cây đối tượng. Mức cải thiện chưa đo **[Inference]**.

## 6. Quyết định cần người duyệt xem lại

| Quyết định | Giá trị đề xuất | Nếu đổi |
|---|---|---|
| 12 file tài liệu đã xóa ở `70c8c5f` | Khôi phục 2, bỏ liên kết tới phần còn lại | Nếu là xóa nhầm: khôi phục cả 12, giữ mọi liên kết |
| Phiên sau panic | Đóng | Giữ phiên có nguy cơ dùng kết nối ở trạng thái lạ |
| File MySQL có `DELIMITER` | Từ chối chạy theo con trỏ sau dòng đó | Hỗ trợ `DELIMITER` là một tính năng riêng |
| `0x…` trong cột nhị phân | Coi là hex | Cần định dạng xuất mới để phân biệt |
| `true`/`false` trong CSV | Đổi thành `1`/`0` như JSON | Giữ kiểu JSON riêng, thêm một kiểu dữ liệu |
| Menu chuột phải của WebView | Tắt ngoài ô nhập và vùng chọn | Người dùng vẫn nạp lại trang được từ menu |
| Cài đặt không đọc được | Không ghi trong phiên đó | Ghi đè sẽ mất snippet cũ |

Người thực hiện tự quyết: tên biến cục bộ, cách chia hàm riêng tư, câu chữ tiếng Việt của bản dịch.

## 7. Rủi ro còn lại

- Tên cột MySQL trùng từ khóa `begin` trong thân routine có thể khiến bộ tách gộp cả phần sau vào một câu. Máy chủ sẽ báo lỗi cú pháp, không chạy mảnh nào.
- Các sửa đổi ở mục 4, 7, 10, 11, 12 và 17 chỉ được xác nhận khi CI chạy với database thật.
