# Bridge V2 PC (Windows) — Kiểm toán UX/UI & Thiết kế Nhóm 1 (`PC-01A`..`PC-01F`): Khung Shell & Trang Tương tác

> [!IMPORTANT]
> **Trạng thái tài liệu:** Bản Kiểm toán UX/UI PC & Thiết kế Nhóm 1 (`Design-Only`). Áp dụng cùng bộ Design Tokens, kịch bản **`VidiSub · TASK-9E785D (8 bước)`**, bộ nhận diện **6 Slot thật** (`Agent 6` Phụ trợ độc lập) và **Kỷ luật 3 Miền Màu** của bản Mobile đã phê duyệt, tối ưu cho màn hình rộng Windows `16:9` (`1440×900`). **Không** sửa mã nguồn khi chưa được duyệt.

---

## 1. Kiểm toán UX/UI Bridge V2 PC Hiện tại (Đối chiếu Mã Slint & Ảnh Thực tế)

Qua đối chiếu trực tiếp mã Slint trong `.future/codex-agy-bridge/v2/ui/` và ảnh chụp app Windows thực tế với chuẩn Mobile đã chốt:

| Mã | Mức | Bằng chứng trong mã nguồn PC hiện tại | Tác động khiến app khó dùng | Giải pháp đồng bộ với Mobile |
|---|---|---|---|---|
| **PC-A01** | **P0** | [header.slint]([local-artifact-link]) & ảnh thực tế hiện pill xanh `● SẴN SÀNG` ngay cả khi quy trình `0/4 bước`, đang bị chặn DA3 hoặc chưa nghiệm thu cuối (`orch-status-tone: "green"`). | Người dùng tưởng quy trình đã ổn/xong trong khi Bước 4 đang chờ xử lý. | Áp dụng **Kỷ luật 3 Miền Màu**: pill trạng thái quy trình dùng **Vàng (`#D97706`) + nhãn cụ thể** (`● Chờ duyệt thêm 1 tệp` / `● Đang chạy Bước 5/8`); **Xanh (`#16A34A`) + `✓`** chỉ dùng khi `✓ Đã nghiệm thu`. |
| **PC-A02** | **P1** | Bộ chọn **Dự án** & **Quy trình** bị lặp ở cả [header.slint]([local-artifact-link]), [sidebar.slint]([local-artifact-link]) và [interaction.slint]([local-artifact-link]). | Gây nhiễu thị giác, chiếm diện tích thanh công cụ, dropdown dài không có ô tìm kiếm hay lọc `Chưa xong / Đã xong`. | Giữ **1 bộ chọn Dự án + 1 bộ chọn Quy trình** duy nhất trên **Top Header** (mở Popover có tìm kiếm, lọc Vàng/Xanh và sort mới nhất); bỏ danh sách Dự án lặp ở Sidebar trái. |
| **PC-A03** | **P1** | [interaction.slint]([local-artifact-link]) ẩn toàn bộ các kênh chat (`Kênh Chung`, `01 Codex`..`06 Agent 6`) vào 1 dropdown `Slot: ▾` bị cắt chữ (`Slot: Kênh Chung (Nhóm 5 Age... ▾`), kèm dòng nút `+ Thread mới`, `Phiên: ...` chen chúc. | Phải bấm mở dropdown mới biết agent nào đang chạy, kênh nào có nháp hoặc có báo cáo mới. | Biến trang **Tương tác** thành **bố cục 3 cột Desktop**: đưa **Danh sách Hội thoại (`250px`)** thành cột cố định bên trái (hiện đủ `Kênh Chung` + `6 Slot thật`, màu/icon riêng, badge `Nháp` và trạng thái sống). |
| **PC-A04** | **P1** | [inspector.slint]([local-artifact-link]) nhồi cả 4 khối lớn (`Tiến độ quy trình` + `Đặc vụ (6 Slot)` + `Ngân sách 5 mục` + `Chờ xử lý`) vào 1 thanh phải chật `316px`, khiến khối **`Chờ xử lý (6)`** bị đẩy tụt xuống đáy và khuất khỏi tầm mắt. | Bỏ sót yêu cầu phê duyệt quan trọng (tương tự lỗi `A12` trên Mobile cũ). | Thêm nút **Chuông `🔔` có badge** cố định trên Top Header mở **Trung tâm Xử lý** (`Phê duyệt chờ` & `Hoạt động/Lỗi`); đồng thời tinh gọn Bảng ngữ cảnh phải chỉ giữ tóm tắt task + thẻ nhắc duyệt nổi bật trên đầu. |
| **PC-A05** | **P1** | [workflows.slint]([local-artifact-link]) & banner thao tác + Inspector Bước chạy chi tiết dồn nhiều thông số/chỉ báo kỹ thuật cùng lúc; chưa tách rõ 2 bước duyệt mở rộng phạm vi `DA3` trên node/inspector như mẫu đã chốt ở Nhóm 2. | Khó quét nhanh bước nào vướng, bước nào đạt kiểm tra vs đã nghiệm thu cuối. | Thiết kế lại ở **Nhóm 2 PC**: giữ Canvas Node ngang đặc trưng PC nhưng chuẩn hóa thanh điều khiển 2 hàng gọn + Inspector Flowcard 3 phần (`Kết quả → Điểm vướng → Việc cần làm`) + hộp duyệt scope 2 bước. |
| **PC-A06** | **P1** | [agents.slint]([local-artifact-link]) vẫn trộn danh sách Slot bên trái, cấu hình giữa và thẻ duyệt dài cuối trang; một số chỗ comment/header cũ vẫn ghi `5 Slots` thay vì `6 Slot`. | Khó bao quát sức khỏe 6 Slot + dễ lỡ thao tác phục hồi Slot `Unknown`. | Thiết kế lại ở **Nhóm 3 PC**: phân tách rõ vai trò **`06 · Agent 6 (Phụ trợ độc lập ngoài quy trình)`**, thanh tab/cột cấu hình & phiên bền vững + chuyển toàn bộ phê duyệt về Trung tâm Xử lý `🔔`. |
| **PC-A07** | **P1** | [artifacts.slint]([local-artifact-link]) có thanh filter nhiều dropdown/hộp nhỏ chen ngang `Breadcrumb`, chưa tách rõ 3 màu hiệu lực (`Hợp lệ / Đã thay thế / Chưa rõ`) trong thẻ danh sách và reader. | Khó phân biệt tài liệu hết hiệu lực và khó truy ngược về đúng bước quy trình. | Thiết kế lại ở **Nhóm 3 PC**: chuẩn hóa màu hiệu lực tài liệu đồng bộ Mobile `16–18`, reader Markdown/Báo cáo Carbon có nút quay về đúng bước `TASK-...`. |
| **PC-A08** | **P2** | [settings.slint]([local-artifact-link]) xếp 9 nhóm cài đặt phẳng ngang hàng, thuật ngữ kỹ thuật dày (`slot_journal`, `WAL`, `VCP`) khiến tìm mục thường dùng (Ghép đôi QR/PIN, Thông báo) chậm. | Khó tìm cài đặt kết nối & cá nhân so với cài đặt quản trị sâu. | Thiết kế lại ở **Nhóm 4 PC**: gom **9 nhóm** thành **3 cụm** giống Mobile `19` trên cột trái Settings, cột giữa sạch thoáng, cột phải `Tóm tắt cấu hình hiện tại`. |

---

## 2. Quy hoạch 4 Nhóm Thiết kế Cho Bridge V2 PC (`16:9`)

1. **Nhóm 1 (Tài liệu này — `PC-01A`..`PC-01F`):** Khung Shell Desktop Thống nhất & Trang **Tương tác** (6 màn hình widescreen).
2. **Nhóm 2 (Chờ duyệt tiếp):** Trang **Quy trình** (Canvas Node ngang + Thanh trạng thái chuẩn Vàng/Xanh + Inspector Flowcard & Lịch sử lượt + Hộp duyệt mở rộng phạm vi `DA3` 2 bước + 4 Cổng Nghiệm thu & VCP).
3. **Nhóm 3:** Trang **Đặc vụ** (6 Slot gồm `Agent 6` Phụ trợ, Phục hồi `Unknown`, Chọn Phiên) & Trang **Thành phẩm** (Thư viện `.bridge/`, Reader Markdown & Báo cáo Carbon).
4. **Nhóm 4:** Trang **Cài đặt 3 Cột** (9 nhóm / 3 cụm, Kết nối QR/PIN & ntfy, Ngân sách `5/5/3/3/2`, `DA0–DA4` & 5 Khóa cứng), **Trung tâm Xử lý (`🔔`)** (`Phê duyệt chờ` & `Hoạt động/Lỗi`) + **Popovers Chọn Dự án / Task-Workflow có Tìm kiếm & Lọc** + Prompt triển khai Slint/Rust.

---

## 3. Bộ 6 Mockup Widescreen (`16:9`) — PC Nhóm 1 (`PC-01A`..`PC-01F`)

### `PC-01A` — Khung Shell Desktop Thống nhất & Kênh Chung Đa Agent (`Tương tác → Kênh Chung`)

![PC-01A — Khung Shell Desktop Thống nhất & Kênh Chung Đa Agent]([local-path])

- **Thay đổi cốt lõi ở Shell Desktop (`header.slint` + `sidebar.slint`):**
  - **Top Header gọn 1 hàng:** `Bridge V2` | `Dự án: VidiSub ▾` | `Quy trình: TASK-9E785D · Tích hợp GPU Export (3/8) ▾` | Pill **Vàng** `● Chờ duyệt thêm 1 tệp` (thay thế hoàn toàn pill xanh `● SẴN SÀNG` gây hiểu nhầm ở `PC-A01`) | `● 6/6 Slot trực tuyến` | Chuông **`🔔 2`** | Nút ẩn/hiện cột phải `◫`.
  - **Left Sidebar tinh giản (`188px`):** Chỉ giữ 5 mục điều hướng chính (`Tương tác`, `Quy trình`, `Đặc vụ`, `Thành phẩm`, `Cài đặt`) + thẻ `Hạn mức AI` dưới đáy, loại bỏ danh sách Dự án lặp ở giữa sidebar.
- **Không gian 3 cột trang `Tương tác`:**
  - **Cột trái (`250px`):** Danh sách Hội thoại vĩnh viễn gồm **`Kênh Chung (Nhóm)`** và đủ **6 Slot thật** (`01 Codex ✦`, `02 Hydrogen ⚗️`, `03 Neon ⚡`, `04 Carbon 🛡`, `05 Flexible 🎚️`, `06 Agent 6 🔍 Phụ trợ độc lập`).
  - **Cột giữa (`flex`):** Tin nhắn Kênh Chung có vạch màu 3px phân biệt Agent, giờ gửi thật, thẻ Flowcard `FC-004 · Lượt 2/2 · Thực thi lúc: 18:47` + nút `Mở lượt Flowcard →`, nút nổi `↓ Xuống tin mới`, hai chip cố định `[✦ Yêu cầu lập kế hoạch]` `[🔀 Gọi agent con]` và nút `⤢ Mở rộng` / `Gửi ↵`.
  - **Cột phải (`280px`):** Tinh gọn còn 3 khối đọc ngay: Tiến độ `TASK-9E785D` (`3/8 bước đạt`), Thẻ Vàng nổi bật **`🔔 2 Yêu cầu chờ bạn phê duyệt`** (dẫn tới Trung tâm Xử lý) và tóm tắt `Ngân sách dùng chung`.

---

### `PC-01B` — Chat `Slot 01 · Codex` & Thẻ Kích hoạt Phê duyệt Kế hoạch

![PC-01B — Chat Codex & Thẻ Đề xuất Kế hoạch]([local-path])

- **Entry / Flow (`02A` Mobile → PC):** Chọn `01 · Codex` ở cột Danh sách Hội thoại. Nút `+ Phiên Codex mới` (`new-codex-thread`) đặt gọn ngay góc phải header kênh Codex.
- **Thẻ Đề xuất Kế hoạch (`MobilePlanCard`):** Hiển thị đầy đủ trước khi duyệt: `8 bước gốc · 3 tệp mục tiêu · Độ phức tạp: CX3 · Rủi ro: Trung bình` (Vàng), tên kế hoạch, tuyến bàn giao `Neon (Slot 03) → Carbon (Slot 04)`, chưa sinh mã `TASK-...` trước khi người dùng xác nhận.
- **Hành động rõ ràng:** Nút chính `#2563EB` **`📋 Xem chi tiết & Phê duyệt Kế hoạch →`** mở ngăn `PC-01C`; nút phụ `Yêu cầu Codex chỉnh sửa` giữ đúng ngữ nghĩa phản hồi tại chỗ.

---

### `PC-01C` — Ngăn Phê duyệt Kế hoạch Chi tiết 2 Cột (`Plan Review Drawer`)

![PC-01C — Ngăn Phê duyệt Kế hoạch Chi tiết 2 Cột]([local-path])

- **Tận dụng màn hình rộng PC (`880px` Drawer 2 cột):**
  - **Cột trái:** `Mục tiêu & Rủi ro` (kèm ngưỡng quyền `DA1 / DA2`), `Phạm vi Tệp Mục tiêu (3 tệp)` dùng font monospace không cắt tên tệp, và thẻ `Tách biệt Quyền (SoD & Blind-First)` (`⚡ Slot 03 · Neon` vs `🛡 Slot 04 · Carbon`).
  - **Cột phải:** Danh sách toàn bộ **8 bước quy trình (`Chờ khởi tạo`)** giúp người dùng rà soát cùng lúc với phạm vi tệp mà không phải cuộn nhiều lần như trên màn hình dọc.
- **3 Hành động Chân trang Khớp 100% Callback Slint (`interaction.slint:256-258`):**
  - `Yêu cầu Codex sửa lại` (`request-plan-revision`)
  - `Chỉ tạo Quy trình (Chưa chạy)` (`create-plan-only`)
  - `✓ Duyệt Kế hoạch & Bắt đầu Quy trình` (`approve-plan-and-start`).
- **Phím tắt Desktop:** Hỗ trợ nhấn `Esc` hoặc nút `✕` để đóng ngăn mà không làm mất nội dung chat.

---

### `PC-01D` — Chat `Codex` Sau khi Duyệt Kế hoạch & Khởi tạo `TASK-9E785D`

![PC-01D — Chat Codex Sau khi Duyệt Kế hoạch]([local-path])

- **Phản hồi Read-Your-Writes tức thì:** Thẻ Kế hoạch biến đổi ngay thành `Đã khởi tạo Quy trình · TASK-9E785D` với pill **Vàng** **`● Đang thực thi · 0/8 bước`** (tuyệt đối không tô Xanh hoàn tất sớm!) và nút **`Mở Quy trình TASK-9E785D trên Canvas →`** (`open-plan-workflow`).
- **Minh bạch chuyển giao:** Sự kiện hệ thống `Hệ thống Bridge · 18:56` xác nhận chuyển Bước 1 sang `Slot 03 · Neon`; cột phải và Top Header đồng bộ ngay mã `TASK-9E785D`.

> **Lưu ý chuẩn hóa Component khi code Slint (từ ảnh `PC-01D/01E/01F`):** Trong khung soạn thảo dưới đáy, công cụ sinh ảnh vẽ thêm icon kẹp giấy / mặt cười trang trí; **khi triển khai thực tế, tuyệt đối không thêm nút đính kèm tệp hay emoji ảo** — chỉ giữ đúng 2 nút thực có callback trong [interaction.slint]([local-artifact-link]): `⤢ Mở rộng` (`open-expanded-editor`, hiện khi tràn dòng) và `Gửi ↵` (`send-message`) / `⏹ Hủy` (`cancel-active`).

---

### `PC-01E` — Chat `Slot 03 · Neon` Đang Thực thi Bước 5/8, Giữ Nháp & Nút Hủy Lượt

![PC-01E — Chat Neon Đang Thực thi & Nút Hủy Lượt]([local-path])

- **Bảo toàn cô lập bản nháp (`drafts` per slot):** Khi người dùng chuyển từ `01 · Codex` sang `03 · Neon`, danh sách kênh bên trái giữ nguyên huy hiệu **`Nháp`** ở hàng `01 · Codex`, còn khung soạn thảo của `Neon` giữ nguyên đoạn nháp riêng (`Sau bước này kiểm tra lại bộ nhớ VRAM khi xuất 4K...`).
- **Độ mượt cuộn khi đang stream (`Mục 2B` đã qua kiểm chứng):** Bong bóng `Neon · Đang viết lúc 19:04` chỉ cập nhật tin đang stream ở cuối; người dùng cuộn lên xem thẻ `FC-004 · Lượt 2/2` (`Mở lượt Flowcard →`) được giữ nguyên vị trí đọc (`follow-latest: false`).
- **Cơ chế hủy an toàn:** Khi `target-sending == true`, nút gửi khóa lại và nhường chỗ cho nút đỏ **`⏹ Hủy lượt đang chạy`** (`cancel-active`). Tuyệt đối không đặt nút tự duyệt quyền trên kênh thực thi Neon (`SoD`).

> **Lưu ý kỷ luật màu ở Inspector phải `PC-01E`:** Các Bước 1–4 khi mới đạt kiểm tra kỹ thuật nhưng toàn quy trình chưa Nghiệm thu cuối (`DA3`) dùng nhãn **`Đạt kiểm tra`** với chấm/viền trung tính hoặc Vàng (như `03_DESIGN_SYSTEM.md`), chỉ chuyển sang Xanh lá **`✓ Đã nghiệm thu`** khi hoàn tất cổng nghiệm thu cuối.

---

### `PC-01F` — Chat `Slot 04 · Carbon` & Báo cáo Kiểm chứng Dài Chuẩn Style 3B

![PC-01F — Chat Carbon & Báo cáo Style 3B]([local-path])

- **Đọc báo cáo dài không bị ngợp trên PC (`Style 3B`):**
  1. **Đầu thẻ (Quét mắt trong 3 giây):** Pill Vàng **`⚠ Chờ duyệt thêm 1 tệp · 94/95 ca kiểm thử đạt`**, 3 gạch đầu dòng ngắn gọn **`Kết quả đạt → Điểm vướng → Việc cần làm`**, giữ nguyên 2 nút tiện ích `Chép báo cáo` (`copy-message`) và `🌐 Dịch sang Tiếng Việt` (`request-translate`).
  2. **Phần thu gọn (`▼ Xem chi tiết kiểm tra: Mã băm SHA-256, Log & Đường dẫn`):** Cho phép mở/đóng tại chỗ bằng font monospace để kiểm chứng mã SHA-256 và dòng lỗi `3433`, không đẩy phần quyết định ra khỏi màn hình.
  3. **Chân thẻ (Navigation-only):** Nút **`Mở Bước 4 trên Canvas Quy trình để xem & duyệt 1 tệp →`** chỉ điều hướng sang trang Quy trình (Nhóm 2), không bao giờ tự cấp quyền hay chạy lại bước.

---

## 4. Mapping 1:1 Với Thuộc tính & Callbacks Hiện có trong Mã Slint PC

| Thành phần Nhóm 1 PC | Thuộc tính / Callback hiện có trong mã Slint (`v2/ui/`) | Thay đổi cấu trúc UI (Không đổi nghiệp vụ Rust) |
|---|---|---|
| **Top Header** (`PC-01A`..`F`) | [header.slint]([local-artifact-link]): `project-options`, `project-selected`, `breadcrumb-context`, `orch-status-label/tone`, `toggle-inspector`, nút cửa sổ | Gộp bộ chọn Quy trình lên Header; thay pill xanh `SẴN SÀNG` khi chưa nghiệm thu bằng trạng thái Vàng thật; thêm chuông `🔔` mở Trung tâm Xử lý (Nhóm 4) |
| **Left Sidebar** (`PC-01A`..`F`) | [sidebar.slint]([local-artifact-link]): `active-page`, `navigate(int)`, `total-pending-approvals`, dual quota gauges `codex-5h/wk`, `agy-5h/wk`, `refresh-quotas` | Giữ 5 trang + `Hạn mức AI` + `Cài đặt`; bỏ danh sách Dự án trùng ở giữa để giữ chiều ngang thoáng cho 3 cột `Tương tác` |
| **Cột Danh sách Hội thoại** (`PC-01A/B/E/F`) | [interaction.slint]([local-artifact-link]): `slot-options`, `target-index`, `select-target-slot(int)` | Tách từ `SelectDropdown` bị cắt chữ (`Slot: ▾`) thành cột danh sách cố định bên trái hiện đủ `Kênh Chung` + `6 Slot thật` + chỉ báo `Nháp` |
| **Ngăn Phê duyệt Kế hoạch** (`PC-01C`) | [interaction.slint]([local-artifact-link]): `approve-plan-and-start`, `create-plan-only`, `request-plan-revision`, `open-plan-workflow` | Chuyển từ xem gò bó trong bong bóng chat sang Modal Drawer 2 cột (`Phạm vi & SoD` trái + `8 bước` phải) với 3 nút chân trang nguyên bản |
| **Chat Stream, Flowcard & Composer** (`PC-01A/D/E/F`) | [interaction.slint]([local-artifact-link]): `scroll-conversation-gen`, `prepend-ready-seq`, `append-seq`, `follow-latest`, `ask-plan-mode`, `call-subagent-mode`, `send-message`, `cancel-active`, `copy-message`, `request-translate`, `open-expanded-editor` | Giữ nguyên logic giữ vị trí cuộn khi stream `Mục 2B`, thêm vạch màu Agent & thẻ Style 3B; bỏ nút kẹp giấy/emoji ảo; chỉ giữ nút thực |
| **Cột Ngữ cảnh Phải** (`PC-01A`..`F`) | [inspector.slint]([local-artifact-link]): `active-workflow-title`, `workflow-completed-steps/total-steps`, `pending-actions`, `shared-budgets` | Tinh gọn khi `active-page == 0` để thẻ `TASK-...` và `Yêu cầu chờ phê duyệt` luôn nằm trong vùng nhìn thấy ngay đầu cột |
