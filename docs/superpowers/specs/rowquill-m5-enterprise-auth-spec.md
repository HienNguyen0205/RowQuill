# M5 · Xác thực doanh nghiệp

RowQuill hỗ trợ Microsoft Entra ID cho Azure Database for PostgreSQL Flexible Server trên Azure public cloud. Trong hộp kết nối PostgreSQL, chọn **Authentication method → Microsoft Entra ID · Azure PostgreSQL**. Nhập tên máy chủ dạng `<server>.postgres.database.azure.com`, tên database, role PostgreSQL đã ánh xạ với danh tính, ID tenant và ID ứng dụng.

Chọn **Sign in and test**, mở trình duyệt mặc định bằng **Open Microsoft sign-in** và nhập mã hiển thị. RowQuill kiểm tra kết nối sau khi Microsoft chấp thuận. Nhấn Esc để dừng lượt đăng nhập và thử lại trong cùng hộp kết nối. Lưu kết nối đã xác minh để dùng trong workspace. [Luồng đăng nhập bằng mã thiết bị](https://learn.microsoft.com/en-us/entra/identity-platform/v2-oauth2-device-code)

Quản trị viên bật Entra authentication trên Flexible Server, cấp role PostgreSQL tối thiểu và cung cấp ID của ứng dụng public client đã được cấp quyền ủy quyền tới tài nguyên Azure PostgreSQL. Bật **Allow public client flows** trên đăng ký ứng dụng và bảo đảm chính sách tenant cho phép luồng mã thiết bị. RowQuill yêu cầu phạm vi `https://ossrdbms-aad.database.windows.net/.default`. [Cấu hình máy chủ và role Entra](https://learn.microsoft.com/en-us/azure/postgresql/flexible-server/security-entra-configure) · [Phạm vi token PostgreSQL](https://learn.microsoft.com/en-us/python/api/overview/azure/postgresql-auth-readme)

## Dữ liệu và quyền

Rust trao đổi mã với máy chủ Microsoft qua HTTPS và dùng access token làm thông tin xác thực PostgreSQL. Kết nối trực tiếp qua cổng 5432 với chứng chỉ hệ điều hành và xác minh tên máy chủ. Access token và mã thiết bị nằm trong bộ nhớ Rust. Workspace và giao diện lưu hoặc hiển thị cấu hình công khai và mã người dùng.

Windows và macOS cho phép chọn **Stay signed in on this device**. Lựa chọn này xin thêm `offline_access` và lưu refresh token trong kho xác thực hệ điều hành nếu Microsoft cấp. Lần kết nối tiếp theo làm mới token gần hết hạn. Ubuntu giữ đăng nhập cho phiên ứng dụng. Mỗi lượt đăng nhập được gắn với đích đã xác minh. Các bản RowQuill cùng mở một workspace chỉ đọc token khớp lượt đăng nhập hiện tại.

**Clear saved sign-in** và **Remove connection…** dọn token lưu tại máy. Hủy bỏ lượt đăng nhập hiện tại. Thay đổi tenant, ứng dụng, máy chủ, database hoặc role yêu cầu xác minh trước khi lưu. Khi có giao dịch đang mở, người dùng commit hoặc rollback trước khi thay phiên đăng nhập, xóa xác thực hoặc xóa kết nối.

## Ma trận kiểm thử

| Engine hoặc nền tảng | Kiểm thử |
| --- | --- |
| Azure PostgreSQL | Fixture kiểm tra hành vi OAuth khi chờ, hết hạn và bị thu hồi, từ chối cấu hình sai đích và kiểm tra vòng đời token. Ca đăng nhập với role Azure và quyền SQL thực tế cần tenant đã được cấp quyền. |
| Engine còn lại và SQLite | Chỉ hiển thị phương thức kết nối được driver hỗ trợ |
| Windows và macOS | Điều hướng bàn phím, hủy ở màn hình đăng nhập, lưu hoặc xóa qua kho hệ điều hành |
| Ubuntu | Đăng nhập theo phiên, mở lại app yêu cầu xác thực lại |

Kiểm thử trình duyệt bao phủ bắt đầu, hủy, thử lại, lưu và xóa kết nối bằng bàn phím.
