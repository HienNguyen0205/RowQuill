# Rowquill M5 · Vận hành và nền tảng

Kế hoạch M5 yêu cầu xếp thứ tự các hạng mục theo phản hồi sử dụng. Thứ tự ban đầu dựa trên công việc có thể hoàn thành và kiểm thử với ba engine hiện có. Cập nhật thứ tự khi có ca sử dụng thực tế cho từng hạng mục.

| Ưu tiên | Hạng mục | Phạm vi |
| --- | --- | --- |
| 1 | [Git workspace](rowquill-m5-git-workspace-spec.md) | Trạng thái và diff tệp SQL trong kho cục bộ, mở tệp vào editor |
| 2 | [Phiên và khóa](rowquill-m5-server-activity-spec.md) | Snapshot theo quyền của kết nối PostgreSQL và MySQL, theo dõi phiên chờ và phiên chặn |
| 3 | [Desktop đa nền tảng](rowquill-m5-platform-preview-spec.md) | MSI Windows và ma trận CI cho ứng viên macOS, Linux |
| 4 | Truy vấn xuyên nguồn | Thiết kế thử nghiệm hai bảng sau khi có ca sử dụng |
| 5 | Xác thực doanh nghiệp | Chọn nhà cung cấp và engine sau khi có môi trường thử nghiệm được cấp quyền |
| 6 | Debugger theo engine | Chọn phiên bản máy chủ, extension hoặc API theo ca gỡ lỗi có thể tái hiện |

## Truy vấn xuyên nguồn

Ứng viên đầu tiên đối chiếu hoặc nối hai bảng bằng khóa người dùng chọn, qua hai profile đã lưu. Dữ liệu đọc bằng quyền SELECT của từng profile và xử lý trong Rust với hạn mức hàng và bộ nhớ. Fixture phải kiểm thử PostgreSQL ↔ MySQL và PostgreSQL ↔ SQLite, kiểu khóa khác nhau, NULL, trùng khóa, và lỗi quyền trên một phía. Thiết kế phải thống nhất nghĩa so sánh khóa và phạm vi lưu kết quả trước khi mở rộng thành SQL tổng quát.

## Xác thực doanh nghiệp

Đặc tả theo driver bắt đầu từ một cơ chế đăng nhập được tổ chức sử dụng. Nguồn gồm cấu hình nhà cung cấp danh tính, profile database và kho thông tin xác thực của hệ điều hành. Cần tenant thử nghiệm, người dùng được gán role, máy chủ kiểm tra token và ca kiểm thử thu hồi, hết hạn, lỗi quyền và đăng nhập lại trên từng hệ điều hành mục tiêu.

## Debugger theo engine

Thử nghiệm trên thủ tục fixture với adapter được máy chủ hỗ trợ. DBA thiết lập extension hoặc API và cấp quyền tối thiểu cho phiên gỡ lỗi riêng. Nghiệm thu từng phiên bản engine bằng các ca breakpoint, step, xem biến, hủy và thu hồi session. Với PostgreSQL, kiểm tra tính tương thích của extension trước khi thiết kế IPC. [PostgreSQL PL/pgSQL debugger](https://github.com/EnterpriseDB/pldebugger)
