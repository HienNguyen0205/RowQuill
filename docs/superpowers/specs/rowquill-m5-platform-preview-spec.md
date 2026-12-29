# M5 · Bản desktop đa nền tảng

Windows x64 tiếp tục dùng MSI và Windows Credential Manager. CI có thêm ma trận ứng viên cho macOS với gói app và Linux x64 với gói deb. Phân phối macOS dùng kho Keychain của người dùng. Bản Linux giữ thông tin xác thực trong bộ nhớ của phiên ứng dụng và hiển thị chính sách này trong trình sửa kết nối.

| Nền tảng | Build | Kiểm thử tự động |
| --- | --- | --- |
| Windows x64 | MSI | Clippy, Rust, Playwright và đóng gói |
| macOS 15 Apple silicon và Intel | app cho từng kiến trúc, đóng tar.gz giữ quyền thực thi | Rust với SQLite và Git tạm, Playwright, Keychain tạm, mở app đã giải nén và thao tác trong WKWebView bằng XCTest |
| Ubuntu 24.04 x64 | deb | Rust với SQLite và Git tạm, Playwright, cài gói deb và thao tác trong WebKitGTK |

Trên macOS, các lệnh chung dùng `Cmd` và hiển thị đúng trong thanh công cụ, bảng lệnh, trang trợ giúp và trang cài đặt phím. Lịch sử dùng `Cmd+Shift+H`, debugger dùng `Cmd+Shift+D` và gợi ý SQL dùng `Cmd+I`. Các phím `F6` và `Shift+F6` vẫn chuyển vùng làm việc. Ubuntu dùng `Ctrl` cho các lệnh tương ứng. [Phím tắt macOS](https://support.apple.com/en-us/102650)

CI tạo gói bằng thiết lập mặc định của từng nền tảng. Bài smoke test mở bản đã cài với workspace tạm, kiểm tra phím tạo console và ẩn cây kết nối, rồi mở lại ứng dụng để xác nhận phục hồi workspace. Job macOS kiểm tra riêng việc tạo, đọc, cập nhật và xóa một mục mật khẩu trong Keychain tạm. CI đính kèm checksum SHA-256 với gói đã kiểm thử.

PostgreSQL 16–18 và MySQL 8.4 tiếp tục có fixture riêng. Chọn artifact theo kiến trúc của máy Mac. Luồng phát hành thủ công ký Authenticode cho Windows và kiểm chứng Developer ID cùng notarization trên từng bản macOS. [Cấu hình ký và kiểm chứng M5](../../release/m5-signing.md) · [Tauri distribution](https://v2.tauri.app/distribute/)
