# Bridge V2 PC (Windows) — Nhóm 4: Cài đặt 3 Cột, Trung tâm Thông báo/Phê duyệt, Dự án & Gói Bàn giao Tổng thể PC

> **Phạm vi tài liệu:** Hoàn tất thiết kế UX/UI **Nhóm 4 cho Bridge V2 Windows Desktop** (`1440×900`, Light Theme 100%, thuần tiếng Việt) và đóng gói **Tài liệu Bàn giao Tổng thể PC (tổng `37` mockup qua 4 Nhóm & Addendum Thông báo PC)**. Giai đoạn hiện tại **chỉ thiết kế — tuyệt đối chưa sửa mã nguồn**. Bản thảo Prompt cho Neon ở Phần 5 chỉ để rà soát và cấp phép trước khi chạy.
> **Liên kết đồng bộ:**
> - **PC Nhóm 1 (Shell & Tương tác):** [bridge_v2_pc_batch1_shell_and_interaction.md]([local-artifact-link])
> - **PC Nhóm 2 (Quy trình DAG & Mở rộng phạm vi DA3):** [bridge_v2_pc_batch2_workflows.md]([local-artifact-link])
> - **PC Nhóm 3 (Đặc vụ & Thành phẩm):** [bridge_v2_pc_batch3_agents_and_artifacts.md]([local-artifact-link])
> - **Hệ thống Thông báo PC Chuyên sâu (`PC-NOTIF-01` → `PC-NOTIF-10`, 11 mockup):** [bridge_v2_pc_notification_addendum.md]([local-artifact-link])
> - **Hệ thống Thông báo Mobile (Addendum đối xứng iOS):** [bridge_v2_mobile_notification_addendum.md]([local-artifact-link])
> - **Gói Bàn giao Mobile:** [bridge_v2_mobile_master_handoff_and_neon_prompt.md]([local-artifact-link])

---

## 1. Giải quyết Điểm nghẽn Audit Nhóm 4 & Thống nhất Hệ thống Thông báo PC ↔ Mobile

| Mã Audit | Vấn đề hiện tại trong mã nguồn PC | Hướng xử lý trong Thiết kế Mới |
| :--- | :--- | :--- |
| **`PC-A03`** | `app.slint:2125-2239` dùng chung một hộp Toast góc dưới phải cho cả phản hồi thao tác ngắn (`Đã sao chép`, `Đã lưu`) lẫn thông báo nghiệp vụ quan trọng (`Có kế hoạch mới`, `Chờ duyệt thêm 1 tệp`), làm tin mới **ghi đè tin cũ** và **tự biến mất sau 6 giây**, trong khi Header thiếu Chuông `🔔` mở Ngăn Thông báo & Phê duyệt. | 1. Đưa trọn vẹn kiến trúc **`N0–N4` & Trung tâm Thông báo** (`NOTIF-01..10`) lên Desktop.<br>2. Tách hẳn **Toast Phản hồi Thao tác** (pill gọn 2 giây, không ghi đè) khỏi **Banner Thông báo Nghiệp vụ (`N2–N4`)** và **Ngăn Trượt `440px` mở từ Chuông `🔔`**.<br>3. Duy trì 2 trục độc lập `Đã đọc / Chưa đọc` và `Đã xử lý / Chưa xử lý` (hiển thị cả trạng thái `✓ Đã xử lý từ iPhone`). |
| **`PC-A08` & `PC-A09`** | Cột 1 của `settings.slint` liệt kê 9 danh mục phẳng rời rạc; cài đặt thông báo chưa chi tiết theo sự kiện và thiếu Giờ yên lặng (`23:00–07:00`) chặn trực tiếp từ bộ phát PC trước khi đẩy `ntfy`; nút đổi dự án trên Header chưa hiển thị khóa an toàn khi Slot đang bận (`Single-Writer`). | 1. Gom đúng **9 danh mục Cài đặt** (giữ nguyên 100% logic cũ) vào **3 cụm trực quan giống Mobile `19`** trong bố cục 3 cột Desktop (`Danh mục | Thẻ cài đặt | Tóm tắt cấu hình hiện tại`).<br>2. Tách rõ cấu hình thông báo `N0–N4` và **Giờ yên lặng** thực thi tại PC.<br>3. Chuẩn hóa Popover Chọn Dự án (khóa khi đang chạy) + `AddProjectDialog` + các trạng thái đặc biệt (`Empty Workflow CTA`, `Mất kết nối CLI`, `Nội dung không còn khả dụng`). |

---

## 2. Thiết kế Chi tiết 6 Màn hình, Ngăn trượt & Trạng thái Đặc biệt (`PC-04A` .. `PC-04F`)

### `PC-04A` — Trang Cài đặt 3 Cột: Gom 9 Danh mục & Ghép đôi iPhone (`Tailscale · QR · PIN 6 số · ntfy`)

![PC-04A Trang Cài đặt 3 Cột và Ghép đôi iPhone QR PIN ntfy]([local-artifact-link])

**Điểm thiết kế chính:**
- **Bố cục 3 cột Desktop ưu việt (`214px | Linh hoạt | 270px`):**
  - **Cột 1:** 9 danh mục cũ được nhóm dưới 3 tiêu đề rõ nghĩa (`KẾT NỐI & CÁ NHÂN`, `ĐIỀU PHỐI & KHÔNG GIAN`, `AN TOÀN, NGÂN SÁCH & NÂNG CAO`) đồng bộ 100% với Mobile `19`.
  - **Cột 2 (Mục 2 — Kết nối CLI & Đồng bộ iPhone):** Hiển thị trạng thái `codex-cli` & `agy-cli`, thẻ **Ghép đôi qua Tailscale** với mã QR sắc nét trên nền trắng tinh, địa chỉ Tailscale `http://100.88.42.10:8787`, **Mã PIN 1 lần 6 chữ số** (`482-915`, đếm ngược hiệu lực `04:38`, lưu token bằng DPAPI và tự khóa `15 phút` nếu nhập sai quá `5 lần`), danh sách thiết bị đang ghép (`iPhone 13 của Việt · Trực tuyến · Thu hồi phiên`), và thẻ **Đẩy màn hình khóa (`ntfy`)** có `📋 Chép`, `↻ Đổi kênh`, `🔔 Gửi thử (< 0,5s)`.
  - **Cột 3:** Bảng **`Cấu hình hiện tại`** cập nhật tức thì giúp người dùng kiểm tra nhanh thông số tổng thể trước khi bấm `✓ Lưu thay đổi` vào SQLite (`schema v9`).

---

### `PC-04B` — Cài đặt Thông báo Chi tiết (`N0–N4`) & Giờ Yên lặng Qua đêm (`23:00 – 07:00`)

![PC-04B Cài đặt Thông báo N0-N4 và Giờ Yên lặng]([local-artifact-link])

**Điểm thiết kế chính (đồng bộ `NOTIF-08` & `NOTIF-09` trên PC):**
- **4 công tắc kênh phát độc lập:** `Thông báo trong ứng dụng PC`, `Âm báo Windows` (chỉ kêu với `N3/N4`), `Banner góc phải màn hình` (tách biệt với Toast phản hồi), và **`Đẩy iPhone qua ntfy`** (tắt thông báo PC không làm tắt push màn hình khóa nếu người dùng muốn theo dõi từ xa, và ngược lại).
- **Phân tầng độ ồn theo nghiệp vụ:**
  - `N3` (Chờ duyệt kế hoạch, quyền ghi, mở rộng phạm vi): Giữ yêu cầu ở mục `Cần xử lý`, phát chuông/push cho tới khi được giải quyết.
  - `N2` (Hoàn tất quy trình, Codex trả lời trực tiếp): Gửi 1 thông báo tiếng Việt dễ hiểu (tránh spam trùng khi Codex vừa trả lời vừa kèm kế hoạch).
  - `N0 / N1` (Tự thử lại, tự chuyển bước): Gắn nhãn cố định **`Im lặng · Chỉ trong app`** — tuyệt đối không bật âm báo hoặc đẩy màn hình khóa.
  - `N4` (Mất CLI, `OUTCOME_UNKNOWN`): Cảnh báo ưu tiên cao.
- **Giờ Yên lặng thực thi tại Bộ phát PC (`23:00 – 07:00`):** Thực thi ngay ở nguồn phát trên Windows (`ntfy.rs` & bộ phát desktop) trước khi đẩy tin ra mạng, kèm công tắc riêng `Cho phép khẩn cấp N4 vượt qua`.

---

### `PC-04C` — Cài đặt Thực thi, Ngân sách `5/5/3/3/2`, Bảo mật VCP & 5 Khóa cứng Bất biến

![PC-04C Cài đặt Ngân sách Thực thi VCP và 5 Khóa cứng]([local-artifact-link])

**Điểm thiết kế chính (Quản trị Hai Tầng — Categories `7, 8, 9`):**
- **Tầng 1 — Tùy chỉnh bền vững trong SQLite:**
  - 5 ô trực quan của **Ngân sách Dùng chung (`5 / 5 / 3 / 3 / 2`)**: Sửa kế hoạch (`0/5`), Sửa thực thi (`1/5`), Tái lập kế hoạch (`0/3`), Thử lại kết nối (`0/3`), Tái đánh giá (`0/2`), kèm ngưỡng bàn giao bằng chứng (`3600 bytes`) và số lỗi liên tiếp trước tái đánh giá (`2 lần`).
  - **Cảnh báo đánh đổi rõ ràng (Vàng hổ phách):** Nhắc người dùng việc nâng trần ngân sách hoặc ngưỡng bàn giao sẽ tốn thêm hạn mức AI `5h/Tuần` và dễ loãng ngữ cảnh.
  - Thao tác bảo dưỡng an toàn: `↺ Đặt lại bộ đếm đã dùng về 0`, `Khôi phục trần 5/5/3/3/2`, **`Dọn tác vụ đã xong/hủy`** (chỉ bật khi hệ thống đang rảnh `Idle`, giữ nguyên 100% phiên 6 Slot, chat và dự án), công tắc **`VCP commit cục bộ`** (mặc định **Tắt**, không bao giờ `git push`), và giới hạn `slot_journal = 2.000 dòng`.
- **Tầng 2 — 5 Khóa cứng An toàn Bất biến (gắn pill đỏ `🔒 Khóa cứng`):**
  1. `Single-Writer = 1 (GOV-G05)` — chỉ 1 lượt ghi thư mục tại một thời điểm.
  2. `Đội hình 5+1 & Ghim Gemini 4 (PAS01–05)` — cấm tự hạ sang Orchestrator ẩn.
  3. `SoD & Blind-First (HG-04)` — slot viết mã không bao giờ được tự kiểm chứng.
  4. `Cô lập NTFS & DA4 Hard Deny` — chặn `.env`, `.git`, `git push/reset` và tệp `AGENTS.md`.
  5. `Chỉ allow_once & OUTCOME_UNKNOWN` — cấm quyền vô hạn và cấm tự chạy lại mù quáng sau sự cố tắt máy.

---

### `PC-04D` — Ngăn Trung tâm Thông báo & Phê duyệt (`440px`) + Phân tách `Banner Nghiệp vụ` với `Toast`

![PC-04D Ngăn Thông báo Phê duyệt và tách Banner với Toast]([local-artifact-link])

**Điểm thiết kế chính (Khắc phục `PC-A03`, đồng bộ `NOTIF-01..06`):**
- **Chuông `🔔` trên Header (`NOTIF-01`):** Kết hợp badge đỏ đếm số tin chưa đọc (`3`) và chấm cam báo hiệu đang có mục `Cần xử lý`. Bấm vào Chuông mở **Ngăn trượt bên phải `440px`** trên mọi màn hình mà không làm mất chỗ đang làm việc.
- **Khu ghim `⚠ CẦN BẠN XỬ LÝ (2) — KHÔNG DUYỆT MÙ`:** Luôn ghim trên đầu ngăn thông báo. Tuyệt đối **không có nút "Duyệt tất cả" hàng loạt** để tránh phê duyệt phạm vi hoặc quyền ghi khi chưa đọc bối cảnh; mỗi thẻ dẫn thẳng về đúng Flowcard (`Xem & Duyệt 1 tệp trên Flowcard →`) hoặc đúng thẻ kế hoạch trong chat (`Mở thẻ Kế hoạch trong Chat Codex →`).
- **2 Trục Trạng thái Độc lập:** Mục đã chạm để đọc (`Đã đọc`) nhưng chưa bấm quyết định vẫn giữ ở `Cần xử lý`; ngược lại, nếu bạn vừa duyệt trên điện thoại khi đang vắng máy, PC hiển thị rõ badge **`✓ Đã xử lý từ iPhone (DA3)`** thay vì hiện nút bấm trùng gây lỗi.
- **Tách rạch ròi 2 cơ chế nổi trên màn hình:**
  1. **Toast Phản hồi Thao tác (thanh pill tối góc trên):** Chỉ dùng cho xác nhận hành động vừa bấm (`✓ Đã sao chép đường dẫn tệp vào bộ nhớ tạm`), tự biến mất sau `2 giây`, **không bao giờ ghi đè** thông báo nghiệp vụ.
  2. **Banner Thông báo Nghiệp vụ góc dưới (`N3`):** Có tiêu đề tiếng Việt, ngữ cảnh bước đang dừng và nút mở đích trực tiếp; lưu bền vững vào lịch sử Chuông `🔔` ngay cả khi đóng banner.

---

### `PC-04E` — Popover Chọn Dự án (`Single-Writer Lock`) & Hộp thoại `Đăng ký dự án cục bộ`

![PC-04E Popover Chọn Dự án và Hộp thoại Đăng ký Dự án]([local-artifact-link])

**Điểm thiết kế chính (đồng bộ `add_project_dialog.slint` & Mobile `21`):**
- **Popover Chọn Dự án duy nhất trên Top Header:** Hiển thị dự án đang mở (`VidiSub · Kho Git · Đang chọn`), ô tìm kiếm nhanh theo tên hoặc đường dẫn, danh sách dự án đã đăng ký và nút `+ Đăng ký dự án mới...`.
- **Khóa đổi Dự án an toàn khi đang chạy (`Single-Writer`):** Nếu một Slot (ví dụ Neon) đang thực thi hoặc ghi tệp, các dự án khác hiển thị khóa `🔒 Đang bận` kèm thanh giải thích vàng *"Tạm khóa đổi dự án khi Neon đang thực thi để bảo vệ Single-Writer"*.
- **Hộp thoại `Đăng ký dự án cục bộ` (`AddProjectDialog`, chiều cao giới hạn `310px`):** Tự động nhận diện `Kho Git` / `Thư mục cục bộ`, kiểm tra đường dẫn NTFS chuẩn hóa và chặn symlink/junction thoát ra ngoài dự án (`GOV-G04`).

---

### `PC-04F` — Bộ lọc/Sắp xếp Chuẩn hóa & 3 Trạng thái Đặc biệt trên Desktop

![PC-04F Bộ lọc Sắp xếp và 3 Trạng thái Đặc biệt PC]([local-artifact-link])

**Điểm thiết kế chính (đồng bộ Mobile `25, 26, 28` & `NOTIF-10B`):**
- **Bộ lọc & Sắp xếp thống nhất PC ↔ Mobile:**
  - Lọc 3 chip: `Tất cả` | `Chưa xong · Ưu tiên` (tất cả trạng thái chưa nghiệm thu giữ màu **Vàng hổ phách**, gồm cả `8/8 · Chờ nghiệm thu cuối`) | `✓ Đã nghiệm thu` (chỉ màu **Xanh lá** khi hoàn tất cổng cuối).
  - Sắp xếp mặc định `Mới nhất (created_at)` từ SQLite để hai thiết bị không nhảy thứ tự chéo nhau.
- **3 Trạng thái Đặc biệt minh bạch:**
  1. **Mất kết nối CLI (`N4`):** Banner đỏ đầu vùng làm việc (`⚠ Mất kết nối agy-cli · Đang tự thử nối lại Lần 1/3`), cập nhật pill trên Header thành `4/6 Slot trực tuyến` màu vàng và cung cấp nút `Mở Chẩn đoán` / `↻ Kết nối lại ngay`.
  2. **Dự án trống chưa có Quy trình (`Empty CTA`):** Không để màn hình trắng trơn; đặt nút hành động duy nhất **`💬 Trao đổi với Codex để lập Kế hoạch đầu tiên →`** dẫn thẳng vào tab `Tương tác -> Codex`.
  3. **Thông báo cũ trỏ vào mục đã dọn (`Safe Fallback`):** Hiển thị thông báo an toàn `Nội dung hoặc kế hoạch này không còn khả dụng` kèm nút quay về danh sách, không bao giờ văng lỗi hay mở nhầm bước.

---

## 3. Bảng Ánh xạ 1:1 Callback & Dữ liệu Slint (Nhóm 4)

| Tệp Slint (`v2/ui/`) | Thành phần trên Thiết kế Mới | Callback / Property hiện có được bảo toàn | Bổ sung / Điều chỉnh tối thiểu khi triển khai |
| :--- | :--- | :--- | :--- |
| `pages/settings.slint` | Cột 1 gom 9 danh mục vào 3 cụm + Mục `2. Kết nối & Di động` (`PC-04A`) | `selected-category-index` (`0..8`), `mobile-ntfy-topic`, `copy-text()`, `rotate-ntfy-topic()`, `test-mobile-push()` | Render tiêu đề nhóm cho chỉ mục `0..1`, `2..5`, `6..8` (giữ nguyên toàn bộ `category-index`); bổ sung khối QR Tailscale, PIN 6 số 5 phút + khóa 5 lần sai và danh sách thiết bị đang ghép `revoke-mobile-device(id)`. |
| `pages/settings.slint` | Mục `1. Thông báo & Giờ yên lặng` (`PC-04B`) | `notify-handoff`, `update-setting(key, val)`, `save-changes()`, `reset-defaults()` | Thêm công tắc chi tiết `notify_windows_sound`, `notify_pc_banner`, `notify_mobile_ntfy`, cùng khung `quiet_hours_enabled`, `quiet_hours_start` (`23:00`), `quiet_hours_end` (`07:00`), `quiet_hours_allow_n4`. |
| `pages/settings.slint` | Mục `7–9. Ngân sách 5/5/3/3/2, VCP & 5 Khóa cứng` (`PC-04C`) | `commit-budget-limit()`, `reset-budgets-used()`, `restore-default-budget-limits()`, `commit-tunable-constant()`, `cleanup-finished-tasks(bool)`, `vcp-local-commit-enabled` | Bổ sung hộp cảnh báo vàng giải thích đánh đổi quota/ngữ cảnh ngay bên dưới 5 ô ngân sách. |
| `components/header.slint` & `app.slint` | Chuông `🔔` (`NOTIF-01`) + Ngăn Thông báo/Phê duyệt `440px` + Tách Banner/Toast (`PC-04D`) | `toast-visible` (`app.slint:2125`), `gov-approve-*` / `open-scope-modal` | 1. Thêm nút Chuông `🔔` (`unread-count`, `action-required-count`) vào `header.slint`.<br>2. Thêm `NotificationDrawer.slint` (`440px`) với `mark-all-read()`, `open-notification-target(id)`.<br>3. Tách `toast-visible` thành `action-toast` (2 giây) + `business-banner` (lưu bền vững). |
| `components/header.slint` & `add_project_dialog.slint` | Popover Chọn Dự án + Khóa bận & Modal Đăng ký Dự án (`PC-04E`) | `select-project(int, string)`, `open-add-project()`, `path-edited(string)`, `browse-folder()`, `confirm-add(string, string)` | Chuyển nút `Dự án: VidiSub ▾` trên Header sang Popover có ô tìm kiếm và kiểm tra `!is-any-slot-busy` trước khi cho phép chuyển dự án. |
| `pages/workflows.slint` | Lọc/Sắp xếp thống nhất & 3 Trạng thái Đặc biệt (`PC-04F`) | Danh sách quy trình từ `dto.rs`, nút `reconnect-slot` | Chuẩn hóa chip lọc (`Tất cả`, `Chưa xong`, `Đã nghiệm thu`), sắp xếp `created_at DESC`, Empty CTA nhảy `Tương tác -> Codex`, và fallback khi `plan_uid`/`task_id` không còn tồn tại. |

---

## 4. Gói Bàn giao Tổng thể Bridge V2 PC (Master Handoff Package)

### 4.1. Danh mục Tổng hợp Toàn bộ `37` Mockup Desktop (`PC-01A` .. `PC-04F` + `PC-NOTIF-01` .. `PC-NOTIF-10`)

| Nhóm | Mã Mockup | Nội dung Chính | Tài liệu Chứa Ảnh |
| :--- | :--- | :--- | :--- |
| **Nhóm 1** (6 ảnh) | `PC-01A` .. `PC-01F` | Shell mới, Kênh Chung không lặp Dự án/Quy trình, Ngăn duyệt Kế hoạch Codex trượt phải, Thẻ tóm tắt hậu phê duyệt, Neon streaming với nút Hủy mượt, Báo cáo Kiểm chứng Carbon Style 3B trong chat. | [PC Nhóm 1]([local-artifact-link]) |
| **Nhóm 2** (8 ảnh) | `PC-02A` .. `PC-02H` | Popover chuyển Quy trình, Canvas DAG ngang 8 bước đang chạy, Bước 4 chặn mở rộng 1 tệp, Bước chặn chờ quyền ghi, Lịch sử Lượt & Báo cáo từng `operation_id`, Modal Duyệt 1 tệp `DA3`, flowcard `Đã lưu phạm vi` + nút `Chạy bước sửa`, Cổng Nghiệm thu 4 bước + `VCP`. | [PC Nhóm 2]([local-artifact-link]) |
| **Nhóm 3** (6 ảnh) | `PC-03A` .. `PC-03F` | Trang Đặc vụ 6 Slot tách `Agent 6` & Điều phối Thích ứng Neon, Phục hồi `OUTCOME_UNKNOWN` & Xóa ngữ cảnh Flexible, Hộp Chọn Phiên Bền vững `SessionPickerDialog`, Thư viện `.bridge/` + Bộ lọc Hiệu lực + Trình đọc Markdown, Trình đọc Báo cáo Style 3B của Carbon, Bảng Hạn mức AI & CLI Runtime. | [PC Nhóm 3]([local-artifact-link]) |
| **Nhóm 4** (6 ảnh) | `PC-04A` .. `PC-04F` | Cài đặt 3 cột gom 3 cụm + Ghép đôi iPhone QR/PIN 6 số/`ntfy`, Cài đặt Thông báo `N0–N4` & Giờ yên lặng `23:00–07:00`, Ngân sách `5/5/3/3/2` & 5 Khóa cứng Bất biến, Ngăn Thông báo/Phê duyệt `440px` + Banner vs Toast, Popover Chọn Dự án & `AddProjectDialog`, Bộ lọc/Sắp xếp & 3 Trạng thái Đặc biệt. | **Tài liệu này** |
| **Thông báo PC** (11 ảnh) | `PC-NOTIF-01` .. `PC-NOTIF-10` | 4 trạng thái Chuông `🔔`, Ngăn Tất cả / Cần xử lý / Chi tiết (`Đã đọc ≠ Đã xử lý`), Overlay Banner không nhảy cuộn chat + 5 biến thể + Hàng đợi, Toast thao tác 2s, Windows 11 Native Toast & Action Center (`Win + N`), Cài đặt 5 cụm & Giờ yên lặng từ gốc PC, Đồng bộ `✓ Đã xử lý từ iPhone` & chống bão `seq_id`. | [Addendum Thông báo PC]([local-artifact-link]) |

---

### 4.2. Bảng Design Tokens Chuẩn hóa cho `v2/ui/theme.slint` (Light Theme 100%)

| Nhóm Token | Tên Đề xuất (`Theme.*`) | Giá trị Màu / Kích thước | Quy tắc Sử dụng Bắt buộc |
| :--- | :--- | :--- | :--- |
| **Nền & Bề mặt** | `bg-canvas` / `bg-surface` / `bg-subtle` | `#F7F8FA` / `#FFFFFF` / `#F8FAFC` | Nền cửa sổ sáng dịu, thẻ trắng sắc nét. Tuyệt đối không tô đặc nền cả thẻ bằng màu xanh/vàng. |
| **Viền & Chữ** | `border-subtle` / `text-primary` / `text-secondary` | `#E5E7EB` / `#111827` / `#64748B` | Giữ viền `1px` thanh mảnh; chữ chính tương phản cao; tên tệp & UUID dùng `Consolas`. |
| **Thương hiệu & Chính** | `accent-blue` / `accent-blue-soft` / `accent-blue-border` | `#2563EB` / `#EFF6FF` / `#BFDBFE` | Chỉ dùng cho nút hành động chính, mục điều hướng đang chọn và liên kết điều hướng. |
| **Miền 1 — Tiến độ (Chưa xong)** | `status-amber` / `status-amber-bg` / `status-amber-border` | `#D97706` / `#FFFBEB` / `#FCD34D` | Dùng cho **mọi trạng thái chưa nghiệm thu cuối** (`Đang chạy`, `Chờ quyền ghi`, `Chờ duyệt thêm tệp`, `8/8 · Chờ nghiệm thu`). |
| **Miền 1 — Hoàn tất cuối (`DA3`)** | `status-green` / `status-green-bg` / `status-green-border` | `#16A34A` / `#DCFCE7` / `#BBF7D0` | Chỉ dùng cho **`✓ Đã nghiệm thu`** ở cuối quy trình (và cho `● Trực tuyến` ở Miền 2, `✓ Hợp lệ` ở Miền 3). |
| **Lỗi & Khóa cứng** | `status-red` / `status-red-bg` / `status-red-border` | `#DC2626` / `#FEE2E2` / `#FECACA` | Dùng cho bước thất bại, mất kết nối CLI, nút thu hồi/hủy và pill `🔒 Khóa cứng`. |
| **Kích thước Shell** | `header-h` / `sidebar-w` / `notif-drawer-w` | `48px` / `188px` / `440px` | Khung mặc định cho cửa sổ `1440×900` (tối thiểu co giãn an toàn `1200×760`). |

---

### 4.3. Sơ đồ Điều hướng & Overlay Toàn ứng dụng PC

```mermaid
flowchart TD
    H["Header Cố định (Dự án · Quy trình · Chuông 🔔 · 6/6 Slot)"] --> PS["Popover Chọn Dự án (Khóa khi bận)"]
    PS --> AP["Hộp thoại Đăng ký Dự án (520x310px)"]
    H --> WS["Popover Chuyển Quy trình"]
    H --> ND["Ngăn Thông báo & Phê duyệt (440px)"]

    SB["Sidebar Trái (188px)"] --> T1["Tương tác (Chung / 6 Slot)"]
    SB --> T2["Quy trình (Canvas DAG Ngang)"]
    SB --> T3["Đặc vụ (6 Slot · Agent 6 Tách riêng)"]
    SB --> T4["Thành phẩm (.bridge/)"]
    SB --> QH["Thẻ Hạn mức AI -> Popover Hạn mức 5h/Tuần"]
    SB --> T5["Cài đặt (3 Cột · 9 Mục / 3 Cụm)"]

    T1 -->|"Bấm Xem Kế hoạch"| PD["Ngăn Duyệt Kế hoạch Codex"]
    T1 -->|"Mở lượt / Mở bước"| T2
    T3 -->|"Chọn phiên"| SP["Modal Chọn Phiên (790x560px)"]
    T3 -->|"Mở hội thoại"| T1
    T4 -->|"Mở Bước trên Canvas"| T2
    T2 -->|"Xem & duyệt 1 tệp"| SM["Modal Mở rộng Phạm vi (DA3)"]
    ND -->|"Mở đúng thẻ kế hoạch"| T1
    ND -->|"Mở đúng bước & Flowcard"| T2
```

---

### 4.4. Ma trận Bảo toàn Chức năng Cũ → Mới (`v2/ui/**/*.slint`)

| Tệp Slint Hiện tại | Chức năng cốt lõi bắt buộc giữ 100% | Nâng cấp giao diện sau thiết kế mới |
| :--- | :--- | :--- |
| `header.slint` | Tên app, Trạng thái CLI, nút Đóng/Mở Bảng thông tin, nút cửa sổ Windows | Đưa `Dự án` và `Quy trình` lên làm 1 bộ chọn duy nhất ở Header; thêm Chuông `🔔` có badge đỏ + chấm cam. |
| `sidebar.slint` | Đổi trang chính, thẻ Hạn mức AI 5h/Tuần, nút Cài đặt | Gỡ danh sách Dự án trùng lặp ở giữa Sidebar; bấm thẻ `Hạn mức AI` mở Popover `PC-03F`. |
| `interaction.slint` | Kênh Chung + 6 kênh Agent, streaming Neon, hủy lượt, tìm kiếm/tải tin cũ không nhảy đáy, Chép, Dịch TV, Flowcard đúng lượt | Gỡ header lọc dự án/quy trình lặp ở trên vùng chat; thu gọn báo cáo Style 3B; mở Kế hoạch bằng Ngăn trượt phải `PC-01C`. |
| `workflows.slint` | Canvas DAG ngang, lịch sử lượt từng `operation_id`, mở rộng phạm vi `DA3` 2 bước riêng, quyền ghi, cổng nghiệm thu, VCP | Gom bộ chọn quy trình lên Header/Popover `PC-02A`; đồng bộ banner dừng, modal duyệt 1 tệp và Flowcard `Chạy bước sửa`. |
| `agents.slint` & `session_picker.slint` | 6 Slot (`PAS01–05` + `Agent 6`), Điều phối Thích ứng không dropdown thủ công, phục hồi `OUTCOME_UNKNOWN`, đối soát khóa ghi, xóa ngữ cảnh `Flexible`, khóa chống gắn trùng phiên | Tách `06 · Agent 6` ở cột trái; bỏ dropdown Dự án thứ 4; nối link sang Ngăn Chuông `🔔`. |
| `artifacts.slint` & `inspector.slint` | Danh sách thành phẩm, tìm kiếm/lọc tác vụ/loại, chế độ Lưới/Danh sách, `.bridge` đồng bộ | Chuẩn hóa 4 nhãn Hiệu lực (`Hợp lệ/Đã thay thế/Không hợp lệ/Chưa rõ`); thêm `Hiệu lực ▾` & `↻ Đồng bộ (.bridge)` lên toolbar; nâng cấp ngăn phải thành Trình đọc Markdown & Style 3B rộng. |
| `settings.slint` & `add_project_dialog.slint` | Đủ 9 danh mục cài đặt, QR/PIN/`ntfy`, ngân sách `5/5/3/3/2`, VCP, `slot_journal`, dọn tác vụ, 5 khóa cứng, hộp thoại dự án `310px` | Gom cột trái thành 3 cụm; bổ sung Giờ yên lặng `23:00–07:00` và ma trận `N0–N4`; giữ nguyên 100% logic & callback lưu SQLite. |

---

### 4.5. Danh sách Kiểm chứng & Đồng bộ Backend Rust / DTO Dùng chung PC ↔ Mobile

Trước khi Neon bắt đầu sửa UI/Backend, cần đối chiếu rõ phần **đã có sẵn** và phần **cần bổ sung/xác minh** trong `v2/src/`:

1. **Đã có sẵn trong mã nguồn hiện tại (`dto.rs`, `mobile_sync/mod.rs`, `ntfy.rs`, `settings.slint`):**
   - Dữ liệu bước, lượt thực thi, `verified_digest_json`, đối chiếu tệp nền và lý do dừng cho Flowcard đã hoàn thiện qua Mục 1–3.
   - Cơ chế ghép đôi Tailscale + mã PIN 6 chữ số + token lưu trữ + `sync-bridge-docs` và toàn bộ 9 danh mục cài đặt SQLite đã hoạt động.
2. **Cần kiểm chứng và bổ sung tối thiểu ở Backend Rust (`main.rs`, `mobile_sync/mod.rs`, `ntfy.rs`, `storage/mod.rs`):**
   - **Kho `NotificationItem` bền vững & đồng bộ 2 trạng thái (`is_read` vs `is_resolved`):** Để `Đã xử lý từ iPhone` / `Đã đọc trên PC` đồng bộ hai chiều qua `/api/v1/sync` & WebSocket thay vì chỉ hiển thị Toast tạm trong RAM (`app.slint:2125`).
   - **Thực thi Giờ Yên lặng (`23:00 – 07:00` + ngoại lệ `N4`) tại nguồn phát PC (`ntfy.rs` & bộ phát âm báo Windows):** Tránh việc phải để iPhone tự lọc sau khi gói push đã gửi lên server `ntfy`.
   - **Đồng bộ trường `created_at` & `completed_tasks` trên DTO Quy trình:** Đảm bảo sắp xếp `Mới nhất` và bộ đếm `Chưa xong / Đã nghiệm thu` khớp 100% giữa Windows và iOS.
   - **Mã QR Payload kèm thông tin ghép đôi trực tiếp:** Render QR SVG/Canvas ngay trên `SettingsPage` thay vì chỉ hiện chữ/mã PIN rời.

---

### 4.6. Checklist Kiểm thử Hồi quy Desktop Bắt buộc

- [ ] **Hiệu năng & Cuộn mượt Kênh Chung (`464+` tin):** Thời gian mở app & mở Kênh Chung không bị đơ; cuộn đọc tin cũ khi Neon đang streaming **tuyệt đối không tự kéo về đáy**; nút `↓ Xuống tin mới` chỉ cuộn xuống khi người dùng bấm.
- [ ] **Phím tắt Desktop & Cửa sổ:** `Enter` gửi tin, `Shift+Enter` xuống dòng, `Esc` đóng Ngăn Chuông / Modal / Popover đúng thứ tự ưu tiên, không đóng nhầm cả app.
- [ ] **Thử trên nhiều độ phân giải (`1200×760`, `1440×900`, `1920×1080` DPI `100%/125%/150%`):** Sidebar không bị bóp mất chữ; Ngăn Thông báo `440px` không che nút đóng cửa sổ; Modal `AddProjectDialog` và `SessionPickerDialog` không cắt chân nút ở màn hình nhỏ.
- [ ] **An toàn Quản trị & Bảo vệ luồng cũ:** `DA0–DA4` hoạt động đúng; `Single-Writer` khóa chuyển Dự án khi đang chạy; `SoD` chặn tự kiểm chứng; Mở rộng phạm vi `DA3` tách riêng `Duyệt lưu phạm vi` và `Chạy bước sửa`; `VCP` không bao giờ `git push`.

---

## 5. Bản thảo Prompt Triển khai PC cho Neon (Slot 3) — Chỉ Tham khảo, Chưa Thực thi

> **Lưu ý:** Đoạn dưới đây là **bản thảo đề xuất** để bạn duyệt và kích hoạt theo từng đợt sau khi chốt thiết kế; hiện tại **không có bất kỳ dòng code nào bị sửa**.

```text
Người nhận: Neon — Slot 3
Loại task: Triển khai Thiết kế UX/UI mới cho Bridge V2 PC (Windows Slint/Rust)
Workspace: [local-path]
Thư mục mã nguồn: [local-path]
Tài liệu chuẩn:
- bridge_v2_pc_batch1_shell_and_interaction.md (PC-01A..01F)
- bridge_v2_pc_batch2_workflows.md (PC-02A..02H)
- bridge_v2_pc_batch3_agents_and_artifacts.md (PC-03A..03F)
- bridge_v2_pc_batch4_settings_notifications_and_handoff.md (PC-04A..04F)
- bridge_v2_pc_notification_addendum.md (PC-NOTIF-01..10)

Thực hiện tuần tự từng đợt nhỏ; sau mỗi đợt dừng lại chạy test/build và giao Carbon (Slot 4) kiểm chứng độc lập trước khi sang đợt kế:

ĐỢT 1 — Shell Thống nhất, Chọn Dự án/Quy trình & Theme Light Tokens:
- Cập nhật theme.slint theo bảng Design Tokens Light Theme (kỷ luật màu 3 miền).
- Cập nhật header.slint và sidebar.slint: đưa bộ chọn Dự án & Quy trình duy nhất lên Header, gỡ dropdown/list dự án trùng lặp ở Sidebar và trang Đặc vụ/Tương tác; thêm Popover Dự án có khóa an toàn khi Slot bận; giữ thẻ Hạn mức AI + Popover PC-03F.

ĐỢT 2 — Tương tác & Quy trình (Nhóm 1 & Nhóm 2):
- Áp dụng Ngăn trượt Duyệt Kế hoạch Codex, rút gọn báo cáo kiểm chứng Style 3B trong chat, giữ cơ chế chống nhảy cuộn khi streaming (464+ tin).
- Hoàn thiện Popover Quy trình, đồng bộ luồng Mở rộng phạm vi DA3 (2 nút tách biệt) và Cổng Nghiệm thu 4 bước trên Canvas ngang.

ĐỢT 3 — Đặc vụ (6 Slot) & Thành phẩm (.bridge/):
- Tách nhóm 06 · Agent 6 ở cột trái agents.slint, giữ nguyên Điều phối Thích ứng (không thêm dropdown chọn model thủ công) và các luồng phục hồi OUTCOME_UNKNOWN / Xóa ngữ cảnh Flexible.
- Đưa bộ lọc Hiệu lực 4 trạng thái + nút Đồng bộ (.bridge) lên toolbar artifacts.slint và mở rộng Trình đọc Markdown/Style 3B ở inspector.slint.

ĐỢT 4 — Hệ thống Thông báo N0–N4 (PC-NOTIF-01..10), Windows Toast, Giờ yên lặng & Cài đặt 3 Cột:
- Bổ sung NotificationItem bền vững trong SQLite (is_read độc lập resolution_state) + Chuông 4 trạng thái trên header.slint + Ngăn notification_drawer.slint 440px (Tất cả / Cần xử lý / Chi tiết), tách action-toast (2s) khỏi business-banner-queue (overlay góc trên phải không nhảy cuộn chat).
- Thêm Windows 11 Native Toast + Tray sync khi thu nhỏ app, chống bão thông báo theo last_acknowledged_banner_seq và đồng bộ "✓ Đã xử lý từ iPhone".
- Thực thi Giờ Yên lặng (23:00–07:00, ngoại lệ N4) tại nguồn phát Windows/ntfy.rs; gom 9 danh mục settings.slint thành 3 cụm và bổ sung QR Tailscale + cảnh báo đánh đổi ngân sách 5/5/3/3/2.

Ràng buộc bắt buộc: Bảo toàn 100% DA0–DA4, SoD, Blind-First, Single-Writer, VCP (cấm git push) và 5 Khóa cứng Bất biến. Chỉ dùng bản sao dữ liệu thử cô lập. Không stage, commit, push hoặc deploy khi chưa được phép.
```
