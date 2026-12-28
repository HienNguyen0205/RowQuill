# Rowquill M5 · Vận hành và nền tảng

Kế hoạch M5 yêu cầu xếp thứ tự các hạng mục theo phản hồi sử dụng. Thứ tự ban đầu dựa trên công việc có thể hoàn thành và kiểm thử với ba engine hiện có. Cập nhật thứ tự khi có ca sử dụng thực tế cho từng hạng mục.

| Ưu tiên | Hạng mục | Phạm vi |
| --- | --- | --- |
| 1 | [Git workspace](rowquill-m5-git-workspace-spec.md) | Trạng thái và diff tệp SQL trong kho cục bộ, mở tệp vào editor |
| 2 | [Phiên và khóa](rowquill-m5-server-activity-spec.md) | Snapshot theo quyền của kết nối PostgreSQL và MySQL, theo dõi phiên chờ và phiên chặn |
| 3 | [Desktop đa nền tảng](rowquill-m5-platform-preview-spec.md) | MSI Windows và ma trận CI cho ứng viên macOS, Linux |
| 4 | [Truy vấn xuyên nguồn](rowquill-m5-cross-source-spec.md) | Nối trong hai bảng qua hai profile, xem trước nguồn và xuất kết quả |
| 5 | [Xác thực doanh nghiệp](rowquill-m5-enterprise-auth-spec.md) | Microsoft Entra ID cho Azure PostgreSQL Flexible Server, kiểm thử giao thức bằng fixture |
| 6 | [Debugger theo engine](rowquill-m5-debugger-spec.md) | PostgreSQL qua pldbgapi, breakpoint cục bộ và biến trong frame hiện tại |
