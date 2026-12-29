# M5 · Truy vấn xuyên nguồn

Mở truy vấn xuyên nguồn từ bảng lệnh, menu Vận hành hoặc `Ctrl+Alt+J`. Chọn một bảng và một cột khóa ở mỗi phía, xem trước số hàng và giới hạn, rồi chạy phép nối trong Rust. Dùng Tab để chọn nguồn và cột, dùng `Ctrl+Enter` để xem trước rồi chạy. Lưới kết quả dùng lại các thao tác bàn phím, lọc, ẩn cột và xuất CSV của workspace.

## Dữ liệu và quyền

Đọc catalogue và dữ liệu qua hai profile do người dùng chọn. Mỗi profile cần quyền xem metadata và SELECT trên bảng tương ứng. Bản xem trước hiển thị tên profile, đích kết nối và phạm vi cột. Rust lưu xác nhận theo cửa sổ, gắn với hai bảng, cột khóa và đích đã xem. Nếu profile đổi đích, tài khoản, thiết lập TLS hoặc đường hầm SSH, ứng dụng yêu cầu xem trước lại trước khi đọc dữ liệu. Giữ dữ liệu trung gian trong bộ nhớ của tác vụ, có giới hạn hàng ở mỗi nguồn, số hàng kết quả và dung lượng. Hủy hoặc lỗi ở một phía dừng toàn bộ tác vụ với thông báo chỉ rõ nguồn. Dữ liệu chỉ ra khỏi workspace khi người dùng chọn xuất kết quả.

Phép nối trong hỗ trợ cặp khóa số nguyên hoặc cặp khóa văn bản. Số nguyên được so sánh chính xác, gồm giá trị lớn hơn ngưỡng số nguyên chính xác của JavaScript. Văn bản so sánh nguyên dạng, phân biệt hoa thường, dấu, khoảng trắng và dạng chuẩn hóa Unicode. Khóa NULL rời khỏi phép nối. Khóa trùng tạo từng cặp hàng khớp. SQLite kiểm tra kiểu lưu trữ thực tế của từng khóa trong phần dữ liệu đã đọc.

Mỗi lần chạy đọc tối đa 2.000 hàng từ mỗi bảng và trả tối đa 5.000 hàng ghép, với hạn mức 4 MiB cho mỗi đầu vào và kết quả, 64 KiB cho mỗi giá trị và 64 cột mỗi bảng. Số hàng xem trước chỉ đếm tới ngưỡng đầu vào. Nếu chạm giới hạn, giao diện chỉ rõ phía bị giới hạn và kết quả phản ánh phần đã đọc. Hai nguồn được đọc riêng theo quyền của mỗi kết nối. Nếu danh sách cột thay đổi sau khi xem trước, người dùng xem trước lại trước khi chạy.

## Ma trận kiểm thử

| Engine | Kiểm thử |
| --- | --- |
| PostgreSQL 16–18 và MySQL 8.4 | Khóa trùng, NULL, Unicode, số nguyên lớn, quyền SELECT bị thiếu ở từng phía |
| PostgreSQL 16–18 và SQLite | Khóa SQLite khác kiểu, tệp bị đóng trong lúc chạy, chạm giới hạn và hủy |
| Windows, macOS, Ubuntu | Chọn nguồn và chạy bằng bàn phím, xem trạng thái thực thi, đọc lưới và xuất cột đã chọn |

Theo dõi nhu cầu tăng hạn mức và chọn tập cột đầu vào dựa trên bảng mẫu và kích thước dữ liệu thực tế.
