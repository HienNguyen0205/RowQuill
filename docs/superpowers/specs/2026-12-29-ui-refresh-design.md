# Rowquill: đặc tả làm mới giao diện "Dòng mực"

Trạng thái: hướng A "Dòng mực" và logo "Lông hàng" đã duyệt ngày 2026-12-29; đã triển khai trên nhánh `ui-refresh`. Kết quả xác minh nằm trong [checklist release](../../release/v1-checklist.md). Mốc code nền: `95d651f`. Plan: `docs/superpowers/plans/2026-12-29-ui-refresh.md`.

Nhãn chứng cứ:

- Không có nhãn: đọc trực tiếp từ code, hoặc đã thử trên app chạy với fixture e2e trong Edge.
- **[Inference]**: suy ra, chưa thử trên bản đóng gói.
- **[Unverified]**: chưa kiểm chứng, plan có bước kiểm tra.

## 1. Mục đích

Rowquill cần hiện đại, mượt, đẹp và có nét riêng. Hiện trạng thiếu cả bốn điểm này:

- Logo là icon `Feather` có sẵn của Lucide. `icon.ico` chỉ chứa một ảnh 64 px.
- Chuyển động duy nhất là vòng xoay chờ.
- Thanh trên đã có nhãn chữ Production và chấm màu 7 px. Nút Run, vạch tab và thanh chia kết quả chưa cho biết môi trường.
- Enter trong bảng lệnh chạy lệnh khả dụng đầu tiên mà không cho biết đó là lệnh nào.

Ý tưởng chung là **mực**. Màu mực cho biết bạn đang ở môi trường nào. Chuyển động của mực cho biết truy vấn đang ở trạng thái nào.

## 2. Phạm vi

### Mục tiêu

- Logo riêng, dùng chung cho app và bộ icon cài đặt.
- Bảng màu tách lớp rõ hơn, giữ xanh ngọc `#5ee0ca`.
- Màu môi trường hiện ở nhãn, nút Run, tab đang mở và dòng mực.
- Tám chuyển động ở mục 6, mỗi chuyển động báo một thay đổi trạng thái.
- Thanh trên gọn hơn, bảng lệnh rõ hơn, có trạng thái chờ và trạng thái trống.

### Ngoài phạm vi

- Thanh tiêu đề tự vẽ, hiệu ứng kính mờ, đổi font.
- Hiệu ứng khi gõ SQL, cuộn grid, di chuyển ô, đổi sáng/tối và đóng hộp thoại. Các thao tác này giữ tức thì.
- Thiết kế lại sơ đồ ER, trình debug và các hộp thoại. Chúng chỉ nhận màu và chuyển động mở chung.
- Dịch các chuỗi tiếng Anh cũ chưa có bản dịch.

### Điều phải tránh

- Người dùng phải chờ hiệu ứng mới thao tác được.
- Hiệu ứng chạy lại khi cuộn hoặc khi quay về tab cũ.
- Trạng thái chỉ được báo bằng màu.

## 3. Ràng buộc

- Không thêm dependency.
- Ngưỡng hiệu năng A10 giữ nguyên trên bản release Windows (p95 của 20 lần chạy). Mở app ≤ 2.500 ms, hàng đầu tiên ≤ 300 ms, khung cuộn ≤ 25 ms. Đo riêng thời gian đến khi đọc được toàn bộ phần hàng đầu trong khung nhìn theo mục 9.
- Chữ thường đạt tương phản tối thiểu 4,5:1 ở cả hai nền, tính cả độ mờ, màu nền thực và hiệu ứng khi rê chuột. Phím tắt trên nút Run đang khả dụng dùng màu chữ của nút với độ mờ 100%.
- Khi hệ thống bật giảm chuyển động, mọi animation và transition đều tắt. Trạng thái vẫn đọc được bằng chữ và hình.
- CSP hiện tại giữ nguyên.
- Nút Run và nút hủy giữ vị trí cố định khi đổi trạng thái.
- Chuỗi giao diện mới có bản dịch `vi-VN`.
- Cửa sổ tối thiểu 1024 × 700 vẫn dùng được, cả tiếng Anh lẫn tiếng Việt.

## 4. Phương án đã cân nhắc

| Phương án | Đánh đổi | Kết quả |
| --- | --- | --- |
| **A. Dòng mực** | Giữ thương hiệu, thay đổi ít nhất. Khi đứng yên thì ít khác lạ. | **Người dùng chọn** |
| B. Bản thảo (xanh mực, giấy kẻ dòng) | Cá tính mạnh nhất, nhưng bỏ màu thương hiệu | Loại |
| C. Kính nổi (panel trong mờ) | Mất chỗ cho dữ liệu. [Inference] Tốn GPU hơn | Loại |

Về kỹ thuật chuyển động, tôi chọn CSS cùng Web Animations API có sẵn trong trình duyệt. Thư viện như Motion hay GSAP thêm dung lượng cho những việc CSS đã làm được.

## 5. Nhận diện

### 5.1 Logo "Lông hàng"

Chiếc lông vũ ghép từ bốn hàng của bảng. Đường gân cắt chéo chia hàng thành cột. Nền xanh ngọc `#5ee0ca`, nét `#07211d`, giống nhau ở cả hai nền sáng và tối.

- `src/app/logo.svg` là nguồn duy nhất cho thanh trên và bộ icon.
- Bộ icon tạo bằng `tauri icon`. Đã thử: `icon.ico` mới có đủ 16, 24, 32, 48, 64 và 256 px, và hình còn đọc được ở 16 px.

### 5.2 Màu

| Biến | Tối | Sáng |
| --- | --- | --- |
| `--bg` | `#0b1216` | `#edf3f3` |
| `--panel` | `#111b20` | `#ffffff` |
| `--editor` | `#0e171b` | `#ffffff` |
| `--panel-low` | `#0e171c` | `#f6f9f9` |
| `--hover` | `#19262c` | `#e6efee` |
| `--line` | `#24353d` | `#cbd9da` |
| `--text` | `#e6f0f0` | `#132227` |
| `--muted` | `#9fb3b8` | `#4c6167` |
| `--subtle` | `#8ba0a7` | `#586d73` |
| `--accent` | `#5ee0ca` | `#066a60` |
| `--accent-soft` | `#16373a` | `#d7efeb` |
| `--on-accent` | `#07211d` | `#ffffff` |
| `--warning` | `#f1bd76` | `#8a4a02` |
| `--danger` | `#f8a2a5` | `#aa343e` |
| `--info` (mới) | `#76bfff` | `#0b5fa5` |

Tính trên các màu đặc, tỷ lệ thấp nhất của `text`, `muted`, `subtle`, `accent`, `warning`, `danger`, `info` trên `bg`, `panel`, `editor`, `panel-low`, `hover`, `accent-soft` là 4,68:1 ở nền tối và 4,53:1 ở nền sáng. Cần kiểm tra thêm chữ trên nút theo mục 5.3. Với CSS hiện tại (`kbd` có `opacity: .75`), phím tắt trắng trên nền Production sáng mới chỉ đạt khoảng 4,30:1 sau khi pha màu.

Bo góc của nút và ô nhập là 7 px. Màu từ khóa SQL trong editor không đổi.

### 5.3 Màu mực theo môi trường

`--ink` và `--on-ink` chỉ đổi trong khung workspace. Hộp thoại luôn dùng màu nhấn.

| Môi trường | `--ink` | `--on-ink` tối | `--on-ink` sáng |
| --- | --- | --- | --- |
| Local, hoặc chưa chọn kết nối | `--accent` | `#07211d` | `#ffffff` |
| Development | `--info` | `#04203a` | `#ffffff` |
| Staging | `--warning` | `#2d1a02` | `#ffffff` |
| Production | `--danger` | `#38090c` | `#ffffff` |

Màu mực áp dụng cho nhãn môi trường, nút Run, vạch tab đang mở và dòng mực. Nó theo kết nối của tab đang mở. Nhãn chữ luôn hiện trên thanh trên. Khi chưa chọn kết nối, nhãn giữ màu chữ phụ.

## 6. Chuyển động

Đường cong chung: `cubic-bezier(.2,.8,.2,1)`.

| # | Khi nào | Hiệu ứng | Thời lượng |
| --- | --- | --- | --- |
| 1 | Truy vấn đang chạy hoặc đang hủy | Dòng mực giữa editor và kết quả gợn sóng, trôi liên tục | Chu kỳ 900 ms, bắt đầu sau 120 ms |
| 2 | Có hàng mới trong một tập kết quả (result set) | Vệt mực mảnh chạy dưới tối đa 12 hàng đầu từ trái sang phải. Dữ liệu hiện ngay | 190 ms mỗi hàng, cách nhau 8 ms trong một đợt, tổng ≤ 280 ms |
| 3 | Truy vấn lỗi, hết thời gian hoặc mất kết nối ngoài ý muốn | Dòng mực phẳng lại, màu lỗi, nét đứt | 260 ms |
| 4 | Đổi tab | Vạch dưới tab trượt sang tab mới, nội dung đổi tức thì | 220 ms |
| 5 | Mở bảng lệnh, hộp thoại, menu | Hiện dần và trượt xuống 8 px | 170 ms; menu 110 ms |
| 6 | Mở nhánh trong explorer | Mũi tên xoay, hàng con hiện dần | 180 ms; 140 ms |
| 7 | Lưu ô thành công và tải lại được hàng | Dấu ✓ tĩnh tại ô vừa lưu, kèm vệt sáng nhạt dần khi cho phép chuyển động | 900 ms |
| 8 | Mở app | Logo trên thanh trên tự viết từng hàng, một lần | 540 ms |

Quy tắc đi kèm:

**Dòng mực (1, 3).** Xét tab đang mở, từ trên xuống, lấy dòng khớp đầu tiên. Kết quả truy vấn (`tab.result`) và phiên (`tab.status`) có thể thay đổi độc lập.

| Điều kiện | Hiển thị |
| --- | --- |
| Truy vấn `running` hoặc `cancelling` | Gợn sóng sau 120 ms tính từ lúc bắt đầu chạy. Hủy khi đang chạy không đặt lại thời gian chờ. |
| Kết quả có lỗi, kể cả `cancelled` kèm `error.code === 'timeout'`, hoặc kết quả `failed` / `disconnected` | Nét đứt, màu lỗi, biểu tượng và thông báo lỗi cụ thể. |
| Phiên mất kết nối ngoài ý muốn, kể cả khi truy vấn trước đó đã thành công | Nét đứt, biểu tượng và chữ “Đã ngắt kết nối”. Giữ kết quả cũ để tra cứu. |
| Người dùng hủy thành công, không có lỗi, kể cả khi backend chủ động đóng phiên do hủy | Về nghỉ, hiện “Đã hủy truy vấn”. Nếu phiên đã đóng, giữ cảnh báo mở phiên mới ở lần chạy sau. |
| Còn lại, gồm chưa chạy, chưa có phiên và chạy thành công | Nghỉ, đường phẳng, độ mờ 55%. |

Truy vấn kết thúc trong 120 ms không làm đường gợn sóng. Khi giảm chuyển động, hiện ngay đường gợn tĩnh và chữ cho biết đang chạy hay đang hủy. Explain, Explain Analyze và thao tác transaction giữ chỉ báo riêng, không tự kích hoạt sóng. Nếu công cụ làm mất kết nối, áp dụng quy tắc mất phiên ở trên.

- **Hàng kết quả (2).** Mỗi cặp `(runId, resultIndex)` có hạn mức riêng cho 12 hàng đầu theo thứ tự nhận từ máy chủ. Nếu đợt đầu chỉ có một hàng, đợt kế tiếp còn tối đa 11 hàng. Tập kết quả chưa xem bắt đầu khi mở lần đầu. Chỉ vẽ vệt cho hàng đã dựng khi nhận đợt đó hoặc khi mở tập lần đầu. Bỏ qua hàng ngoài vùng dựng của grid ảo. Cuộn, lọc, sắp xếp, đổi tab, đổi tập kết quả hay quay lại từ Thông báo đều không phát lại. Lần chạy mới có hạn mức mới. Tab dữ liệu không có hiệu ứng này.
- **Tương tác với hàng.** Chữ và ô hiện đầy đủ ngay từ khung hình đầu. Lớp trang trí nằm sát mép dưới hàng, có `pointer-events: none`, không che chữ, không cắt vùng bấm và không dịch chuyển ô. Người dùng có thể chọn ô ở mép phải và dùng phím mũi tên ngay trong lúc vệt chạy.
- **Vạch tab (4).** Chỉ trượt khi WebView hỗ trợ cả `anchor-name`, `left: anchor(--active-tab left)` và `width: anchor-size(--active-tab width)`. Nếu thiếu bất kỳ phần nào, vạch tĩnh hiện ngay ở tab đang mở. [Unverified] WebKitGTK trên Ubuntu 24.04 và WKWebView trên macOS 15.
- **Hộp thoại (5).** Chỉ dùng độ mờ và dịch chuyển, không co giãn, vì sơ đồ ER đo kích thước lúc mở.
- **Explorer (6).** Hàng con chỉ có hiệu ứng khi nhánh có tối đa 50 đối tượng và ô lọc đang trống.
- **Ô đã lưu (7).** Sau khi giao dịch được xác nhận `committed`, thông báo số thao tác đã lưu bằng chữ trong vùng `role="status"` (ví dụ “Đã lưu 1 thay đổi”). Nếu tải lại trang thất bại, giữ xác nhận đã lưu và báo riêng lỗi tải lại. Không đánh dấu dữ liệu cũ. Nếu giao dịch thất bại hoặc chưa rõ kết quả, không báo thành công.
- Sau khi tải lại thành công, chỉ đánh dấu các cột vừa cập nhật của hàng còn trên trang, đối chiếu bằng khóa chính cũ. Bỏ qua thao tác thêm, xóa và cập nhật có sửa cột khóa chính. Dấu ✓ tĩnh hiện 900 ms cả khi giảm chuyển động. Chỉ phần loé sáng bị tắt. Thông báo chữ vẫn đọc được sau khi dấu ✓ biến mất.

Đã đo bản thử của dòng mực trên app khi truy vấn chạy: 0 lần layout và 48 ms tác vụ luồng chính trong 3 giây.

Hai điểm khác với bản nháp đã duyệt:

- Bỏ "bảng cũ mờ đi khi chạy lại", vì app xóa kết quả cũ ngay khi bắt đầu lần chạy mới. Biểu tượng chờ hiện tại được giữ.
- Logo tự viết ở thanh trên thay vì ở màn hình tải workspace. Hiệu ứng nhờ vậy không phụ thuộc thời gian tải và không chặn thao tác.

## 7. Cách dùng

### 7.1 Thanh trên

Cao 46 px, từ trái sang: logo và tên, ô tìm lệnh, nhãn môi trường, **Công cụ**, Lịch sử, Ẩn/hiện explorer, **Cài đặt**. Bỏ nhãn "SQL workspace".

- **Công cụ:** Git workspace, phiên và khóa, truy vấn chéo nguồn, công cụ schema, so sánh schema.
- **Cài đặt:** ngôn ngữ, sáng/tối, phím tắt, trợ giúp.

Bốn menu thả xuống (Công cụ, Cài đặt, SQL tools, điều khiển transaction) có cùng hành vi. Menu đóng khi chạy lệnh, bấm ra ngoài hoặc nhấn Escape. Focus về nút mở menu, trừ khi bấm ra ngoài hoặc chuyển sang hộp thoại mới. Bộ chọn ngôn ngữ giữ menu mở để người dùng chọn bằng bàn phím. Phím tắt và tên lệnh hiện có giữ nguyên.

### 7.2 Nút hủy truy vấn

Nút có biểu tượng và chữ **Cancel** / **Hủy**. App đã dùng từ này ở "Cancel query" và "Query cancelled", nên nhãn trên nút khớp với tên đọc cho trình đọc màn hình. Khi có truy vấn để hủy, viền và chữ sáng lên.

### 7.3 Bảng lệnh

- Khi focus ở ô tìm, lệnh khả dụng đầu tiên theo thứ tự hiển thị được tô nền, có dấu ↵ và được trình đọc màn hình thông báo khi đích thay đổi. Giữ lệnh này trong vùng nhìn thấy khi lọc. Enter chạy đúng lệnh đó. Khi không có lệnh khả dụng, bỏ cả dấu và thông báo đích, Enter không làm gì.
- Nhóm Cài đặt có lệnh **Change interface language** / **Đổi ngôn ngữ giao diện**. Lệnh mở menu Cài đặt và đưa focus vào bộ chọn ngôn ngữ hiện có. Chỉ đổi ngôn ngữ sau khi người dùng chọn.
- Lệnh chia nhóm theo thứ tự: Truy vấn, Workspace, Soạn SQL, Công cụ, Cài đặt, Đoạn SQL mẫu, Lịch sử. Mỗi nhóm có tiêu đề và một biểu tượng. Nhóm trống bị ẩn.
- "Đầu tiên" tính theo thứ tự đang hiển thị. Cách di chuyển bằng mũi tên và Tab giữ nguyên.

### 7.4 Trạng thái chờ và trạng thái trống

- **Editor đang tải:** ba dòng giả ở đúng vị trí dòng SQL (cách trên 14 px, dòng cao 23 px, lề trái 67 px). Trình đọc màn hình vẫn đọc "Loading SQL editor…".
- **Chưa có kết nối nào:** vùng kết quả hiện "Connect your first database" và ba nút PostgreSQL, MySQL, SQLite. Mỗi nút mở hộp thoại kết nối với engine đã chọn. Editor vẫn dùng được, bản nháp vẫn thấy. Màn này chỉ hiện sau khi danh sách kết nối đã tải xong.

## 8. Tiêu chí chấp nhận

| # | Tiêu chí |
| --- | --- |
| U1 | Icon mới hiện ở thanh tiêu đề, taskbar và Start menu Windows, rõ ở tỉ lệ 100%, 125% và 150%. |
| U2 | Chuyển Production → Local → chưa chọn kết nối, cả bốn vị trí ở mục 5.3 cập nhật đúng. Vạch tab vẫn hiện nếu thiếu một tính năng CSS anchor. |
| U3 | Đúng bảng trạng thái mục 6, gồm mất phiên lúc nghỉ, hủy có đóng phiên, timeout trả về cancelled, chạy lại và chạy công cụ. Không nháy sóng với truy vấn ≤ 120 ms. |
| U4 | Mỗi tập kết quả có tối đa 12 vệt một lần theo mục 6. Thử hai tập, nhiều đợt, cuộn, lọc, sắp xếp, đổi tab và chạy lại. Đọc được chữ, bấm ô bên phải và dùng bàn phím ngay từ khung đầu. |
| U5 | Bật giảm chuyển động trước hoặc trong lúc chạy, mọi animation và transition đều dừng. Trạng thái truy vấn, lệnh Enter và xác nhận lưu vẫn đọc được. |
| U6 | Các chức năng cũ của thanh trên dùng được bằng chuột, bàn phím và bảng lệnh, gồm đổi ngôn ngữ hai chiều. Dấu ↵, thông báo cho trình đọc màn hình và lệnh Enter khớp nhau. |
| U7 | Lưu bảng PostgreSQL có thông báo số thay đổi. Chỉ đúng ô cập nhật còn trên trang sau khi tải lại có ✓, kể cả khi giảm chuyển động. Không đánh dấu sai khi đổi khóa, tải lại lỗi hoặc giao dịch thất bại. |
| U8 | Đạt A10 trên bản release Windows. Báo riêng p95 đến khi hàng đầu đọc được theo mục 9 và kiểm tra thao tác tức thì theo U4. |
| U9 | Toàn bộ kiểm thử đơn vị và e2e đạt. |
| U10 | Chữ thường đạt ≥ 4,5:1 sau khi áp dụng CSS. Đo cả nhãn và phím tắt Run khả dụng ở bốn môi trường, hai theme, trạng thái thường và rê chuột. |

## 9. Rủi ro

| Rủi ro | Xử lý |
| --- | --- |
| Màu Production gần với màu báo lỗi | Lỗi luôn có nét đứt, biểu tượng và chữ. Production luôn có nhãn chữ. |
| Vạch tab không trượt trên macOS hoặc Ubuntu | Có kiểu thay thế; kiểm tra bằng bản CI preview. |
| Mốc `firstRowPaint` chưa chứng minh chữ đã hiện đầy đủ | Giữ A10. Đo thêm `firstRowReadable` từ lúc Rust phát đợt đầu đến khi phần hàng đầu trong khung nhìn đã hiện đủ chữ. Ước lượng bằng cách kiểm tra DOM và chờ thêm một khung hình, đối chiếu bằng kiểm thử U4. Báo mẫu thô và p95 của cả hai mốc trên cùng 20 lần chạy. Pilot cũ 37,9 ms chỉ là mốc tham khảo cho `firstRowPaint`. |
| Bản dịch dài hơn làm vỡ thanh trên ở 1024 px | Kiểm tra bằng e2e ở 1024 × 700 với tiếng Việt. |
| Icon cũ còn trong bộ nhớ đệm của Windows sau khi nâng cấp | [Inference] Có thể cần đăng nhập lại. Không xử lý trong app. |

## 10. Người thực hiện tự quyết

Tên class, cách chia component con, biểu tượng Lucide cho từng nhóm lệnh và câu chữ phụ, miễn khớp với các mục trên.
