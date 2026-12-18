# Bridge V2 PC (Windows) — Thiết kế Nhóm 2 (`PC-02A`..`PC-02H`): Trang Quy trình

> [!IMPORTANT]
> **Trạng thái tài liệu:** Thiết kế Nhóm 2 cho **Bridge V2 PC (`16:9` Light Theme)** (`Design-Only`). Giữ nguyên khung Shell của [PC Nhóm 1]([local-artifact-link]) và đồng bộ 1:1 với **Mobile Nhóm 2 (`05`–`11`)** trên kịch bản **`VidiSub · TASK-9E785D (8 bước)`**. **Chưa sửa mã nguồn.**

---

## 1. Các Điểm Nghẽn trên Trang Quy trình PC Hiện tại được Giải quyết

| Vấn đề | Hiện trạng trong mã Slint (`workflows.slint` & `inspector.slint`) | Giải pháp trong PC Nhóm 2 |
|---|---|---|
| **PC-W01 (Màu gây hiểu nhầm)** | [workflows.slint]([local-artifact-link]) & `#L982` tô Xanh lá cho thanh tiến độ Node gốc khi `completed-steps >= total-steps` dù chưa nghiệm thu cuối, và tô hồng đỏ cho `scope-expansion-pending`. | Áp dụng **Kỷ luật 3 Miền Màu**: toàn bộ quy trình chưa `Nghiệm thu cuối (Cổng 3)` dùng pill **Vàng (`#D97706`)** (`● Đang chạy`, `● Chờ duyệt thêm 1 tệp`, `● Chờ nghiệm thu cuối`); Xanh lá **`✓ Đã nghiệm thu`** chỉ bật sau Cổng 3. |
| **PC-W02 (Tìm/lọc quy trình)** | [workflows.slint]([local-artifact-link]) dùng dropdown phẳng `SelectDropdown`, không có tìm kiếm hay lọc `Chưa xong / Đã xong`. | Popover **540px** mở ngay từ Header `Quy trình: ... ▾` (`PC-02A`), có tìm kiếm mã `TASK-...`, lọc Vàng/Xanh/Đã hủy và sắp xếp mới nhất. *(Giữ lưu ý DTO `workflows.tasks` / `created_at` giống Mobile).* |
| **PC-W03 (Trùng nút Banner ↔ Inspector)** | Cả Banner trên Canvas (`workflows.slint:341-688`) lẫn cột Inspector phải (`inspector.slint`) cùng dồn hàng loạt nút bấm dễ rối mắt. | Banner trên Canvas chỉ báo ngắn gọn bước đang vướng + nút nhảy tới bước đó (`Đi tới Bước 4 →`); toàn bộ thông tin `Kết quả → Nguyên nhân → Tệp đề nghị → Nút hành động` xếp thoáng trong **Flowcard Inspector phải (`360–390px`)**. |
| **PC-W04 (Phân biệt lượt & lịch sử)** | Cần mở đúng giờ chạy vs giờ có kết quả và đúng báo cáo cho từng lượt dùng chung `operation_id`. | Bấm vào từng **node nhánh Lượt chạy** bên phải bước gốc trên Canvas để đọc đúng báo cáo và giờ của lượt đó (`PC-02E`). |
| **PC-W05 (Luồng DA3 2 bước & 4 Cổng)** | Cần thể hiện tường minh 2 bước tách rời cho `DA3 Scope Expansion` và không gộp 4 cổng nghiệm thu. | Chuẩn hóa 3 màn hình nối tiếp `PC-02C` → `PC-02F` → `PC-02G`, và tách 4 thẻ cổng tuần tự rõ ràng ở `PC-02H`. |

---

## 2. Bộ 8 Mockup Widescreen (`16:9`) — PC Nhóm 2 (`PC-02A`..`PC-02H`)

### `PC-02A` — Trang Quy trình & Popover Chọn / Lọc Quy trình Tìm kiếm Nhanh

![PC-02A — Popover Chọn & Lọc Quy trình]([local-path])

- **Đồng bộ Mobile `05` + `25/26/28`:** Bấm `Quy trình: TASK-9E785D · Tích hợp GPU Export (3/8) ▾` trên Header mở Popover `540px` tìm kiếm tức thì theo tên hoặc mã `TASK-...`, chip lọc `Tất cả / Chưa xong (Vàng) / Đã xong (Xanh ✓) / Đã hủy (Xám)` và sắp xếp mặc định **Mới nhất → Cũ nhất**.
- **Tính liên tục với Nhóm 1:** Chân Popover có lối tắt `+ Nhờ Codex lập kế hoạch quy trình mới →` chuyển thẳng sang `PC-01B`. Đồng bộ nền **không đóng Popover**, không xóa từ khóa tìm kiếm hay làm nhảy cuộn.

---

### `PC-02B` — Canvas Node Ngang Quy trình Đang Thực thi Bước 5/8 ở Neon

![PC-02B — Canvas Node Ngang Đang Chạy Bước 5/8]([local-path])

- **Giữ bản sắc Desktop Canvas 3 Cột:** `Node Gốc` (trái) → `8 Bước Gốc` (giữa) → `Nhánh Lượt chạy` (phải) nối bằng đường cong Bezier mượt, giữ nguyên thanh công cụ `[↖ Con trỏ] [✋ Kéo] [⤢ Vừa khung] [− 100% +]` và tọa độ cuộn duy nhất `pan-x / pan-y` (`workflows.slint:805-858`) để snapshot mới không kéo mất chỗ đang đọc.
- **Trạng thái rõ ràng:** Top Header hiện pill Vàng `● Đang chạy Bước 5/8` cùng 2 nút điều khiển toàn cục `⏸ Tạm dừng` và `⏹ Hủy` (`header.slint:163-247`). Inspector phải hiện `FC-005`, khóa ghi `Single-Writer` của `Neon`, và nút `Mở hội thoại trực tiếp với Neon →` (dẫn tới `PC-01E`). *(Thứ tự Sidebar trái luôn giữ cố định `Tương tác` trên `Quy trình` theo `PC-01A`).*

---

### `PC-02C` — Quy trình Bị Chặn ở Bước 4 (`94/95`) Chờ Duyệt Thêm 1 Tệp

![PC-02C — Bị Chặn Bước 4 Chờ Duyệt Thêm 1 Tệp]([local-path])

- **Dẫn hướng trực tiếp tới bước vướng:** Dải Vàng trên Canvas (`⚠ Đang chờ bạn xử lý Bước 4...` + `Đi tới Bước 4 →`) đưa thẳng `Bước 4` vào giữa khung nhìn khi bấm (`select-node(-2)`).
- **Flowcard Inspector Bước 4/8 (`FC-004`):** Đặt đủ thông tin quyết định trên cùng 1 khung không cần cuộn: trạng thái Vàng `● Chờ duyệt thêm 1 tệp`, kết quả `94/95 ca kiểm thử đạt. Màu bản xuất 1080p đã khớp Preview (ΔE = 1.2)`, **icon cảnh báo ⚠️** (tuyệt đối không dùng tích xanh) ở dòng `Nguyên nhân còn lỗi`, tệp đề nghị `src/main/ipc/renderProjectVideo.test.ts · dòng 3433`, nút chính **`Xem và duyệt 1 tệp (DA3)`** (mở `PC-02F`), cùng `Xem báo cáo Carbon` và `+ Chọn thêm tệp khác trong workspace`.

---

### `PC-02D` — Quy trình Bị Chặn ở Cổng Quyền Ghi `DA2` & Điều phối Codex

![PC-02D — Bị Chặn Cổng Quyền Ghi DA2]([local-path])

- **Minh bạch quyền ghi theo lượt (`GOV-G05`):** Khi một bước `Queued` vì thiếu quyền ghi (`TASK-8B412C · Bước 2/5`), Inspector liệt kê rõ các tệp xin ghi, trạng thái khóa `Single-Writer` và xếp dọc 3 hành động rõ nghĩa (không giấu trong thanh cuộn ngang):
  1. Nút chính `#2563EB`: **`✓ Cấp quyền ghi theo lượt & Chạy Bước 2 (DA2)`**
  2. Nút phụ: **`🤖 Nhờ Codex đánh giá kỹ thuật & điều phối`**
  3. Liên kết tham chiếu: **`Xem chính sách phân quyền DA0–DA4`**

---

### `PC-02E` — Lịch sử Nhiều Lượt Thực thi/Kiểm chứng (Cùng `operation_id`) & Báo cáo Từng Lượt

![PC-02E — Lịch sử Nhiều Lượt & Báo cáo Từng Lượt]([local-path])

- **Mở đúng lượt, đúng giờ, đúng báo cáo:** Trên Canvas (hoặc danh sách lượt trong Inspector), chọn `18:32 · OP-401 #1`, `18:47 · OP-401 #2`, hay `19:22 · OP-402` đều hiển thị đúng cặp mốc **`Thực thi lúc` / `Có kết quả lúc`** tách biệt và đúng nội dung báo cáo của lượt đó (`Chép báo cáo`, `🌐 Dịch TV`, `Xem đề nghị sửa (Chỉ đọc)`).
- **Trung thực khi thiếu dữ liệu lịch sử cũ:** Hộp lưu ý khẳng định lượt cũ không lưu bản chụp riêng sẽ hiện rõ `'Thiếu dữ liệu báo cáo gốc'`, không bao giờ mượn báo cáo lượt mới gán vào.

---

### `PC-02F` — Hộp Duyệt Mở rộng Phạm vi `DA3` So sánh Trước / Sau

![PC-02F — Hộp Duyệt Mở rộng Phạm vi DA3]([local-path])

- **Điền sẵn tệp đề nghị & đối chiếu Trước/Sau (`PC` tương ứng Mobile `10A`):**
  - Tệp đề nghị `src/main/ipc/renderProjectVideo.test.ts` được chọn sẵn từ bằng chứng báo cáo (`Phạm vi: 3 → 4 tệp`); giữ lối mở `+ Chọn thêm tệp khác trong workspace...`.
  - Bảng 2 cột đối chiếu `Phạm vi hiện tại (3 tệp)` vs `Phạm vi sau khi duyệt (4 tệp)` tô xanh nhẹ tệp mới thêm.
  - Banner xanh nêu rõ nguyên tắc **2 thao tác tách rời**; dòng `3433` chỉ dùng để mở bằng chứng, không gắn số dòng vào đường dẫn phạm vi.
  - Chân hộp thoại giữ nguyên `Quay lại` | `Từ chối yêu cầu` | `✓ Duyệt thêm 1 tệp`. *(Nếu phạm vi thay đổi trong lúc mở modal, hiện cảnh báo drift yêu cầu xác nhận lại đúng như `app.slint:1450-1476`).*

---

### `PC-02G` — Trạng thái Đã Lưu Phạm vi Mới (`4 tệp`) & Nút Riêng `▶ Chạy bước sửa`

![PC-02G — Đã Lưu Phạm vi 4 tệp & Nút Riêng Chạy Bước Sửa]([local-path])

- **Thao tác thứ 2 tách biệt (`PC` tương ứng Mobile `10B`):**
  - Sau khi duyệt lưu phạm vi thành công, Header và Node Bước 4 vẫn mang màu **Vàng (`● Đã lưu phạm vi · Chờ chạy sửa`)**. *(Lưu ý: trên bản Slint thực tế, cây Canvas luôn giữ bố cục 3 cột dọc chuẩn như `PC-02B/02C` thay vì trải ngang 8 ô; chữ "Đeng chờ" nhỏ ở ô 7 trong ảnh minh họa được chuẩn hóa thành "Đang chờ").*
  - Inspector Bước 4 liệt kê đủ cả **4 tệp đã lưu** (với tệp mới gắn nhãn `Mới thêm`), giải thích luồng sửa 1 lượt (`Neon sửa → Carbon kiểm chứng độc lập → Codex duyệt kỹ thuật`) và hiển thị nút riêng **`▶ Chạy bước sửa`** (`run-repair-after-scope`).

---

### `PC-02H` — 4 Cổng Nghiệm thu Tuần tự Không Gộp, Ngoại lệ `DA3` & `VCP Local Commit`

![PC-02H — 4 Cổng Nghiệm thu Tuần tự & VCP]([local-path])

- **Không đánh đồng Kiểm chứng kỹ thuật đạt với Hoàn thành cuối:** Khi cả 8 bước đều `✓ Đạt kiểm tra`, Top Header vẫn mang pill **Vàng `● Chờ nghiệm thu cuối`** cho tới khi người dùng chốt Cổng 3.
- **4 Cổng Tuần tự Tách bạch trong Inspector Phải:**
  1. `Cổng 1 · Kiểm chứng Độc lập (Carbon · Blind-First)`: Đã đạt (`95/95 ca · Khớp SHA-256`).
  2. `Cổng 2 · Phê duyệt Kỹ thuật (Codex · DA1)`: Đã chấp thuận trong phạm vi 4 tệp.
  3. `Cổng 3 · Nghiệm thu Cuối của Bạn (DA3)`: Nút Xanh lá **`✓ Nghiệm thu & Hoàn thành Quy trình`** (`banner-accept-user`). Nếu còn ca chưa đạt (`fast-accept-has-unpassed-cases`), chuyển nút sang màu **Vàng** `⚠ Chốt Đạt dù còn ca chưa đạt (DA3)` kèm Modal cảnh báo hậu quả (`app.slint:1989-2098`).
  4. `Cổng 4 · VCP Commit cục bộ`: Khóa 🔒 cho tới khi Cổng 3 hoàn tất; đối chiếu SHA-256 và tuyệt đối không chạy `git push`.

---

## 3. Mapping 1:1 Với Properties & Callbacks Slint Hiện có

| Màn hình PC Nhóm 2 | Properties & Callbacks hiện có (`workflows.slint` / `inspector.slint` / `app.slint`) | Điều chỉnh UI / Màu (Giữ nguyên nghiệp vụ) |
|---|---|---|
| **PC-02A** | `workflows.slint:123-134` (`task-options`, `selected-task-index`, `select-task`) & `plan-with-codex()` | Nâng cấp `SelectDropdown` ở Header thành Popover tìm kiếm/lọc Vàng-Xanh (`540px`); bảo toàn hành vi khi sync không tự đóng/mất từ khóa *(ghi chú giới hạn DTO `pending_tasks` / `created_at` giống Mobile)* |
| **PC-02B** | `header.slint:162-248` (`toggle-pause-resume`, `cancel-orchestration`), `workflows.slint:169-256, 805-1251` (`mode-options`, `run-primary`, `pan-x/y`, `zoom-percent`, `select-node`) | Sửa màu tiến độ & pill Header khi đang chạy sang Vàng/Xanh dương thay vì Xanh lá sớm; liên kết nút `Mở hội thoại trực tiếp với Neon →` |
| **PC-02C** | `workflows.slint:310-367` (`select-node(-2)`, `banner-open-scope-modal`), `inspector.slint:750-799, 965-1167` (`open-scope-expansion-modal`, `open-manual-scope-modal`, `show-full-report`, `show-fix-proposal`) | Thay dải hồng đỏ bằng banner Vàng nhạt điều hướng; đảm bảo icon cảnh báo ⚠️ ở nguyên nhân lỗi và giữ đủ 3 nút chính/phụ ngay đầu Flowcard |
| **PC-02D** | `workflows.slint:417-558` & `inspector.slint:1424-1466` (`user-grant-and-rerun-selected`, `resolve-selected-via-codex`, `banner-view-policy`) | Tập trung toàn bộ nút cấp quyền `DA2` theo chiều dọc trong Flowcard Inspector, không ép vào banner ngang dễ bị tràn |
| **PC-02E** | `workflows.slint:1069-1153` (`state-kind == "turn"` / `"turn-selected"`), `inspector.slint:1170-1380` (`dependencies`, `has-outcome`, `copy-artifact-content`, `request-translate`) | Cho phép chọn trực tiếp từng lượt cùng `operation_id`, hiển thị giờ thực thi / giờ kết quả tách bạch và ghi rõ khi lượt cũ thiếu báo cáo gốc |
| **PC-02F** | `app.slint:1209-1699` (`scope-candidate-items`, `scope-current-items`, `scope-after-items`, `scope-modal-drift-detected`, `decide-scope-expansion`, `open-manual-scope-modal`) | Giữ nguyên giao diện Modal so sánh Trước/Sau trên nền `PC-02C` & quy tắc lưu DA3 cùng giao dịch, chưa tự chạy |
| **PC-02G** | `inspector.slint:801-937` (`scope-expansion.status == "approved"`, `scope-current-items`, `run-repair-after-scope`, `scope-flowcard-error`) | Giữ pill Vàng `Chờ chạy sửa` trên Header & Node cho tới khi bấm `▶ Chạy bước sửa` |
| **PC-02H** | `workflows.slint:604-686` & `inspector.slint:1383-1422, 1659-1741` (`task-tech-accepted`, `task-user-accepted`, `can-vcp-local-commit`, `preserve-verified-code-vcp`, `fast-accept-has-unpassed-cases`), `app.slint:1989-2098` | Bổ sung khung 4 Cổng Tuần tự rõ thứ tự `1 → 2 → 3 → 4`, giữ Header Vàng `Chờ nghiệm thu cuối` trước khi hoàn tất Cổng 3 |
