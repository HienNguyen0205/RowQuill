# Rowquill · Đặc tả sản phẩm và kỹ thuật

Rowquill là ứng dụng desktop để khám phá cơ sở dữ liệu, viết và chạy SQL, kiểm tra kết quả, chỉnh sửa dữ liệu và xem lại công việc. Mục tiêu dài hạn là bao phủ các luồng làm việc chính của DataGrip. Rowquill dùng hệ thiết kế riêng, giữ những thao tác quen thuộc như chạy câu SQL bằng `Ctrl+Enter`, điều hướng giữa các tab bằng bàn phím và mở dữ liệu từ cây schema.

[Kế hoạch triển khai](../plans/2026-12-26-rowquill-implementation-plan.md)

## 1. Quyết định nền tảng

- MVP và v1 hỗ trợ Windows 11 x64. Các nền tảng khác nằm sau v1.
- Phiên bản PostgreSQL cam kết hỗ trợ là 16, 17 và 18.
- Rust sở hữu kết nối, session, SQL, metadata, lưu trữ và xuất dữ liệu. Giao diện dùng Tauri 2, React, TypeScript và Monaco.
- App hoạt động local-first. Kết nối đi trực tiếp từ máy người dùng tới máy chủ cơ sở dữ liệu. Không yêu cầu tài khoản Rowquill.
- MVP có giao diện `en-US`. v1 bổ sung `vi-VN`. Chuỗi giao diện dùng khóa bản dịch từ MVP.
- Lịch sử và nội dung khôi phục tab lưu cục bộ. Người dùng có thể tắt lưu lịch sử theo connection. Mật khẩu lưu trong Windows Credential Manager khi người dùng bật ghi nhớ.

Tauri cung cấp WebView và API gọi Rust từ giao diện. Monaco cung cấp nền tảng editor. Rowquill chịu trách nhiệm ghép editor với catalog, kết quả truy vấn, session và các thao tác dành riêng cho SQL. [Tauri Architecture](https://v2.tauri.app/concept/architecture/) · [Tauri Channels](https://v2.tauri.app/develop/calling-rust/#channels) · [Monaco Editor](https://github.com/microsoft/monaco-editor)

## 2. Phạm vi và độ tương đồng với DataGrip

| Nhóm công cụ | MVP · PostgreSQL | v1 · PostgreSQL dùng hằng ngày | Sau v1 · mở rộng và nâng chiều sâu |
| --- | --- | --- | --- |
| Kết nối | Tạo, thử, nhóm và mở profile. Xác thực mật khẩu. TLS kiểm tra CA và hostname. | SSH tunnel, timeout tùy chỉnh, màu môi trường, khóa thao tác sửa từ grid theo profile. | MySQL và SQLite trước. Xếp thứ tự SQL Server, MariaDB, Oracle và các nguồn khác theo nhu cầu và khả năng driver. Xác thực doanh nghiệp theo từng driver. |
| Database Explorer | Tải lười database đang kết nối, schema, bảng, view và cột. Tìm đối tượng, làm mới. | PK, FK, index, constraint, sequence, function. Sao chép tên đầy đủ, mở DDL, sinh SQL mẫu, điều hướng quan hệ, làm mới theo schema. | Diagram tương tác, quản lý object bằng UI, schema diff và sinh migration. |
| SQL workspace | Nhiều console và file `.sql`, chạy câu hiện tại hoặc vùng chọn, cancel, lỗi tại dòng, query history, autocomplete tên. | Chạy script có kết quả riêng, formatter, snippets, bookmark, tìm usage trong workspace, completion theo alias và CTE, điều hướng tới object. | Semantic inspection theo dialect, ứng dụng quick fix, refactor có xem trước, tìm usage xuyên schema và debugger theo engine. |
| Grid và chỉnh sửa | Grid ảo hóa, tìm trong dữ liệu đã tải, xem giá trị dài, tùy chọn ẩn cột, sao chép, xuất CSV. | Mở bảng có lọc và sắp xếp trên server, phân trang, thêm/sửa/xóa theo PK, xem diff, commit/rollback, xử lý xung đột. | So sánh dữ liệu, import/export nhiều định dạng, chỉnh theo lô và chỉnh các kiểu nâng cao. |
| Phân tích | Thời gian chạy, số hàng đã hiển thị, mã lỗi của server. | `EXPLAIN` và `EXPLAIN ANALYZE` có cây kế hoạch, chi phí, thời gian thực và số hàng khi server cung cấp. | Lịch sử execution plan, so sánh plan, bảng điều khiển session/lock theo quyền. |
| Năng suất | Command palette, phím tắt chính, tìm object, history, mở lại workspace, theme sáng/tối. | Palette tìm cả history và snippets, thay keymap, mở tab song song, điều hướng kết quả, `vi-VN`. | Scratchpad nâng cao, workspace nhiều nguồn, tích hợp Git trong app và truy vấn xuyên nguồn khi có thiết kế thực thi. |

Mức tương đồng được đo theo từng luồng và từng database. Một tính năng chỉ được công bố cho một engine sau khi các thao tác, kiểu dữ liệu, hành vi lỗi và quyền của engine đó có kiểm thử. DataGrip là mốc tham khảo cho độ sâu của explorer, editor, grid và các công cụ phân tích. [Tổng quan tính năng DataGrip](https://lp.jetbrains.com/datagrip/features-overview/) · [Introspection](https://www.jetbrains.com/help/datagrip/introspection.html) · [Code completion](https://www.jetbrains.com/help/datagrip/auto-completing-code.html) · [Data editor](https://www.jetbrains.com/help/datagrip/data-editor-and-viewer.html)

## 3. Giao diện và trải nghiệm

### Bố cục chính

Rowquill dùng thanh ngữ cảnh cao 46 px, explorer bên trái rộng mặc định 260 px và vùng workspace linh hoạt. Kết quả mở ngay dưới console. Inspector mở theo yêu cầu để xem chi tiết ô, DDL hoặc thông tin truy vấn. Người dùng có thể kéo đổi kích thước, thu gọn từng vùng và đặt lại bố cục bằng command palette. Dưới 1.120 px logic, inspector chuyển sang ngăn trượt và explorer có nút thu gọn. Bố cục gọn phải dùng được ở 1.024 × 700 px logic.

```text
┌─────────────────────────────────────────────────────────────────────────┐
│ Rowquill   ⌕ Tìm lệnh hoặc đối tượng        ● Local / shop     ▾         │
├────────────────────┬────────────────────────────────────────────────────┤
│ Connections      + │ orders.sql     customers     +                     │
│ ⌕ Lọc đối tượng    ├────────────────────────────────────────────────────┤
│ ▾ Local / shop     │ ▶ Run   ■ Stop   ▾ Session   Explain   ⋯           │
│   ▾ public         │                                                    │
│     ▸ tables       │ SELECT id, total FROM sales.orders;                │
│     ▸ views        │                                                    │
│ ▸ Staging          ├────────────────────────────────────┬───────────────┤
│                    │ Results    Messages    Plan        │ Cell details  │
│                    │ id         total                   │ 120.00        │
│                    │ 42         120.00                  │ numeric       │
├────────────────────┴────────────────────────────────────┴───────────────┤
│ Local / shop · Auto-commit                  1 row · 18 ms · PostgreSQL │
└─────────────────────────────────────────────────────────────────────────┘
```

Tên connection và database hiện ở tab đang mở và trên thanh ngữ cảnh. Profile được đánh dấu môi trường bằng chữ kèm biểu tượng và màu. Nút Run và Stop giữ vị trí cố định khi đổi trạng thái. Kết quả lỗi giữ nguyên SQL đang soạn, hiển thị thông báo ngắn, vị trí lỗi nếu server cung cấp và thông tin có thể sao chép. Mỗi kết quả giữ ngữ cảnh của lần chạy đã tạo ra nó, kể cả khi tab đổi connection.

### Hệ thiết kế

Chi tiết nhận diện, màu môi trường và chuyển động nằm trong [đặc tả Dòng mực](2026-12-29-ui-refresh-design.md).

| Thành phần | Quyết định |
| --- | --- |
| Phong cách | Bề mặt phẳng, đường phân cách mảnh, điểm nhấn xanh ngọc và màu theo môi trường. Bố cục và biểu tượng nhất quán giữa explorer, editor và grid. |
| Theme tối | Nền `#0B1216`, bề mặt `#111B20`, chữ chính `#E6F0F0`, điểm nhấn `#5EE0CA`. |
| Theme sáng | Nền `#EDF3F3`, bề mặt `#FFFFFF`, chữ chính `#132227`, điểm nhấn `#066A60`. |
| Chữ | Segoe UI cho chrome ứng dụng. Cascadia Mono hoặc Consolas cho SQL và dữ liệu cố định độ rộng. Mặc định 13 px UI, 14 px editor. Cho phép tăng cỡ chữ. |
| Mật độ | Hàng grid 28 px mặc định, 24 px gọn, 34 px thoáng. Số căn phải. `NULL`, chuỗi rỗng và dữ liệu binary có biểu diễn riêng. |
| Tương phản và focus | Chữ thường đạt tối thiểu 4.5:1. Vòng focus rõ ở cả hai theme. Cảnh báo, lỗi và thay đổi dữ liệu có chữ hoặc biểu tượng kèm màu. |
| Trạng thái | Kết nối trống có nút thêm connection. Trạng thái đang tải giữ kích thước ổn định. Mất kết nối hiển thị hành động thử lại. Grid phân biệt không có hàng, bị lọc hết và dừng do giới hạn. |

Chuẩn đối chiếu tương phản và điều hướng bàn phím. [WCAG 2.2](https://www.w3.org/TR/WCAG22/)

### Bàn phím, khám phá và khả năng tiếp cận

| Thao tác | Phím mặc định | Hành vi |
| --- | --- | --- |
| Chạy câu hiện tại hoặc vùng chọn | `Ctrl+Enter` | Vùng chọn thắng khi có nội dung. Với con trỏ, hiển thị câu sẽ chạy qua vùng tô nhạt. |
| Chạy toàn bộ nội dung | `Ctrl+Shift+Enter` | Bật từ v1. Tên lệnh nêu rõ phạm vi. |
| Dừng lần chạy | `Ctrl+Shift+F2` | Gửi yêu cầu hủy lần chạy của tab đang focus. |
| Command palette | `Ctrl+Shift+P` | Tìm theo tên lệnh, hiển thị phím tắt và lý do lệnh chưa dùng được. |
| Tìm đối tượng database | `Ctrl+P` | Tìm theo connection, schema, tên. `Enter` mở đối tượng, phím mũi tên duyệt kết quả. |
| Gợi ý SQL | `Ctrl+Space` | Kết hợp từ khóa và đối tượng PostgreSQL. v1 bổ sung alias và CTE theo scope. |
| Di chuyển focus | `F6` / `Shift+F6` | Xoay giữa explorer, editor, kết quả và inspector đang mở. `Esc` đóng popup và trả focus. |
| Sao chép grid | `Ctrl+C` | Sao chép vùng được chọn dạng TSV. Có lệnh riêng để sao chép kèm tiêu đề. |

Phím tắt chỉ bắt trong workspace khi đúng ngữ cảnh. Khi trình gõ đang composition, phím tắt chạy SQL tạm ngừng. Grid có nhãn hàng và cột cho trình đọc màn hình, phím mũi tên giữ ô focus khi cuộn ảo. Mục tiêu desktop là dùng trọn luồng chính bằng bàn phím, gồm cả form kết nối, xem lỗi và export. Chạy kiểm thử thủ công với bộ gõ tiếng Việt, Narrator và Windows display scale 125%/150%.

## 4. Hành vi các luồng chính

### F1. Kết nối, session và khôi phục

- Form profile gồm tên, host, port, database, user, mật khẩu, tùy chọn ghi nhớ, TLS và môi trường. `Test connection` trả kết quả trong giới hạn 10 giây mặc định và hiển thị lỗi xác thực, TLS hoặc kết nối bằng thông báo có thể xử lý. TLS mặc định kiểm tra chứng chỉ và hostname. Chế độ không TLS chỉ bật theo lựa chọn tường minh.
- Mỗi console có một session PostgreSQL riêng, mở khi chạy lần đầu. Giữ `SET`, temporary table và transaction trong cùng session. Một lần chạy đang hoạt động trên mỗi session. Hai console có thể chạy đồng thời. Cây metadata dùng kết nối riêng.
- Mất kết nối hiển thị trạng thái session đã đóng. Lần chạy tiếp theo yêu cầu mở lại session khi thích hợp. Rowquill giữ nội dung tab và báo trạng thái giao dịch có thể chưa xác định nếu mất kết nối lúc commit. Không tự chạy lại câu SQL.
- Lần mở tiếp theo phục hồi profile, tab, file path, selection, cỡ vùng và draft. Giao diện đánh dấu tab khôi phục. Khi tắt lưu lịch sử, lần chạy mới của profile đó không được ghi. Có thao tác riêng để xóa lịch sử cũ. Credential lỗi hoặc bị xóa được hỏi lại khi kết nối.

### F2. Khám phá schema

- Cây tải metadata theo cấp, giới hạn truy vấn vào database đang kết nối và các schema đã mở hoặc chọn. Kết quả cache theo connection và schema. Làm mới thay cache của đúng phạm vi. Mỗi yêu cầu có số thế hệ để phản hồi cũ không ghi đè phản hồi mới.
- Click đúp vào bảng/view mở tab dữ liệu đọc thử. Menu ngữ cảnh có sao chép tên đủ schema, mở dữ liệu và làm mới. Tên có chữ hoa, dấu chấm hoặc dấu ngoặc kép được quote theo quy tắc PostgreSQL. Tìm kiếm MVP tra cứu trong snapshot đã tải và báo rõ phạm vi. v1 bổ sung tra cứu trong các schema đã chọn.
- Lỗi quyền ở một nút hiển thị ngay tại nút. Các nút khác vẫn dùng được. v1 hiển thị DDL theo loại object, gắn nhãn DDL dựng lại đối với bảng và mở được liên kết FK. Menu của bảng có lệnh mở bản nháp `SELECT` và `COUNT(*)` dùng tên đủ schema để người dùng xem và chạy khi sẵn sàng.

### F3. Soạn và chạy SQL

- MVP chạy đúng một statement theo vùng chọn hoặc con trỏ. Ranh giới statement tôn trọng chuỗi, quoted identifiers, line comment, nested block comment và dollar-quoted body. Vùng chọn có nhiều statement được hướng dẫn dùng chế độ chạy script khi tính năng khả dụng. File `.sql` được lưu theo thao tác tường minh, draft ghi riêng.
- Console gửi SQL do người dùng chọn lên server và hiển thị thông báo server. SQL hợp lệ ngoài khả năng phân tích ngữ nghĩa vẫn có thể chạy nếu ranh giới statement xác định được. Rowquill quy đổi vị trí lỗi từ server sang vị trí editor, kể cả khi query chạy từ vùng chọn chứa Unicode.
- Trạng thái lần chạy gồm `Running`, `Cancelling`, `Succeeded`, `Failed`, `Cancelled` và `Disconnected`. Cancel được ràng buộc với `runId` và session đang chạy. Trong khi đợi server xác nhận, nút hiện `Cancelling`. Câu hoàn tất bình thường được hiển thị là `Succeeded`. Nếu lệnh cancel đã gửi và chưa xác định được tác động, đóng session cũ trước khi cho chạy câu mới và báo rằng session cần mở lại. [PostgreSQL protocol flow](https://www.postgresql.org/docs/18/protocol-flow.html#PROTOCOL-FLOW-CANCELING-REQUESTS)
- v1 chạy script theo thứ tự trên cùng session, dừng ở lỗi đầu tiên và giữ các kết quả có trước lỗi. Nếu còn transaction lỗi, status hiển thị cần rollback. Cặp nút `Commit`/`Rollback` có trạng thái riêng theo session. Trạng thái chưa xác định được hiển thị rõ khi nguồn kiểm tra không khả dụng. `EXPLAIN` mặc định phân tích kế hoạch. `EXPLAIN ANALYZE` nêu rõ SQL sẽ thực thi và yêu cầu xác nhận. [PostgreSQL EXPLAIN](https://www.postgresql.org/docs/18/sql-explain.html)

### F4. Grid, export và chỉnh sửa

- Truy vấn tự do truyền từng batch và hiển thị hàng ngay khi nhận. Giới hạn mặc định là 10.000 hàng hoặc 32 MiB dữ liệu batch đã serialize qua IPC, tùy ngưỡng đến trước. Vượt ngưỡng hiển thị sẽ dừng gửi hàng, báo ngay rằng truy vấn vẫn đang chạy và có thể hủy, tiếp tục nhận đến trạng thái cuối trong timeout của kết nối và hiện nhãn `Truncated`. Timeout mặc định là 120 giây, cấu hình được cho từng kết nối từ 10 đến 86.400 giây. Hết giờ thì yêu cầu hủy lần chạy. Giới hạn là giới hạn hiển thị, SQL người dùng không bị chèn `LIMIT` và số hàng hiển thị không được trình bày như tổng số hàng.
- Trong MVP, grid lưu dữ liệu kết quả dưới dạng giá trị văn bản từ PostgreSQL hoặc marker `NULL`, theo vị trí cột. Các nhãn cột trùng vẫn độc lập. Số lớn được giữ nguyên chữ số. Bộ lọc và sắp xếp trên kết quả tùy ý áp dụng lên các hàng đã tải và có chỉ báo phạm vi.
- CSV xuất ảnh chụp các hàng đang hiển thị theo thứ tự hiện tại. Hộp thoại ghi rõ số hàng và báo kết quả đã bị giới hạn nếu có. Ghi UTF-8 thông qua file tạm cùng thư mục, thay file đích sau khi ghi thành công. Tùy chọn trung hòa ô bắt đầu như công thức bảng tính bật mặc định. Có thể chọn xuất nguyên văn. Giá trị `NULL` dùng marker có thể cấu hình và xem trước.
- v1 áp dụng lọc và sắp xếp server cho tab duyệt bảng. Phân trang dùng thứ tự ổn định có PK làm tiêu chí cuối, hoặc dùng chế độ chỉ xem có thông báo khi bảng thiếu khóa phù hợp. Các giá trị filter được bind parameter và cột sắp xếp được chọn từ metadata.
- Grid chỉ mở chỉnh sửa cho bảng có PK, gồm PK nhiều cột. Kiểu hỗ trợ ban đầu gồm text, boolean, số nguyên, numeric, ngày giờ và UUID. Hàng trong query tùy ý, view và ô thuộc kiểu ngoài phạm vi được hiển thị chỉ đọc. Khi chưa áp dụng, grid đánh dấu từng ô thay đổi và hiện nút xem diff, bỏ thay đổi hoặc áp dụng.
- Một đợt áp dụng gồm các thao tác insert/update/delete trong cùng transaction riêng cho grid. Update/delete dùng PK gốc và `xmin` gốc làm điều kiện kiểm tra phiên bản ngắn hạn. Nếu một hàng thiếu, bị cập nhật từ session khác hoặc số hàng bị tác động khác một, rollback cả đợt, giữ diff và cho tải lại. Lỗi quyền, constraint và `NULL` không hợp lệ được gắn với hàng tương ứng. Profile có thể khóa sửa từ grid kể cả khi tài khoản database có quyền ghi. Bảo vệ trên server phụ thuộc vào quyền của role database. [PostgreSQL system columns](https://www.postgresql.org/docs/18/ddl-system-columns.html)

## 5. Kiến trúc và hợp đồng dữ liệu

```mermaid
flowchart LR
    UI["React · Monaco · Grid"] -->|"commands / bounded batches"| IPC["Tauri IPC"]
    IPC --> CORE["Rust · profiles · sessions · catalog · edits"]
    CORE --> PG["PostgreSQL adapter"]
    CORE --> LOCAL["SQLite · profiles · drafts · history"]
    CORE --> SEC["Windows Credential Manager"]
    PG --> DB["PostgreSQL server"]
```

| Ranh giới | Hợp đồng |
| --- | --- |
| UI ↔ Rust | `ConnectionId`, `SessionId`, `RunId` là ID chuỗi opaque. `AppError` có `code`, `message`, `details?`, `retryable` và `sqlPosition?`. Command kiểm tra ngữ cảnh tab/session ở Rust. |
| Lần chạy | `QueryEvent` gồm `ResultStarted`, `Rows`, `Message`, `Finished`. Event mang `runId`. Event có dữ liệu result set mang `resultIndex`. `Finished` đúng một lần mỗi run và nêu trạng thái, thời gian, lý do giới hạn nếu có và thông tin lỗi. |
| Luồng hàng | Tối đa 256 hàng mỗi batch. Tối đa hai batch chưa được UI xác nhận trên mỗi run. Run kế tiếp chờ run trước kết thúc và yêu cầu cancel đang gửi được xử lý. Tab đóng hoặc IPC mất kết nối giải phóng tác vụ. |
| Catalog | `ObjectRef` định danh theo connection, database, schema, loại và tên. `TableRef` của grid giữ thêm xác thực cấu trúc PK khi áp dụng sửa. |
| Dữ liệu cục bộ | SQLite dùng migration phiên bản hóa cho profile, UI state, draft và history. Credential dùng khóa `rowquill/<connectionId>`. Log vận hành không chứa credential, connection string đầy đủ hay toàn văn SQL. |
| Driver | `tokio-postgres` xử lý PostgreSQL. Query tự do dùng simple protocol để hiển thị văn bản. Metadata, lọc và các thao tác do app sinh dùng bind parameter cho giá trị. Tách adapter PostgreSQL để có điểm mở rộng sau khi đưa engine thứ hai vào. |

UI dùng component riêng cho explorer, editor, result grid, status và commands. Body editor và từng result panel giữ state theo tab. Action registry là nguồn chung cho nút, menu, phím tắt và command palette. Tauri chỉ cấp quyền cho cửa sổ app và các lệnh cần dùng. Các cơ chế tunnel, xác thực và TLS dùng thư viện hiện có. [tokio-postgres Client](https://docs.rs/tokio-postgres/latest/tokio_postgres/struct.Client.html) · [Tauri Capabilities](https://v2.tauri.app/security/capabilities/) · [Windows Credential Manager](https://learn.microsoft.com/en-us/windows/win32/api/wincred/nf-wincred-credwritew)

## 6. Mức nghiệm thu

| ID | Bài kiểm tra quan sát được | Mốc |
| --- | --- | --- |
| A1 | Trên máy cài Windows 11 x64 mới, cài app, kết nối PostgreSQL qua TLS hợp lệ và mở bảng fixture mà không cần chạy công cụ ngoài app. Profile có CA hoặc hostname sai trả lỗi rõ. | MVP |
| A2 | Mở hai console. Tạo bảng tạm ở A, chạy được ở A và không thấy ở B. Cancel truy vấn chậm ở A không dừng truy vấn B. | MVP |
| A3 | Câu có `;` trong comment, chuỗi hoặc dollar quote chạy đúng. Server báo lỗi ở câu được chọn sau một emoji và caret nhảy đúng vị trí. | MVP |
| A4 | Fixture trả 100.000 hàng. Grid cho xem 10.000 hàng, báo `Truncated`, vẫn cuộn và đổi tab được. Có nhận kết quả trước khi server kết thúc. CSV xuất đúng ảnh chụp và giữ chữ số của `9223372036854775807`. | MVP |
| A5 | Sau khi đóng và mở app, phục hồi bản nháp và bố cục. Không có mật khẩu trong SQLite, history hoặc log. Tắt ghi lịch sử theo profile có hiệu lực ở lần chạy tiếp theo. | MVP |
| A6 | Năm người làm quy trình kết nối, mở bảng, chạy SQL và xuất CSV trên bản đã đóng gói. Ít nhất bốn người hoàn thành trong 5 phút ở lần đầu, với thông tin kết nối được cấp sẵn. Hoàn thành được luồng tương đương chỉ bằng bàn phím. | MVP |
| A7 | Với PK nhiều cột, chỉnh hai hàng và xem diff. Nếu session ngoài sửa một hàng trước khi áp dụng, toàn bộ đợt rollback và cả hai thay đổi vẫn xuất hiện trong diff. | v1 |
| A8 | Chạy script có câu lỗi thứ hai. Giữ kết quả câu đầu, dừng trước câu thứ ba. Gợi ý cột sau alias và CTE đúng scope. `EXPLAIN ANALYZE` yêu cầu xác nhận. | v1 |
| A9 | Với tunnel thử nghiệm, kiểm tra host key hợp lệ, phát hiện host key thay đổi và thu hồi session khi tunnel chết. Locale `vi-VN` tra lệnh tiếng Việt và dùng được khi bật bộ gõ. | v1 |
| A10 | Trên Windows 11, máy thử 4 lõi vật lý, RAM 16 GB, SSD, PostgreSQL ở localhost, chạy 20 lần bản release và báo p95. Mở app đến editor tương tác trong 2,5 giây. Với fixture 100.000 hàng × 12 cột ngắn, thời gian từ phát batch đầu ở Rust đến vẽ hàng đầu tối đa 300 ms và p95 khung hình khi cuộn tối đa 25 ms. | MVP và v1 |

Các giá trị hiệu năng là ngân sách nghiệm thu. Số đo gồm phiên bản app, máy, fixture, cấu hình lần chạy lạnh và kết quả thô. Kiểm thử matrix PostgreSQL 16, 17, 18 cho các luồng kết nối, query, metadata và các tính năng tương ứng với mốc phát hành.
