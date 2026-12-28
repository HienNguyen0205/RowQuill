# M5 · Git workspace

Mở từ **Công cụ vận hành**, bảng lệnh hoặc Ctrl+Alt+G. Chọn thư mục gốc của Git working tree bằng hộp thoại hệ điều hành. Panel hiển thị branch và danh sách tối đa 400 tệp SQL đã thay đổi. Lọc theo đường dẫn, dùng phím mũi tên để chọn tệp, rồi chuyển giữa **Staged** và **Working tree**. **Mở trong trình soạn** đưa nội dung trên đĩa vào editor hoặc chuyển focus đến bản nháp của tệp đang mở.

Rust dùng libgit2 để đọc metadata của kho, HEAD, index và working tree. Hướng so sánh là HEAD → index khi xem staged và index → working tree khi xem dữ liệu đang sửa. Tệp SQL chưa theo dõi hiển thị ở lớp working tree. Việc đổi tên có thể xuất hiện thành cặp thêm và xóa. Bản diff giới hạn 256 KiB, 2.500 dòng và coi tệp trên 2 MiB như dữ liệu nhị phân. Chọn F5 để tải lại thay đổi.

Quyền lấy từ thao tác chọn thư mục trên máy. Rust lưu đối tượng kho cho phiên ứng dụng và xác thực mã kho tại mỗi lệnh. Xem trước dùng đường dẫn tương đối chính xác của tệp SQL. Mở tệp sử dụng đường dẫn chuẩn hóa trong working tree và chính sách đọc tệp SQL của workspace. Tích hợp Git sử dụng quyền đọc cục bộ. Việc ghi tệp vẫn qua lệnh lưu trong editor. [libgit2 diff options](https://docs.rs/git2/latest/git2/struct.DiffOptions.html)

Rust thử kho thường và branch mới, trạng thái staged và worktree cùng lúc, tệp chưa theo dõi, tên chứa ký tự glob, đường dẫn vượt thư mục và giới hạn patch. Playwright kiểm tra thao tác bàn phím, chuyển lớp diff và quay lại bản nháp đã có. Các ca Git chạy trên Windows, macOS và Linux trong CI.
