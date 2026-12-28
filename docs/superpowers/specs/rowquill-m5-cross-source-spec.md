# M5 · Truy vấn xuyên nguồn

Đề xuất cho ca cần dò hai bộ dữ liệu vốn nằm ở hai kết nối. Chọn một bảng và một cột khóa ở mỗi phía, xem trước số hàng và giới hạn, rồi chạy phép nối trong Rust. Dùng phím Tab để chọn nguồn, cột và nút chạy. Lưới kết quả dùng lại các thao tác bàn phím của workspace.

## Dữ liệu và quyền

Đọc catalogue và dữ liệu qua hai profile do người dùng chọn. Mỗi profile cần quyền xem metadata và SELECT trên bảng tương ứng. Hiển thị tên hai profile và phạm vi cột trước khi chạy. Giữ dữ liệu trung gian trong bộ nhớ của tác vụ, có giới hạn hàng ở mỗi nguồn, số hàng kết quả và dung lượng. Hủy hoặc lỗi ở một phía dừng toàn bộ tác vụ với thông báo chỉ rõ nguồn. Dữ liệu chỉ ra khỏi workspace khi người dùng chọn xuất kết quả.

Ứng viên đầu tiên nối trong theo khóa nguyên cùng miền giá trị hoặc khóa văn bản so sánh chính xác. Khóa NULL rời khỏi phép nối. Cặp khóa trùng tạo từng hàng khớp và tính vào hạn mức kết quả. UI báo rõ khi chạm hạn mức để người dùng phân biệt kết quả giới hạn với kết quả đầy đủ.

## Ma trận kiểm thử đề xuất

| Engine | Kiểm thử |
| --- | --- |
| PostgreSQL 16–18 và MySQL 8.4 | Khóa trùng, NULL, Unicode, số nguyên lớn, quyền SELECT bị thiếu ở từng phía |
| PostgreSQL 16–18 và SQLite | Khóa SQLite khác kiểu, tệp bị đóng trong lúc chạy, chạm giới hạn và hủy |
| Windows, macOS, Ubuntu | Chọn nguồn và chạy bằng bàn phím, xem trạng thái thực thi, đọc lưới và xuất cột đã chọn |

Chốt phạm vi sau khi có bảng mẫu, loại khóa và kích thước dữ liệu đại diện từ một ca sử dụng thực tế.
