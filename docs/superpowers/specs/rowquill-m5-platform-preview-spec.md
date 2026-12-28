# M5 · Bản desktop đa nền tảng

Windows x64 tiếp tục dùng MSI và Windows Credential Manager. CI có thêm ma trận ứng viên cho macOS với gói app và Linux x64 với gói deb. Phân phối macOS dùng kho Keychain của người dùng. Bản Linux giữ thông tin xác thực trong bộ nhớ của phiên ứng dụng và hiển thị chính sách này trong trình sửa kết nối.

| Nền tảng | Build | Kiểm thử tự động |
| --- | --- | --- |
| Windows x64 | MSI | Clippy, Rust, Playwright và đóng gói |
| macOS | app, đóng tar.gz giữ quyền thực thi | Rust với SQLite và Git tạm, Playwright Chromium và đóng gói native |
| Ubuntu 24.04 x64 | deb | Rust với SQLite và Git tạm, Playwright Chromium và đóng gói native |

PostgreSQL 16–18 và MySQL 8.4 tiếp tục có fixture riêng trong CI. Kiểm tra trên runner xác minh build và luồng bàn phím. Việc mở ứng dụng đã cài, quyền Keychain và phím tắt trong WebView native được dùng để đánh giá mức ổn định khi mở rộng. [Tauri prerequisites](https://v2.tauri.app/start/prerequisites/) · [Tauri distribution](https://v2.tauri.app/distribute/) · [keyring platform features](https://docs.rs/crate/keyring/3.6.3/features)
