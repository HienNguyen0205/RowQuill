# Bắt đầu với RowQuill

[Mục lục tài liệu](README.md) · [English](getting-started.md)

RowQuill là ứng dụng desktop để chạy SQL, duyệt bảng và so sánh dữ liệu trên PostgreSQL 16–18, MySQL 8.4 và SQLite 3. Bạn có thể thử ngay bằng SQLite trên máy, không cần cài máy chủ.

## Cài đặt

**Nếu đang dùng bản cũ**, hãy thoát RowQuill rồi sao lưu [thư mục dữ liệu](guides/connections.md#local-data). Trên Windows, mở `%LOCALAPPDATA%\com.rowquill.desktop` trong File Explorer. Bản Windows preview bên dưới dùng workspace schema 4. Bản dựng có tính năng bảng dữ liệu 1.1 sẽ nâng lên schema 5 để lưu mục yêu thích và cột ghim. Nếu quay về bản cũ, hãy khôi phục bản sao lưu tương thích khi RowQuill đã đóng.

- **Windows 11 x64** — Tải bộ cài MSI và tệp `.sha256` tại [v1.0.0-preview.3](https://github.com/HienNguyen0205/RowQuill/releases/tag/v1.0.0-preview.3). Đây là bản thử nghiệm chưa ký số. [Kiểm tra SHA-256](getting-started.md#windows-11-x64) trước khi cài.
- **macOS 15 và Ubuntu 24.04** — [Chọn gói CI đúng kiến trúc máy](getting-started.md#macos-and-ubuntu). Bản macOS chưa được Apple công chứng.

Mở **Settings → Tiếng Việt**. Nhấn `Ctrl+Shift+P` để tìm lệnh có dấu hoặc không dấu. Trên macOS, dùng `Cmd` thay `Ctrl` trong các bước dưới đây.

## Chạy câu SQL đầu tiên

1. Chọn **Kết nối mới**. Nhập thông tin máy chủ hoặc chọn tệp SQLite có sẵn. Nếu chưa có tệp, tạo một tệp theo hướng dẫn ở phần [cửa hàng mẫu](#thử-với-cửa-hàng-mẫu).
2. Nhấn **Thử kết nối**, chọn **Lưu kết nối**, rồi nhấn `Ctrl+T` để mở console cho kết nối vừa lưu.
3. Dán câu SQL sau, nhấn `Ctrl+Enter` và nhập `42` cho `:customer_id`.

```sql
SELECT :customer_id AS customer_id, 'Ready' AS status;
```

Kết quả có một dòng chứa `42` và `Ready`. Bỏ chọn **Nhớ giá trị trên máy này cho kết nối hiện tại** nếu dữ liệu nhạy cảm.

## Thử với cửa hàng mẫu

1. Nếu đã có SQLite CLI, mở một thư mục mới và chạy `sqlite3 shop.sqlite "VACUUM;"`. Tạo kết nối SQLite tới tệp trống đó, đặt tên **Paper Store**.
2. Mở console cho **Paper Store**, dán nội dung [shop.sql](examples/shop.sql) rồi nhấn `Ctrl+Shift+Enter` **một lần**. Script tạo bảng và thêm dữ liệu giả lập. Chỉ dùng trên tệp trống.
3. Dán [sales.sql](examples/sales.sql) vào console mới và nhấn `Ctrl+Enter`. Báo cáo có 12 khách hàng. Lina Costa đứng đầu với 7 đơn đã thanh toán, tổng cộng 732,00.
4. Mở bảng `orders` trong cây dữ liệu. Ở đơn `1001`, chọn ô `customer_id` có giá trị `8` rồi nhấn `F4`. Tab mới sẽ hiển thị khách hàng Luca Rossi.
5. Quay lại báo cáo, ghim kết quả rồi đổi `'paid'` thành `'pending'`. Chạy lại truy vấn và so sánh theo cột `customer`. Cả 12 dòng đều thay đổi, không có dòng nào được thêm hoặc xóa.

Khi làm việc với dữ liệu thật, chọn môi trường **Sản xuất** để nhận cảnh báo trước các câu lệnh nguy hiểm. **Chỉ đọc** trên thanh công cụ áp dụng cho console hiện tại. Cấu hình quyền sửa bảng ở phần kết nối và giới hạn quyền của tài khoản trên máy chủ.

[Phím tắt](guides/shortcuts.md) · [Sao chép và xuất dữ liệu](guides/tables.md) · [So sánh kết quả](guides/compare.md)
