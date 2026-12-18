# Bridge V2 PC (Windows) — Nhóm 3: Trang Đặc vụ (6 Slot) & Trang Thành phẩm (`.bridge/`)

> **Phạm vi tài liệu:** Đặc tả thiết kế UX/UI hoàn chỉnh cho **Nhóm 3 trên Bridge V2 Windows Desktop** (`1440×900`, Light Theme 100%, thuần tiếng Việt). Đây là giai đoạn **chỉ thiết kế — tuyệt đối chưa sửa mã nguồn** (`.future/codex-agy-bridge/v2` giữ nguyên trạng).
> **Liên kết đồng bộ:**
> - **PC Nhóm 1 (Shell & Tương tác):** [bridge_v2_pc_batch1_shell_and_interaction.md]([local-artifact-link])
> - **PC Nhóm 2 (Quy trình DAG & Mở rộng phạm vi DA3):** [bridge_v2_pc_batch2_workflows.md]([local-artifact-link])
> - **Đối xứng Mobile Nhóm 3:** [bridge_v2_mobile_batch3_agents_artifacts.md]([local-artifact-link])

---

## 1. Tổng quan Cải thiện & Giải quyết Điểm nghẽn Audit PC

Nhóm 3 kế thừa khung Shell PC cố định từ Nhóm 1–2 (`Header 48px` duy nhất 1 bộ chọn Dự án + Quy trình + Chuông `🔔` + `Sidebar 188px` gồm đúng 4 mục điều hướng trên cùng và thẻ `Hạn mức AI` + `Cài đặt` ở đáy), đồng thời xử lý dứt điểm hai cụm lỗi từ kết quả kiểm toán mã nguồn Slint (`agents.slint`, `session_picker.slint`, `artifacts.slint`, `inspector.slint`):

| Mã Audit | Vấn đề hiện tại trong mã nguồn PC | Hướng xử lý trong Thiết kế Mới |
| :--- | :--- | :--- |
| **`PC-A06`** | `agents.slint:570-584` lặp **dropdown chọn Dự án thứ 4** cạnh slot; `06 · Agent 6` chưa được phân tách trực quan khỏi đội hình quy trình `PAS01–05`; hàng chờ phê duyệt quyền ghi nằm sâu trong Tab 1 khiến người dùng dễ bỏ sót khi đang xem trang khác. | 1. Thay dropdown dự án lặp thành **nhãn chỉ đọc** `Dự án đang gắn: VidiSub` đồng bộ theo Top Header.<br>2. Chia cột trái `248px` thành 2 cụm rõ ràng: **`ĐỘI HÌNH QUY TRÌNH (PAS01–05)`** và **`PHỤ TRỢ ĐỘC LẬP (NGOÀI QUY TRÌNH)`** cho `06 · Agent 6`.<br>3. Giữ nguyên cơ chế **Điều phối Thích ứng** (thẻ chỉ đọc Runtime / Model Gemini 4 / Mức suy luận tối ưu — **không** khôi phục dropdown chọn Model/Effort thủ công).<br>4. Phục hồi `OUTCOME_UNKNOWN`, đối soát khóa ghi `Single-Writer` và `Xóa ngữ cảnh Flexible` giữ nguyên tại chỗ, còn hàng chờ phê duyệt quyền ghi được gắn trực tiếp sang **Ngăn Chuông `🔔`** dùng chung toàn app. |
| **`PC-A07`** | `artifacts.slint:337-343, 435-441` ánh xạ `art.validity` theo chuỗi tiếng Anh (`Verified/Completed/Approved` -> xanh, `Pending/Running` -> vàng), dễ rơi về màu xám hoặc lẫn khái niệm hoàn thành tác vụ với hiệu lực tài liệu; thiếu **Bộ lọc Hiệu lực** và nút **`↻ Đồng bộ (.bridge)`** trên thanh công cụ (hiện bị giấu trong Cài đặt mục 4); khung xem trước ở `inspector.slint:1905-1921` rộng `316px` dùng Consolas thô gây ngợp khi đọc kế hoạch hoặc báo cáo kiểm chứng dài. | 1. Chuẩn hóa **miền màu Hiệu lực Tài liệu**: `✓ Hợp lệ` (Xanh lá), `⚠ Đã thay thế` (Vàng), `✕ Không hợp lệ` (Đỏ), `○ Chưa rõ` (Xám).<br>2. Đưa **`Hiệu lực ▾`** và nút **`↻ Đồng bộ (.bridge)`** lên thẳng thanh công cụ `ArtifactsPage`.<br>3. Mở rộng nửa phải thành **Trình đọc Markdown & Báo cáo Style 3B Split-Pane** (`~46%–54%`), có `📋 Chép`, `🌐 Dịch TV`, và nút điều hướng 1 chạm **`Mở Bước / Quy trình →`** (tách bạch kỹ thuật `PASS` khỏi `DA3 Nghiệm thu cuối`). |

---

## 2. Thiết kế Chi tiết 6 Màn hình & Hộp thoại Nhóm 3 (`PC-03A` .. `PC-03F`)

### `PC-03A` — Trang Đặc vụ: Đội hình 6 Slot & Điều phối Thích ứng (`Slot 03 · Neon`)

![PC-03A Trang Đặc vụ Tổng quan 6 Slot và Neon]([local-artifact-link])

**Điểm thiết kế chính:**
- **Phân tầng 6 Slot rõ nghiệp vụ:** Nhóm trên gồm `01 · Codex` (Điều phối & Duyệt kỹ thuật `DA2`), `02 · Hydrogen` (Khảo sát & Phụ trợ), `03 · Neon` (Thực thi chính), `04 · Carbon` (Kiểm chứng `Blind-First` / `SoD`), `05 · Flexible` (Slot linh hoạt). Đường phân cách rõ dẫn xuống nhóm dưới **`PHỤ TRỢ ĐỘC LẬP (NGOÀI QUY TRÌNH)`** dành riêng cho **`06 · Agent 6`** (gắn nhãn `Tự do`).
- **Bảo toàn kiến trúc Điều phối Thích ứng (Zero Manual Model Dropdowns):** Thẻ `Điều phối Thích ứng (Tự động theo Quy trình)` giữ 3 ô thông tin chỉ đọc (Nền tảng `AGY CLI (PAS03)`, Model `Gemini 4 (Cố định & Chống Orchestrator)`, Mức suy luận `Tối ưu theo độ khó bước`), ngăn tuyệt đối việc người dùng tự chọn model yếu hoặc mô hình Orchestrator nội bộ.
- **Loại bỏ dropdown Dự án thừa & Mở hội thoại nhanh:** Nhãn `Dự án đang gắn: VidiSub` thay cho dropdown thứ 4 trước đây. Nút **`Mở hội thoại với Neon →`** góc trên phải chuyển trực tiếp sang tab `Tương tác` đúng kênh `03 · Neon`.
- **Quản trị Phiên làm việc bền vững:** Hiển thị UUID phiên `01a2c6b3-4f19-8a11-b092-617b`, tuổi kết nối (`2 giờ 14 phút`), pill `Đang hoạt động`, cùng 4 thao tác tường minh: **`Chọn phiên...`**, `↻ Kết nối lại`, `Gỡ gắn phiên`, `Ngắt kết nối`.

---

### `PC-03B` — Trang Đặc vụ: Phục hồi `OUTCOME_UNKNOWN`, Đối soát Khóa ghi & Xóa Ngữ cảnh (`Slot 05 · Flexible`)

![PC-03B Phục hồi Flexible và Tab Vai trò Quyền hạn]([local-artifact-link])

**Điểm thiết kế chính:**
- **Phục hồi tất định khi gián đoạn (`OUTCOME_UNKNOWN`):** Khi máy PC tắt đột ngột hoặc mất kết nối giữa chừng, slot bị giữ khóa an toàn ở trạng thái Vàng (`⚠ Cần đối soát`). Thẻ cảnh báo giải thích rõ **Bridge V2 không bao giờ tự chạy lại lệnh cũ mù quáng**, yêu cầu người dùng kiểm tra thư mục thực tế và nhập ghi chú tối thiểu `8 ký tự` (`"Đã kiểm tra git status; thư mục làm việc sạch sẽ"`) rồi bấm **`Đối soát & Mở khóa ghi`** (`gov-reconcile-ownership`) hoặc **`Xác nhận đã đối soát`** (`acknowledge-unknown`).
- **Xóa ngữ cảnh bắt buộc cho Slot Linh hoạt:** Nút **`Xóa ngữ cảnh Slot Linh hoạt`** (`clear-flexible-context`) đặt ngay ở thanh tiêu đề của `Slot 05 · Flexible` giúp làm sạch phiên trước khi đổi nhiệm vụ chéo vai trò.
- **Ngân sách Dùng chung & Quyền ghi đồng bộ:** Giữ 5 pill `Ngân sách dùng chung bền vững (0/5 · 1/5 · 0/3 · 0/3 · 0/2)`, thanh mở rộng `Xem quy tắc an toàn đang áp dụng (GOV-G05, DEC-024, HG-07)` ở trạng thái thu gọn mặc định, và liên kết **`🔔 2 yêu cầu đang chờ tại Trung tâm Thông báo/Phê duyệt →`** nhảy thẳng tới Ngăn Chuông.

> **Lưu ý chuẩn hóa đồ họa cho ảnh `PC-03B`:** Bản minh họa AI sinh ra có hiển thị dư thanh bên trái (`Tổng quan`, `Thông báo & Phê duyệt`, `Nhật ký`, số token `13.6k/20k tokens`) và chuỗi chữ `#EFF6FF` trong ô `Vai trò động theo DAG`. Khi triển khai Slint thật, **bắt buộc dùng đúng khung Sidebar 4 mục của `PC-03A`** (`Tương tác`, `Quy trình`, `Đặc vụ`, `Thành phẩm` + thẻ `Hạn mức AI` chỉ hiện phần trăm 5h/Tuần), không hiển thị mã hex dạng chữ và không bịa số token.

---

### `PC-03C` — Hộp thoại Chọn Phiên Làm việc Bền vững (`SessionPickerDialog`)

![PC-03C Hộp thoại Chọn Phiên Làm việc Bền vững]([local-artifact-link])

**Điểm thiết kế chính (`790×560px`):**
- **Đồng bộ 1:1 với Mobile (`14` & `27`) và `session_picker.slint`:**
  - 3 tab lọc: `★ Yêu thích (2)` | `🕒 Gần đây (5)` | `Tất cả (12)`, kèm ô tìm kiếm theo tiêu đề hoặc UUID và nút `↻ Làm mới`.
  - Hỗ trợ ghim sao `★` nhanh trên từng dòng phiên.
  - **Chống gắn trùng giữa các Slot:** Nếu một phiên đang thuộc `Slot 04 · Carbon`, dòng đó hiển thị badge khóa vàng `🔒 Đang thuộc Slot 04 · Carbon — Không gắn trùng` và không cho phép chiếm quyền đột ngột.
  - **Không bao giờ tự đổi phiên khi bấm chọn dòng:** Thanh chân hộp thoại ghi chú rõ *"Chọn dòng chỉ xem trước. Bấm nút xác nhận bên phải để gắn phiên."* — thao tác chuyển chỉ chạy khi người dùng chủ động bấm **`Gắn phiên & Kết nối`** (`confirm-connect`).

> **Lưu ý chuẩn hóa đồ họa cho ảnh `PC-03C`:** Phần nền làm mờ phía sau modal khi triển khai thật sử dụng nguyên màn hình **`PC-03A` (6 Slot)**, không có cụm nút giả lập ở góc trên phải nền mờ. Hộp thoại modal chính ở giữa đạt chuẩn 100%.

---

### `PC-03D` — Trang Thành phẩm (`.bridge/`): Thư viện Đa Bộ lọc & Trình đọc Markdown Split-Pane

![PC-03D Trang Thành phẩm Thư viện và Trình đọc Markdown]([local-artifact-link])

**Điểm thiết kế chính:**
- **Thanh công cụ hợp nhất (khắc phục `PC-A07`):** Gom đủ 4 công cụ lọc/tìm kiếm (`Tác vụ: TASK-9E785D ▾`, `Loại: Tất cả (6) ▾`, **`Hiệu lực: Tất cả ▾`**, ô tìm kiếm) cùng nút chuyển `☰ Danh sách / ⊞ Lưới`, nút **`↻ Đồng bộ (.bridge)`** (`sync-bridge-docs` đưa từ Settings ra ngoài để dùng nhanh) và `📂 Mở thư mục`.
- **Miền màu Hiệu lực Tài liệu độc lập (không lẫn với màu Hoàn thành công việc):**
  - `✓ Hợp lệ` (Xanh lá): Tài liệu hiện hành khớp với trạng thái quy trình (`PLAN-9E785D-v2.md`, `REPORT-STEP4-CARBON-R1.md`, `IMPL-STEP3-NEON.md`).
  - `⚠ Đã thay thế` (Vàng hổ phách): Bản kế hoạch hoặc báo cáo cũ đã có phiên bản mới thay thế (`PLAN-9E785D-v1.md`).
  - `○ Chưa rõ` (Xám): Hồ sơ lịch sử cũ thiếu mã băm SHA-256 (`LEGACY-SPEC-01.md`).
- **Trình đọc Markdown Split-Pane rộng:** Thay cho khung raw monospace `316px` trước đây, ngăn phải dựng heading, đoạn văn và danh sách đánh số sạch sẽ, giữ kỹ thuật & SHA-256 ở thanh thu gọn cuối trang, kèm các nút `📋 Chép`, `🌐 Dịch TV`, và **`Mở Quy trình TASK-9E785D →`**.

---

### `PC-03E` — Trang Thành phẩm: Trình đọc Báo cáo Kiểm chứng Độc lập của Carbon (Style 3B)

![PC-03E Trình đọc Báo cáo Kiểm chứng Độc lập Style 3B]([local-artifact-link])

**Điểm thiết kế chính:**
- **Tách bạch Kết luận Kiểm chứng Kỹ thuật với Nghiệm thu Cuối (`DA3`):** Khi mở `REPORT-STEP4-CARBON-R1.md`, thẻ đầu báo cáo dùng viền trái Vàng hổ phách (`⚠ Đạt 94/95 ca · Chờ mở rộng 1 tệp kiểm thử`) kèm nhãn rõ **`Chưa phải Nghiệm thu cuối (DA3)`**, tránh hiểu nhầm thành bước đã hoàn tất toàn bộ.
- **Thứ tự đọc Style 3B nhất quán với khung chat (`PC-01F`) & Mobile (`18`):**
  1. **Kết luận & Trạng thái quyết định** ngay đầu báo cáo.
  2. **Ảnh hưởng & Đề nghị sửa có cấu trúc:** Nêu rõ phép đo SSIM/PSNR dùng chung 2 luồng FFmpeg tại `src/main/ipc/renderProjectVideo.test.ts:3433` và tệp đề nghị bổ sung.
  3. **Nguồn thời gian tách biệt:** Ghi rõ hai mốc độc lập `Thực thi bước lúc 14:38:12 (Neon)` và `Có kết quả kiểm chứng lúc 14:42:05 (Carbon)`.
  4. **Chi tiết kỹ thuật thu gọn:** Log chạy test và SHA-256 đặt trong khối `▸ Xem bằng chứng tệp, log chạy kiểm thử & SHA-256 (Đã thu gọn)`.
- **Điều hướng liền mạch:** Nút **`Mở Bước 4 trên Canvas →`** đưa người dùng sang đúng node Bước 4 trong tab `Quy trình` (Nhóm 2) để bấm `Xem và duyệt 1 tệp`.

---

### `PC-03F` — Bảng Chi tiết Hạn mức AI (`5h / Tuần`) & Sức khỏe CLI Runtime

![PC-03F Bảng Chi tiết Hạn mức AI và Sức khỏe CLI Runtime]([local-artifact-link])

**Điểm thiết kế chính:**
- **Kích hoạt từ thẻ `Hạn mức AI` dưới đáy Sidebar:** Giữ Sidebar gọn gàng ở trạng thái bình thường, chỉ khi bấm vào thẻ mới mở bảng chi tiết nổi (`590px`) ngay cạnh góc dưới trái.
- **Trung thực tuyệt đối với dữ liệu CLI:**
  - `Codex Pro · Điều phối & Kỹ thuật (Slot 01)`: Cửa sổ `5 giờ` còn `78%` (`Đặt lại sau 2 giờ 18 phút`), cửa sổ `Tuần` còn `64%`.
  - `AGY Ultra · Gemini 4 (Slot 02–06)`: Cửa sổ `5 giờ` còn `22%` — tự chuyển sang thanh tiến độ Vàng hổ phách và pill cảnh báo **`⚠ Sắp chạm ngưỡng 5h`**.
  - Kiểm tra sức khỏe tiến trình cục bộ (`codex-cli v0.18.2 · 110ms`, `agy-cli v2.4.0 · 145ms`) + nút **`↻ Làm mới hạn mức`**. Không tự bịa số token ước tính nếu provider không trả về.

---

## 3. Bảng Ánh xạ 1:1 Callback & Dữ liệu Slint (Nhóm 3)

Bảng này ràng buộc thiết kế mới vào đúng các thành phần có sẵn trong mã nguồn PC để kỹ sư triển khai giữ 100% logic an toàn hiện hành:

| Tệp Slint (`v2/ui/`) | Thành phần trên Thiết kế Mới | Callback / Property hiện có được bảo toàn | Bổ sung / Điều chỉnh tối thiểu khi triển khai |
| :--- | :--- | :--- | :--- |
| `pages/agents.slint` | Cột trái 6 Slot chia cụm `PAS01–05` & `06 · Agent 6` | `select-agent(int)`, `agents` (`Slot 0..5`) | Tách render phần tử thứ 6 (`index == 5`) dưới header phụ `Phụ trợ độc lập (Ngoài quy trình)`. |
| `pages/agents.slint` | Nhãn chỉ đọc `Dự án đang gắn` & nút `Mở hội thoại →` | Thay cho dropdown ở `agents.slint:570-584` (`project-options` / `select-project`) | Đổi `SelectDropdown` ở header Agent thành nhãn chỉ đọc trỏ tới Top Header + thêm callback `open-agent-chat(int)`. |
| `pages/agents.slint` | Khối Điều phối Thích ứng & Quản lý Phiên | `open-session-picker(int)`, `reconnect-slot(int)`, `disconnect-slot(int)`, `unbind-slot(int)` | Giữ nguyên 3 thẻ chỉ đọc Runtime / Model / Effort (không thêm dropdown thủ công). |
| `pages/agents.slint` | Thẻ Phục hồi `OUTCOME_UNKNOWN`, Xóa ngữ cảnh & Ngân sách | `acknowledge-unknown(int)`, `gov-reconcile-ownership(int, string)`, `clear-flexible-context()`, `shared-budgets`, `gov-applicable-rules` | Thêm nút link `🔔 Yêu cầu đang chờ →` mở Ngăn Thông báo/Phê duyệt lọc theo slot; vẫn giữ fallback danh sách `gov-approvals` nếu cần. |
| `components/session_picker.slint` | Modal `Chọn phiên làm việc bền vững` (`PC-03C`) | `active-tab` (0/1/2), `search-query`, `toggle-favorite`, `refresh-sessions`, `confirm-connect` | Đồng bộ badge `🔒 Đang thuộc Slot X — Không gắn trùng` theo đúng property khóa slot hiện có. |
| `pages/artifacts.slint` & `components/inspector.slint` | Thanh công cụ Thành phẩm + Bộ lọc Hiệu lực + Nút `.bridge` + Split-Pane Markdown (`PC-03D`, `PC-03E`) | `selected-task-id`, `selected-type`, `search-query`, `view-mode`, `sync-bridge-docs()` (đã có ở `settings.slint:207`), `open-bridge-docs-folder()` | 1. Chuẩn hóa ánh xạ `art.validity` sang 4 nhãn/màu tiếng Việt (`Hợp lệ`, `Đã thay thế`, `Không hợp lệ`, `Chưa rõ`).<br>2. Đưa `sync-bridge-docs()` lên toolbar `ArtifactsPage` + thêm `selected-validity-filter`.<br>3. Nâng cấp `inspector.slint:1780-1925` cho mode Thành phẩm thành trình đọc cấu trúc có `copy-text`, `translate-artifact`, và `navigate-to-workflow-step(task_id, step_id)`. |
| `components/sidebar.slint` & `app.slint` | Popover `Hạn mức AI & CLI Runtime` (`PC-03F`) | Dữ liệu hạn mức 5h/Tuần của `Codex Pro` / `AGY Ultra` & `refresh-quotas()` | Cho phép bấm vào thẻ `Hạn mức AI` dưới đáy Sidebar để mở bảng chi tiết + độ trễ `codex-cli` / `agy-cli`. |
