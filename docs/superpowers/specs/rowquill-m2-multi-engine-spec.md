# Rowquill M2 · PostgreSQL, MySQL và SQLite

M2 mở rộng workspace v1 theo [product spec](2026-12-26-rowquill-product-spec.md) và [implementation plan](../plans/2026-12-26-rowquill-implementation-plan.md). Thứ tự triển khai là MySQL 8.4 rồi SQLite 3. PostgreSQL 16–18 tiếp tục dùng adapter và quyền năng v1.

## Hợp đồng và giao diện

- Profile lưu `engine` cùng thuộc tính kết nối. Các profile v1 thiếu `engine` được đọc là PostgreSQL. MySQL dùng máy chủ, cổng, cơ sở dữ liệu, tài khoản và TLS xác minh tên máy chủ. SQLite dùng đường dẫn tuyệt đối đến tệp có sẵn và cờ chỉ đọc. Profile SQLite không dùng mật khẩu hoặc tùy chọn mạng.
- **Kết nối mới** đổi trường nhập theo engine. Explorer và thanh trạng thái hiển thị engine. Kết nối đã lưu có thể đổi địa chỉ hoặc đường dẫn và giữ định danh profile. Tạo profile mới để chuyển sang engine khác.
- Rust mở một phiên độc lập cho mỗi console. Các adapter dùng chung giới hạn kết quả, batch có ACK, trạng thái kết thúc và chuỗi UTF-8 dùng để hiển thị hoặc xuất CSV. MySQL dùng xác thực TLS và prepared statement qua `mysql_async`. SQLite dùng `rusqlite` trên worker blocking và mở tệp với quyền truy cập đã chọn.
- Explorer MySQL duyệt cơ sở dữ liệu đã chọn trong profile. Explorer SQLite duyệt schema `main`. Adapter lấy danh sách bảng, view, cột và DDL, duyệt bảng bằng truy vấn có tham số cho bộ lọc, sắp xếp và phân trang. MySQL dùng backtick cho tên định danh. SQLite dùng dấu ngoặc kép. Bộ lọc của lưới chỉ đọc so sánh theo chuỗi biểu diễn của giá trị.
- Bản ghi hiển thị `NULL` riêng với chuỗi rỗng, giữ nguyên số nguyên 64-bit và MySQL DECIMAL. Dữ liệu nhị phân hiển thị hex. Giá trị nhị phân trên 64 KiB có phần xem trước và số byte gốc.

| Tính năng | PostgreSQL | MySQL | SQLite |
| --- | --- | --- | --- |
| Console độc lập, explorer, DDL, xem trước và CSV | Có | Có | Có |
| Hủy truy vấn | Driver PostgreSQL, đóng phiên | Gửi `KILL QUERY` trên kết nối riêng, đóng phiên đã hủy | Interrupt kết nối cục bộ, giữ phiên sau khi xác nhận dừng |
| Sửa trực tiếp trên lưới | Có | Lưới chỉ đọc, thao tác ghi qua SQL | Lưới chỉ đọc, thao tác ghi qua SQL khi mở tệp ghi được |
| Chạy script, công cụ giao dịch, EXPLAIN, định dạng và gợi ý schema | Có | Chạy từng câu qua prepared statement, dùng SQL trực tiếp cho giao dịch | Chạy từng câu, gồm cả định nghĩa trigger có dấu chấm phẩy nội bộ |
| SSH | Có | TLS trực tiếp | Tệp cục bộ |

MySQL có thể báo lỗi với lệnh SQL mà giao thức prepared statement của máy chủ không hỗ trợ. SQLite lưu thay đổi vào tệp đã chọn và dùng chế độ mở có sẵn. Bảng tạm thuộc console đã tạo chúng. [MySQL prepared statements](https://dev.mysql.com/doc/refman/8.4/en/sql-prepared-statements.html) · [MySQL KILL](https://dev.mysql.com/doc/refman/8.4/en/kill.html) · [rusqlite](https://docs.rs/rusqlite/0.37.0/rusqlite/)

## Kiểm thử

- Giữ nguyên các bộ Rust tích hợp PostgreSQL 16–18 và kiểm tra profile cũ khi mở lại workspace.
- Chạy Rust với MySQL 8.4 thật, CA chỉ hợp lệ cho `localhost`, một tài khoản fixture và một schema riêng. Xác minh CA và hostname, tên bảng có backtick, BIGINT UNSIGNED và DECIMAL, metadata, lọc, quyền chỉnh sửa và hủy truy vấn.
- Chạy Rust với tệp SQLite tạm. Xác minh mở ở chế độ chỉ đọc, tệp chưa có không được tạo, metadata, Unicode, số 64-bit, BLOB, lỗi nhiều câu trong một lượt, bảng tạm và hủy truy vấn.
- Chạy hai engine đồng thời trong một `Sessions`. Dùng Playwright để tạo profile MySQL và SQLite trong cùng workspace, chạy SQL ở từng console, chuyển tab và xác minh lưới chỉ đọc.

## Driver tiếp theo

- **SQL Server** có thể dùng `tiberius` cho TDS trực tiếp từ Rust hoặc `odbc-api` với Microsoft ODBC Driver 18. Thử TDS trước cho cấu hình SQL authentication và TLS. Kiểm tra ODBC với Windows Integrated Authentication hoặc Microsoft Entra ID nếu các môi trường triển khai cần các chế độ đó. ODBC thêm điều kiện cài driver riêng cho máy người dùng. [Tiberius](https://docs.rs/tiberius/latest/tiberius/) · [odbc-api](https://docs.rs/odbc-api/latest/odbc_api/) · [Microsoft ODBC Driver 18](https://learn.microsoft.com/en-us/sql/connect/odbc/microsoft-odbc-driver-for-sql-server)
- **Oracle** có thể thử crate `oracle` dựa trên ODPI-C. PoC cần xác nhận Oracle Client trên Windows x64, độ chính xác `NUMBER`, LOB, hủy truy vấn và cấu hình wallet/TLS trước khi thêm vào installer. [Rust driver oracle](https://docs.rs/oracle/latest/oracle/)
