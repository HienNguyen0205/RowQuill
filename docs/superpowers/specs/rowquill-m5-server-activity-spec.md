# M5 · Phiên và khóa

Mở **Phiên và khóa** từ menu vận hành, bảng lệnh hoặc Ctrl+Alt+A. Chọn một profile PostgreSQL hoặc MySQL đã lưu. Panel hiển thị tối đa 200 phiên trong database mà tài khoản thấy được. Có bộ lọc theo ID, người dùng, trạng thái và sự kiện chờ. Chọn **Chỉ phiên chờ khóa** để tập trung vào phiên đang đợi. Đi từ phiên đang chờ đến phiên chặn ngay trong panel, rồi nhấn F5 khi cần snapshot mới.

| Engine | Nguồn | Quyền và phạm vi |
| --- | --- | --- |
| PostgreSQL 16–18 | pg_stat_activity và pg_blocking_pids | Database hiện tại, backend client. Chi tiết phụ thuộc role của kết nối. Phiên chặn ngoài snapshot hiển thị bằng PID. |
| MySQL 8.4 | PROCESSLIST, performance_schema.data_lock_waits và performance_schema.threads | Các phiên thấy được theo quyền của tài khoản và database đang chọn. Cạnh khóa InnoDB cần quyền đọc hai bảng Performance Schema. Panel ghi rõ khi chỉ có dữ liệu hoạt động. |
| SQLite 3 | Vòng đời session cục bộ của console | Theo dõi qua trạng thái console. |

Rust đọc snapshot qua một kết nối chẩn đoán riêng sử dụng hồ sơ TLS và SSH của profile. Dữ liệu hiển thị gồm định danh phiên, trạng thái, độ tuổi, loại chờ và định danh phiên chặn có thể quan sát. Snapshot chỉ tồn tại trong panel. Các thao tác ngoài panel vẫn sử dụng lệnh hủy truy vấn của console. [PostgreSQL activity view](https://www.postgresql.org/docs/18/monitoring-stats.html) · [PostgreSQL blocking PIDs](https://www.postgresql.org/docs/18/functions-info.html) · [MySQL process list permissions](https://dev.mysql.com/doc/refman/8.4/en/processlist-access.html) · [MySQL InnoDB lock waits](https://dev.mysql.com/doc/refman/8.4/en/performance-schema-data-lock-waits-table.html)

Fixture PostgreSQL tái hiện advisory lock bằng hai session trong cùng database. Fixture MySQL kiểm tra hoạt động với tài khoản thông thường và cạnh chờ row lock khi cấp hai quyền đọc Performance Schema. Playwright kiểm tra lọc phiên, đi đến phiên chặn và tải lại.
