# Rowquill M4 · Phân tích và chỉnh sửa SQL

M4 đưa kiểm tra ngữ nghĩa, quick fix và đổi tên có xem trước vào editor PostgreSQL. Rust phân tích câu SQL tại vị trí con trỏ theo dialect của kết nối, phân giải ký hiệu, đối chiếu metadata và trả về phạm vi chỉnh sửa UTF-16 cho Monaco. MySQL và SQLite có kiểm tra cú pháp và autocomplete theo phạm vi truy vấn.

## Thao tác

| Phím mặc định | Thao tác |
| --- | --- |
| Alt+Enter | Kiểm tra câu SQL tại con trỏ. Mở vị trí phát hiện hoặc chọn quick fix để xem trước. |
| Ctrl+Alt+R | Đổi tên alias bảng hoặc CTE tại con trỏ trong bản nháp PostgreSQL. |
| Ctrl+Space | Gợi ý tên theo dialect, alias bảng, CTE và cột được chiếu từ truy vấn con. |
| Space | Chọn hoặc bỏ chọn từng chỉnh sửa trong bản xem trước. |
| Ctrl+Z | Hoàn tác lần áp dụng trong editor. |

Hai lệnh mới có trong **Công cụ SQL**, bảng lệnh và trang cấu hình phím tắt. Các phát hiện còn hiển thị trên câu SQL đang được kiểm tra. Khi văn bản hoặc kết nối thay đổi, các đánh dấu cũ hết hiệu lực.

## Kiểm tra và quick fix

- Bộ phân tích nhận diện cột trùng tên giữa các bảng khi metadata xác định được đầy đủ, và cột được chỉ định qua alias nhưng không tồn tại. Quick fix thêm tên bảng hoặc alias để làm rõ cột, hoặc đề xuất sửa lỗi gõ gần đúng.
- SQLite và MySQL kiểm tra theo trình phân tích cú pháp của từng dialect. Các thông báo cú pháp phản ánh khả năng của parser. PostgreSQL hỗ trợ thêm phân tích CTE và bảng dẫn xuất khi xác định được tên cột từ câu SQL.
- Metadata lấy từ kết nối đã lưu, chịu giới hạn thời gian. Khi metadata không khả dụng, Rowquill chỉ báo những phát hiện có thể xác định từ câu SQL. Autocomplete dùng tên đã nạp trong Explorer và truy vấn metadata cho những bảng xuất hiện gần con trỏ.

## Phạm vi đổi tên

- Hỗ trợ alias bảng và CTE trong một câu SELECT PostgreSQL, gồm các truy vấn con, CTE lồng, tham chiếu tương quan, dấu sao có alias và các nhánh UNION, INTERSECT hoặc EXCEPT. Dùng tên hoặc một tham chiếu có định danh để chọn ký hiệu.
- Rust rà soát lại bản SQL đã thay đổi và loại phương án làm tham chiếu chuyển sang một nguồn khác. Các cấu trúc như LATERAL, hàm nguồn bảng, khóa FOR UPDATE và tham chiếu toàn bộ dòng ở dạng không định danh cần sửa thủ công. Tên định danh dài tối đa 63 byte UTF-8.
- Bản xem trước liệt kê vị trí, giá trị trước/sau và khai báo. Có thể bỏ chọn từng thay đổi và kiểm tra số mục được chọn. Áp dụng một phần có thể để lại tham chiếu mang tên cũ. Editor kiểm tra nội dung gốc trước khi áp dụng và giữ một bước Undo cho toàn bộ các mục được chọn.
- Các thao tác áp dụng sửa văn bản bản nháp của tab hiện tại. Việc chạy SQL vẫn qua lệnh Run của console. Giới hạn phân tích là 256 KiB mỗi câu và 2 MiB mỗi tài liệu.

## Nghiệm thu

- Rust kiểm tra phân giải đúng ký hiệu khi alias và CTE bị che khuất, khi con có tham chiếu tương quan và khi tên mới làm đổi cách liên kết. Fixture giữ nguyên chuỗi, bình luận và các câu khác trong script.
- Rust kiểm tra quick fix và phạm vi UTF-16 khi văn bản có emoji. Autocomplete kiểm tra alias của bảng dẫn xuất và kiểu quote của từng dialect.
- Playwright kiểm tra mở công cụ bằng phím, xem trước quick fix, loại từng chỉnh sửa, áp dụng và Undo, cùng việc trả focus về editor.
