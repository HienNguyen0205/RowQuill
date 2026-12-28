# M5 · Debugger theo engine

Đề xuất thử nghiệm PostgreSQL với thủ tục PL/pgSQL trong cơ sở dữ liệu fixture. Chọn thủ tục từ cây schema, mở mã nguồn và đặt breakpoint. Một phiên gỡ lỗi riêng cung cấp trạng thái dừng, vị trí, bước tiếp theo và biến ở frame hiện tại. Dùng phím tắt hiện trong bảng lệnh để tiếp tục, bước qua và dừng phiên.

## Dữ liệu và quyền

Nguồn gồm catalogue của profile, mã thủ tục người dùng có quyền xem và trạng thái do adapter debugger trả về. Quản trị viên cài adapter được hỗ trợ, cấp quyền tối thiểu và cấu hình riêng môi trường thử nghiệm. Chỉ cho phép gỡ lỗi thủ tục do người dùng chọn trong phiên họ khởi tạo. Giá trị biến nằm trong bộ nhớ phiên và được dọn khi dừng, mất kết nối hoặc đóng tab. Hiển thị lời gọi dự kiến trước khi bắt đầu vì thủ tục chạy trong phiên có quyền của profile.

## Ma trận kiểm thử đề xuất

| Engine hoặc nền tảng | Kiểm thử |
| --- | --- |
| PostgreSQL 16, 17 và 18 | Kiểm chứng adapter theo từng phiên bản, breakpoint, bước qua, biến cục bộ, hủy, đóng session và lỗi quyền |
| MySQL 8.4 và SQLite | Ẩn lệnh gỡ lỗi khi chưa có adapter tương ứng |
| Windows, macOS và Ubuntu | Mở từ cây schema bằng bàn phím, điều khiển phiên và đưa focus về editor khi đóng |

Chốt adapter khi có ca gỡ lỗi thực tế lặp lại được và môi trường PostgreSQL thử nghiệm được cấp quyền. [PostgreSQL PL/pgSQL debugger](https://github.com/EnterpriseDB/pldebugger)
