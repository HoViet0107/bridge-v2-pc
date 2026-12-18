# Bridge V2 PC (Windows) — Bổ sung Thiết kế UX/UI Hệ thống Thông báo (`PC-NOTIF-01` → `PC-NOTIF-10`)

> **Phạm vi tài liệu:** Tài liệu thiết kế chuyên sâu (`Design-Only`) cho toàn bộ hệ thống **Thông báo trên Bridge V2 Windows Desktop**, đối xứng 1:1 với bản Mobile ([bridge_v2_mobile_notification_addendum.md]([local-artifact-link])). Kế thừa trọn vẹn Design System (`1440×900`, Light Theme 100%, thuần tiếng Việt), kịch bản **`VidiSub · TASK-9E785D (Tích hợp GPU Export, 8 bước)`** và các quy tắc an toàn (`DA0–DA4`, `SoD`, `Blind-First`, `Single-Writer`, `VCP`). **Chưa sửa mã nguồn, backend hay SQLite.**

---

## 1. Kiến trúc Phân loại Thông báo (`N0`–`N4`) & Hai Trục Độc lập trên PC

### 1.1 Bảng phân loại 5 cấp độ & Chính sách phát trên Windows PC + Push sang iPhone

| Cấp | Tên | Nguồn phát sinh tiêu biểu | Kênh mặc định trên PC & Đồng bộ |
| :--- | :--- | :--- | :--- |
| **`N0`** | **Hoạt động nội bộ** | Agent trao đổi nội bộ, bắt đầu lượt chạy, tự thử lại / tự chuyển bước, VCP commit cục bộ, mất kết nối CLI ngắn hạn | **Im lặng tuyệt đối**, chỉ cập nhật trạng thái UI (không chuông, không banner, không Windows Toast, không `ntfy`). |
| **`N1`** | **Thông tin** | Hoàn tất từng bước nhỏ / kiểm chứng đạt bước (nếu người dùng bật), đã xử lý xong từ thiết bị khác | Lưu im lặng trong **Trung tâm Thông báo (`🔔`)**. |
| **`N2`** | **Kết quả quan trọng** | Codex hoặc Agent trả lời trực tiếp người dùng, **Quy trình hoàn thành kiểm chứng** | **In-App Banner** + **Windows Toast khi thu nhỏ** + **Push `ntfy`** (tắt được độc lập ở `PC-NOTIF-08`). |
| **`N3`** | **Cần quyết định** | Kế hoạch mới sẵn sàng duyệt, chờ cấp quyền ghi (`allow_once`), **chờ duyệt mở rộng phạm vi (DA3)**, chờ nghiệm thu cuối, **Quy trình bị chặn** | **In-App Banner ghim** + **Windows Action Center** + **Push `ntfy`** + **Ghim cố định tại `Cần xử lý` tới khi hoàn tất**. |
| **`N4`** | **Sự cố nghiêm trọng** | Chạm trần ngân sách (`5/5/3/3/2`), mất kết nối CLI kéo dài, `OUTCOME_UNKNOWN` cần đối soát khóa ghi | **Banner Đỏ ưu tiên cao** + huy hiệu `!` Đỏ ở Chuông `🔔` + **Cho phép ngoại lệ vượt Giờ Yên lặng**. |

### 1.2 Tách Rạch Ròi Hai Trục Trạng thái & Hai Kênh Nổi Trên Desktop
- **Đã đọc / Chưa đọc** *(chấm xanh `#2563EB`)* **≠ Đã xử lý / Chưa xử lý** *(nhãn Vàng `#D97706` vs Xanh lá `#16A34A` `✓`)*. Bấm `Đọc tất cả`, mở xem chi tiết (`PC-NOTIF-04`), hoặc tắt Banner chỉ chuyển sang **Đã đọc** — **không bao giờ tự phê duyệt hay rút khỏi nhóm `Cần xử lý`**.
- **Tách `In-App Banner` (`PC-NOTIF-05`) khỏi `Toast Feedback` (`PC-NOTIF-06`):** Chấm dứt hoàn toàn cơ chế dùng chung một biến `toast-visible` hiện tại ở [app.slint]([local-artifact-link]) & [main.rs]([local-artifact-link]) khiến tin mới đè tin cũ và thông báo duyệt biến mất sau `6 giây`.

---

## 2. Bộ 11 Mockup & Đặc tả Chi tiết trên PC (`PC-NOTIF-01` → `PC-NOTIF-10`)

### `PC-NOTIF-01` — Biểu tượng Chuông `🔔` Thống nhất trên Header Desktop (4 Trạng thái)

![PC-NOTIF-01 Biểu tượng Chuông trên Header PC và 4 Trạng thái]([local-artifact-link])

- **Vị trí & Phím tắt:** Đặt cố định ở góc phải thanh Header `48px` trên mọi trang (`Tương tác`, `Quy trình`, `Đặc vụ`, `Thành phẩm`, `Cài đặt`). Hỗ trợ phím tắt `Ctrl+Shift+N` để mở nhanh Ngăn Thông báo và `Esc` để đóng.
- **4 Trạng thái trực quan:**
  1. *Không có tin mới:* Chuông xám thanh mảnh, không huy hiệu.
  2. *Có tin `N1/N2` chưa đọc:* Huy hiệu số Xanh dương (`2`).
  3. *Có yêu cầu `N3` đang chờ quyết định:* Huy hiệu số Đỏ + **chấm Vàng hành động** (`3` + chấm Vàng giữ nguyên kể cả sau khi bấm `Đọc tất cả`).
  4. *Có sự cố `N4`:* Huy hiệu `!` Đỏ nổi bật ở góc Chuông.

---

### `PC-NOTIF-02` — Ngăn Trung tâm Thông báo Tập trung (`440px` · Chế độ `Tất cả`)

![PC-NOTIF-02 Ngăn Trung tâm Thông báo Tất cả]([local-artifact-link])

- **Cấu trúc Slide-Over Drawer (`440px` bên phải):** Không đẩy Canvas hay khung Chat sang bên, không làm mất chỗ người dùng đang đọc.
- **Thanh lọc & Minh họa 2 trục độc lập:**
  - Ô tìm kiếm theo tên quy trình/bước + 3 chip `Tất cả (6)` | `Cần xử lý (2)` | `Chưa đọc (3)` + nút **`Đọc tất cả`** + bánh răng `⚙` mở thẳng Cài đặt Thông báo.
  - Thẻ *`Kế hoạch mới sẵn sàng phê duyệt (8 bước)`* minh họa chính xác: **đã mất chấm xanh (`Đã đọc`)** nhưng vẫn được ghim trong `CẦN XỬ LÝ` với pill Vàng **`Chờ phê duyệt`**.

---

### `PC-NOTIF-03` — Danh sách Yêu cầu `Cần xử lý` Tập trung

![PC-NOTIF-03 Danh sách Yêu cầu Cần xử lý]([local-artifact-link])

- **Mục đích:** Gom mọi cổng quyết định đang chờ (`Mở rộng phạm vi DA3`, `Duyệt kế hoạch mới`, `Cấp quyền ghi allow_once`, `Nghiệm thu cuối`).
- **Chống duyệt mù trên Desktop:** Tuyệt đối **không có nút "Duyệt tất cả" hàng loạt**. Mỗi thẻ hiển thị đầy đủ tác nhân đề nghị, thời gian đã chờ, badge **`⏸ Hệ thống đang tạm dừng`** và nút điều hướng thẳng tới đúng Flowcard / Modal / Ngăn Kế hoạch có đủ bằng chứng.

---

### `PC-NOTIF-04` — Khung Chi tiết Thông báo (`Bước 4/8 · Tích hợp GPU Export`)

![PC-NOTIF-04 Chi tiết Thông báo Bước 4/8]([local-artifact-link])

- **Luồng đọc trong Ngăn trượt (`← Danh sách`):**
  - Hiển thị đồng thời `Đã đọc` + `● Chưa xử lý (N3)`, Nguồn phát (`Carbon Blind-First`), Dự án, Quy trình và trạng thái `⏸ Tạm dừng chờ duyệt`.
  - Hai khối ngôn ngữ tự nhiên **`NGUYÊN NHÂN`** và **`TÁC ĐỘNG & VIỆC CẦN LÀM`** giải thích rõ ngữ cảnh (ẩn SHA-256/log dài ở màn Thành phẩm).
  - **3 nút điều hướng thuần túy:** `Xem yêu cầu phê duyệt 1 tệp →` (mở Modal `DA3`), `Mở đúng Flowcard Bước 4 trên Canvas →`, `Xem báo cáo bằng chứng của Carbon →`.

---

### `PC-NOTIF-05` — In-App Notification Banner (Trong Ngữ cảnh Đọc Chat & 5 Biến thể)

![PC-NOTIF-05A In-App Banner trong Ngữ cảnh Đọc Chat]([local-artifact-link])

![PC-NOTIF-05B Bộ 5 Biến thể Banner và Hàng đợi trên PC]([local-artifact-link])

- **Vị trí an toàn (`PC-NOTIF-05A`):** Banner neo dạng lớp phủ (`overlay`) ở **góc trên phải vùng làm việc dưới Header** (`430px`) — khắc phục vị trí góc dưới phải cũ của `app.slint` vốn dễ che ô soạn chat hoặc nút gửi. Tuyệt đối **không đẩy layout và không làm mất vị trí cuộn chat lịch sử** (`tin 312/464`, nút `↓ Xuống tin mới` giữ nguyên ở đáy).
- **5 Biến thể & Hàng đợi chống ghi đè (`PC-NOTIF-05B`):** Nền trắng `#FFFFFF`, viền màu mảnh bên trái (`N2 Agent Xanh dương`, `N2 Hoàn thành Xanh lá`, `N3 Phê duyệt Vàng`, `N3 Bị chặn Vàng`, `N4 Sự cố Đỏ`). Khi nhiều sự kiện tới liên tiếp sẽ xếp hàng đợi kèm chỉ báo **`+2 thông báo đang chờ trong hàng đợi →`**.

---

### `PC-NOTIF-06` — Toast Feedback Dành riêng cho Phản hồi Thao tác Tức thì

![PC-NOTIF-06 Toast Feedback Phản hồi Thao tác]([local-artifact-link])

- **Vai trò duy nhất:** Viên thuốc nhỏ gọn (`cao 36px`, tự tắt sau `2–3 giây`, không lưu lịch sử Chuông) chỉ dùng cho kết quả thao tác chuột/phím tức thì (`✓ Đã sao chép`, `✓ Đã lưu vào SQLite`, `↗ Đã gửi yêu cầu`, `✕ Không thể mở thư mục — Thử lại`). Không dùng Toast để báo kế hoạch mới hay chặn bước `N3`.

---

### `PC-NOTIF-07` — Thông báo Windows 11 Native Toast & Action Center (`Win + N` · 6 Ca Thực tế)

![PC-NOTIF-07 Windows 11 Native Toast và Action Center]([local-artifact-link])

- **Hoạt động khi thu nhỏ Bridge V2:** Tương tự màn hình khóa iPhone (`NOTIF-07`), khi người dùng làm việc trên IDE/trình duyệt khác, Windows hiển thị thông báo native chuẩn `Bridge V2 · <Dự án>` bằng tiếng Việt tự nhiên cho 6 tình huống thực tế (Codex trả lời, Kế hoạch mới, Mở rộng phạm vi 1 tệp, Chờ quyền ghi, Hoàn tất kiểm chứng, và **Gom nhóm `3 thông báo` theo Quy trình** trong Windows Action Center `Win + N`).
- **Bảo mật & Điều hướng:** Không đưa đường dẫn sâu, token hay mã băm SHA-256 ra màn hình Windows Toast. Nhấp chuột chỉ đưa cửa sổ Bridge V2 lên tiền cảnh và mở đúng đích, không tự duyệt. Khay hệ thống (Tray icon) đồng bộ chấm Vàng với Chuông `🔔`.

---

### `PC-NOTIF-08` — Cài đặt Thông báo Chi tiết 5 Cụm trên PC

![PC-NOTIF-08 Cài đặt Thông báo Chi tiết trên PC]([local-artifact-link])

- **Mở từ `Cài đặt → 1. Tổng quan & Thông báo` hoặc nút `⚙` trong Ngăn Chuông:**
  1. *Từ Agent:* `Codex trả lời trực tiếp`, `Agent khác trả lời trực tiếp`.
  2. *Từ Quy trình:* `Chờ duyệt kế hoạch/quyền/phạm vi`, `Quy trình bị chặn`, `Hoàn thành quy trình`, `Hoàn thành từng bước nhỏ (mặc định tắt)`, `Hoạt động nội bộ N0 (Khóa im lặng)`.
  3. *Hệ thống:* `Mất CLI / Chạm trần ngân sách 5/5/3/3/2 (N4)`.
  4. *Kênh phát độc lập PC vs iPhone:* Tách riêng `Banner trong app PC`, `Windows Native Toast khi thu nhỏ`, `Âm báo Windows`, và `Đẩy màn hình khóa iPhone (ntfy)` + nút **`🔔 Gửi thử PC & iPhone`**.
  5. *Trạng thái & Kỹ thuật thu gọn:* Hiển thị kết quả thử gần nhất (`ntfy · ● Sẵn sàng · Thành công lúc 19:20`), thu gọn mặc định `▸ Cài đặt kỹ thuật nâng cao (Server URL, Private Topic, Xoay kênh)`.

---

### `PC-NOTIF-09` — Giờ Yên lặng Qua đêm (`23:00 – 07:00`) Thực thi tại Bộ phát PC

![PC-NOTIF-09 Giờ Yên lặng thực thi tại Bộ phát PC]([local-artifact-link])

- **Chặn ngay từ gốc trên máy chủ PC (`main.rs` & `ntfy.rs`):** Trước khi phát `MessageBeep`, Windows Native Toast hoặc bắn HTTP `send_ntfy_push` sang iPhone, bộ phát kiểm tra lịch `23:00 – 07:00` (`T2–CN`).
- **Tách riêng ngoại lệ khẩn cấp:** `Sự cố nghiêm trọng (N4)` mặc định **được đánh thức**, trong khi `Chờ phê duyệt (N3)` và `Hoàn thành (N2)` lưu im lặng vào SQLite (vẫn giữ quy trình tạm dừng an toàn, không mất thông báo) để sáng hôm sau duyệt.

---

### `PC-NOTIF-10` — Trạng thái Đặc biệt: Đồng bộ `✓ Đã xử lý từ iPhone`, Chống Bão Thông báo, Trống & Đích Không khả dụng

![PC-NOTIF-10 Các Trạng thái Đặc biệt và Đồng bộ 2 Chiều trên PC]([local-artifact-link])

- **Đồng bộ 2 chiều tức thì:** Khi bạn duyệt quyền ghi hoặc mở rộng phạm vi từ iPhone trong lúc rời bàn, PC tự rút yêu cầu khỏi nhóm `Cần xử lý` và hiển thị nhãn **`✓ Đã xử lý từ iPhone`** / **`✓ Đã lưu từ iPhone`** (nhưng vẫn tuân thủ nguyên tắc 2 bước: lưu phạm vi xong vẫn chờ bạn chủ động bấm `Chạy bước sửa`).
- **Chống bão thông báo (`last_acknowledged_banner_seq`):** Khi mở lại PC hoặc nối lại sau mất mạng, các sự kiện tích tụ chỉ bật **tối đa 1 banner tóm tắt** (*"Đã đồng bộ 4 cập nhật mới — không phát chuông hàng loạt"*).
- **Trạng thái trống & Rơi an toàn:** Hiện `✓ Không có yêu cầu nào Cần xử lý` khi sạch hàng chờ, và thẻ `Nội dung hoặc kế hoạch này không còn khả dụng` khi bấm thông báo cũ đã bị dọn qua `cleanup-finished-tasks`.

---

## 3. Đối chiếu Mã nguồn Hiện tại PC & Phần Cần Bổ sung (Slint / Rust)

| Hạng mục | Hiện trạng thực tế đã đọc trong mã PC | Phần cần bổ sung / nâng cấp khi triển khai |
| :--- | :--- | :--- |
| **1. Lưu trữ bền vững & 2 trục (`PC-NOTIF-02/03/04`)** | `app.slint:191-196` chỉ giữ 1 bản ghi tạm trong UI (`toast-title/body/tone/target-page/target-slot`); `HubState.events` ở [mod.rs]([local-artifact-link]) mới là `VecDeque` trong RAM. | Bổ sung bảng `notifications` trong SQLite (`schema v10`) với `notification_id`, `level (N0..N4)`, `group_key`, `actor_name`, `cause_summary`, `impact_summary`, `is_read`, `resolution_state` (`pending` / `resolved_on_pc` / `resolved_on_mobile` / `unavailable`) dùng chung cho cả PC UI và `/api/v1/notifications`. |
| **2. Tách `Toast` vs `Banner` & Hàng đợi (`PC-NOTIF-05/06`)** | `app.slint:2126-2239` & `main.rs:1113-1126` ghi đè 1 thẻ góc dưới phải và tự tắt sau `6s`. | Tách `action-toast` (pill 2–3s ở góc dưới/trên, không lưu Chuông) và `business-banner-queue` (overlay góc trên phải dưới Header, không nhảy cuộn chat). |
| **3. Âm báo & Windows Native Toast (`PC-NOTIF-07`)** | `main.rs:117, 150, 20502-20508` đã có cổng tắt âm báo `MessageBeep` đúng khi `notifications_enabled == false` (kể cả khi `sound_notifications_enabled == true`). | Bổ sung bridge gửi Windows 11 Toast (`winrt-notification` / `notify-rust`) khi cửa sổ thu nhỏ hoặc mất focus, gắn action mở đích tương tự deep link Mobile và đồng bộ chấm Tray. |
| **4. Giờ Yên lặng & Trạng thái thử Push (`PC-NOTIF-08/09`)** | [ntfy.rs]([local-artifact-link]) và `send_test_mobile_push()` (`mod.rs:1004-1044`) gửi thẳng HTTP chưa kiểm tra khung giờ đêm và `let _ = ...` bỏ qua kết quả thử. | Chặn phát âm báo Windows, Windows Toast và `send_ntfy_push` trong `Quiet Hours (23:00–07:00)` ngay trên PC (trừ `N4` nếu bật ngoại lệ); lưu và trả về `last_push_test_status` / `last_push_test_at`. |
| **5. Chuông `🔔` & Ngăn trượt `440px` (`PC-NOTIF-01..04`)** | `header.slint` chưa có biểu tượng Chuông thông báo & chưa có drawer tập trung. | Thêm Chuông `🔔` với 4 trạng thái vào `header.slint` + tạo `ui/components/notification_drawer.slint` có lọc/tìm kiếm/chi tiết và phím tắt `Ctrl+Shift+N` / `Esc`. |
