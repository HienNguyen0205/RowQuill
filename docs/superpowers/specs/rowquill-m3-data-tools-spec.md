# Rowquill M3 · Công cụ schema và dữ liệu

M3 bổ sung sơ đồ ER, so sánh schema, bản xem trước migration, so sánh dữ liệu, nhập CSV/JSON và xuất CSV theo luồng. Rust quản lý kết nối, đọc metadata, tính khác biệt, chuẩn bị SQL và thực hiện I/O. Giao diện Tauri dùng chung cây Explorer, console và hệ thống phím tắt của Rowquill.

## Luồng thao tác

1. Mở **Công cụ schema** từ thanh công cụ hoặc bảng lệnh. Trong cây Explorer, chọn schema và nhấn Shift+F10 để mở sơ đồ hoặc so sánh trực tiếp.
2. Trong sơ đồ, lọc theo tên, đổi mức thu phóng, chọn bảng để xem khóa ngoại, đi tới bảng liên quan hoặc mở dữ liệu và định nghĩa đối tượng. Mỗi thẻ hiển thị bảy cột đầu, đánh dấu khóa chính và cho biết số cột còn lại.
3. Chọn nguồn mong muốn và đích hiện tại. Chạy so sánh, lọc theo loại thay đổi và mở từng mục để xem hai phía. Từ **Xem trước migration**, sao chép SQL hoặc mở bản nháp trong console đã chọn đúng kết nối đích. Mọi thao tác chạy SQL vẫn qua console. Bản xem trước ghi rõ số thay đổi cần xử lý thủ công.
4. Nhấn Shift+F10 trên bảng để so sánh dữ liệu, nhập tệp hoặc xuất toàn bộ bảng. So sánh dữ liệu hiển thị tổng số dòng thêm, xóa, thay đổi và giống nhau, kèm giá trị trước và sau theo khóa chính.
5. Chọn tệp nhập từ hộp thoại hệ điều hành. Rà soát dữ liệu mẫu và ánh xạ cột trước khi áp dụng một giao dịch. Lỗi kiểm tra tệp chặn áp dụng. Lỗi khi chèn xác định dòng gây lỗi. Kết quả thành công báo số dòng đã chèn. Tải lại lưới bảng đang mở để thấy dữ liệu mới.

## Phạm vi hỗ trợ

| Tính năng | PostgreSQL 16–18 | MySQL 8.4 | SQLite 3 |
| --- | --- | --- | --- |
| ER và so sánh schema | Bảng, view, cột, khóa, chỉ mục, constraint và trigger | Bảng, view, cột, khóa, chỉ mục, check và trigger | Bảng, view, cột, khóa, chỉ mục, trigger và khai báo bảng |
| SQL migration sinh tự động | Tạo bảng thường đơn giản và thêm cột nullable ở cuối | Tạo bảng InnoDB đơn giản và thêm cột nullable ở cuối | Rà soát thủ công với khai báo SQLite |
| So sánh dữ liệu | Hai bảng có khóa chính và cột cùng tên, kiểu | Hai bảng có khóa chính và cột cùng tên, kiểu | Hai bảng có khóa chính và cột cùng tên, kiểu |
| Nhập dữ liệu | Bảng thường hoặc phân vùng, các kiểu cột có tham số được Rowquill hỗ trợ | Bảng InnoDB | Bảng thường, gồm STRICT và WITHOUT ROWID |
| Xuất CSV | Tất cả dòng có quyền đọc | Tất cả dòng có quyền đọc | Tất cả dòng có quyền đọc |

- So sánh schema theo tên đối tượng. Metadata lặp lại cho kết quả theo thứ tự ổn định. Biểu thức SQL có thể khác cách viết hoặc chứa tên schema riêng của máy chủ. Việc đổi tên, thay đổi hoặc xóa cấu trúc, thêm khóa ngoại, chuyển hệ quản trị và trường hợp DDL phức tạp đi vào danh sách rà soát thủ công.
- Mỗi schema hỗ trợ tối đa 200 bảng và view, với 6 MiB metadata. Đồ thị vẽ cạnh trong schema đang xem. Khóa ngoại sang schema khác hiển thị tên schema đích. PostgreSQL có thể mở định nghĩa đích khi tài khoản có quyền.
- So sánh dữ liệu đọc tối đa 2.000 dòng và 4 MiB mỗi bên. Hai bảng phải dùng cùng hệ quản trị và có khóa chính duy nhất, khác NULL. Kết quả dùng giá trị mà driver đọc được. SQLite còn phân biệt kiểu lưu trữ tại từng ô. Hai phía được đọc qua hai kết nối, vì vậy nên so sánh trong khoảng thời gian dữ liệu ổn định. Giao diện hiển thị tối đa 100 khác biệt đầu tiên.
- CSV nhập ở UTF-8, có tiêu đề cột. `\N` biểu thị SQL NULL, ô trống biểu thị chuỗi rỗng, và dấu gạch chéo ngược ở đầu giá trị có thể được bảo toàn bằng cách lặp đôi. JSON nhận mảng đối tượng phẳng với chuỗi, số, boolean hoặc null. Trường thiếu ánh xạ thành NULL. Cột đích bỏ ánh xạ dùng mặc định của cơ sở dữ liệu. Giới hạn mỗi lần là 8 MiB, 2.000 dòng và 128 cột.
- Nhập dùng lệnh INSERT với giá trị bind và ràng buộc của hệ quản trị. Giao dịch sẽ thất bại nếu khóa đã tồn tại. Tùy chọn chỉ đọc của kết nối chặn nhập. Bản xem trước giữ dữ liệu đã đọc trong bộ nhớ, gắn với cửa sổ và cấu hình kết nối, dùng một lần và hết hạn sau 15 phút.
- Xuất bảng ghi từng dòng vào tệp tạm cạnh tệp đích và hoàn tất trước khi thay thế tệp CSV. Giá trị nhị phân hiển thị ở dạng hex theo driver. Mặc định bật vô hiệu hóa công thức bảng tính. Tắt tùy chọn này nếu cần bảo toàn nguyên văn các chuỗi bắt đầu bằng ký tự công thức.

## Kiểm thử

- Rust kiểm tra tính lặp lại của diff, hướng và quoting của migration, khóa ngoại ghép, độ chính xác của số JSON, dòng lỗi CSV, rollback khi trùng khóa, phân biệt NULL với chuỗi rỗng và xuất tệp SQLite qua mốc 10.000 dòng.
- Chạy ca PostgreSQL và MySQL với fixture riêng. SQL migration thử nghiệm chỉ được thực thi trong fixture.
- Playwright kiểm tra mở công cụ bằng bàn phím, đi theo khóa ngoại, mở SQL nháp trên đích, ánh xạ cột, đối chiếu dữ liệu và hiển thị kết quả xuất.

Tham chiếu metadata của [PostgreSQL](https://www.postgresql.org/docs/18/catalog-pg-constraint.html), [MySQL](https://dev.mysql.com/doc/refman/8.4/en/information-schema-key-column-usage-table.html) và [SQLite](https://www.sqlite.org/pragma.html#pragma_table_xinfo).
