# M5 · Xác thực doanh nghiệp

Đề xuất triển khai một cơ chế đăng nhập cho một cặp nhà cung cấp danh tính và dịch vụ cơ sở dữ liệu. Trong hộp kết nối, hiển thị phương thức, kết nối đích và tiến trình đăng nhập. Người dùng có thể bắt đầu, hủy và thử lại bằng bàn phím. Khả năng đăng nhập xuất hiện khi driver và cấu hình profile xác nhận hỗ trợ cặp đã chọn.

## Dữ liệu và quyền

Nguồn dữ liệu gồm cấu hình nhà cung cấp, profile cơ sở dữ liệu và phản hồi xác thực. Máy chủ xác nhận thông tin xác thực và ánh xạ danh tính sang role do quản trị viên cấp. Rowquill giới hạn quyền yêu cầu theo cơ chế đã chọn và loại bỏ bí mật khỏi lịch sử, log và workspace. Kho hệ điều hành giữ thông tin cho phép lưu, theo chính sách của tổ chức. Phiên dùng kho trong bộ nhớ yêu cầu đăng nhập lại khi mở app. Hủy hoặc xóa profile giải phóng thông tin phiên và xóa mục ứng dụng đã lưu.

## Ma trận kiểm thử đề xuất

| Engine hoặc nền tảng | Kiểm thử |
| --- | --- |
| PostgreSQL hoặc MySQL được chọn | Thành công với role thử nghiệm, xác thực đúng nhưng thiếu quyền SQL, hết hạn, thu hồi, máy chủ sai đích |
| Engine còn lại và SQLite | Chỉ hiển thị phương thức kết nối được driver hỗ trợ |
| Windows và macOS | Điều hướng bàn phím, hủy ở màn hình đăng nhập, lưu hoặc xóa qua kho hệ điều hành |
| Ubuntu | Đăng nhập theo phiên, mở lại app yêu cầu xác thực lại |

Chốt cơ chế và quy trình lưu sau khi có tenant thử nghiệm, role tối thiểu và máy chủ được cấp phép để kiểm thử.
