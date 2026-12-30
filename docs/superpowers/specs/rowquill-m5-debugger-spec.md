# M5 · Debugger theo engine

Chọn hàm hoặc thủ tục PL/pgSQL trong cây schema rồi mở **Gỡ lỗi PL/pgSQL** từ menu ngữ cảnh hoặc nhấn `Ctrl+Alt+D`. Xem trước câu `CALL` hoặc `SELECT` và nhập đối số theo kiểu của PostgreSQL. Trong bảng mã nguồn, dùng phím mũi tên để di chuyển, `Home` và `End` để về đầu hoặc cuối, và `F9` để bật hoặc tắt breakpoint. `F5` bắt đầu hoặc tiếp tục, `F10` bước qua, `Shift+F5` dừng và `Esc` đóng debugger. Khi dừng tại một dòng, RowQuill đánh dấu dòng và hiển thị biến trong frame hiện tại.

## Dữ liệu và quyền

Cài gói PL/pgSQL debugger tương ứng với phiên bản máy chủ. Thêm `plugin_debugger` vào `shared_preload_libraries` cùng với các thư viện đang dùng, khởi động lại PostgreSQL rồi cài `pldbgapi` 1.1 hoặc 1.2 trong database cần gỡ lỗi. Profile phải đăng nhập bằng role sở hữu routine hoặc superuser. Cấp `USAGE` cho schema của routine và schema extension, cùng `EXECUTE` cho routine và các hàm API debugger cần dùng. [Cài đặt pldebugger](https://github.com/EnterpriseDB/pldebugger)

Rust mở hai kết nối riêng cùng máy chủ, database và role. `pldbg_oid_debug` đặt breakpoint cục bộ cho lời gọi mà RowQuill khởi tạo. RowQuill truyền đối số dạng tham số và thực thi trong giao dịch riêng rồi rollback. Thay đổi sequence hoặc tác động lên hệ thống ngoài PostgreSQL vẫn có thể tồn tại sau rollback. Dùng database thử nghiệm khi routine có tác động như vậy. Giá trị biến chỉ hiện khi phiên tạm dừng.

Nếu mất kết nối đột ngột và máy chủ chưa xác nhận đã kết thúc phiên, RowQuill báo lỗi dọn phiên. Quản trị viên có thể xem các backend có tên ứng dụng bắt đầu bằng `RowQuill debug target` trong công cụ **Phiên và khóa**.

Phạm vi hỗ trợ gồm `SECURITY INVOKER`, kiểu đối số cụ thể, và hàm không trả tập kết quả. PostgreSQL yêu cầu thủ tục chạy được trong một transaction block. Breakpoint có hiệu lực ở dòng có câu lệnh PL/pgSQL thực thi. Phiên bắt đầu tại câu lệnh đầu tiên. Chọn **Tiếp tục** để chạy đến breakpoint kế tiếp. Phiên tự dừng sau năm phút chờ lệnh tại một breakpoint.

## Ma trận kiểm thử

| Engine hoặc nền tảng | Kiểm thử |
| --- | --- |
| PostgreSQL 16, 17 và 18 | Adapter thật, breakpoint, bước qua, biến cục bộ, tiếp tục, dừng, rollback và kiểm tra quyền |
| MySQL 8.4 và SQLite | Lệnh gỡ lỗi chỉ xuất hiện cho routine PostgreSQL |
| Windows, macOS và Ubuntu | Kiểm thử giao diện bằng Playwright, mở từ cây schema, điều khiển bằng bàn phím và đưa focus về editor khi đóng |

CI cài extension trong một database fixture và chạy bài kiểm thử Rust cho từng phiên bản PostgreSQL. Có thể chạy bài kiểm thử trên database thử nghiệm bằng cách đặt `ROWQUILL_DEBUGGER_PG_URL` thành kết nối của role được phép tạo role và schema, rồi chạy `cargo test --locked --no-default-features --manifest-path src-tauri/Cargo.toml --test plpgsql_debugger -- --ignored`.
