# BRIDGE V2 — BẢN KẾ HOẠCH CHẤN CHỈNH & HOÀN THIỆN TỔNG THỂ CHUẨN `docs/v2`
## (Master Alignment Plan, Phase 1–10 Audit & Selective Retrieval Index)

- **Ngày lập & chốt định hướng:** `2026-12-13`
- **Cấp phê duyệt:** **Product Authority** (Người dùng — chủ sở hữu ứng dụng cá nhân)
- **Điều phối phát triển & Kiểm định độc lập (bên ngoài app):** **Carbon**
- **Đội thực thi (bên ngoài app):** **Neon** / **Hydrogen**
- **Thư mục dự án:** `C:\Users\ADMIN\Videos\window-app\auto-vidisub\.future\codex-agy-bridge`
- **Mã nguồn ứng dụng V2:** `v2/` (Rust + Slint `1.19.1` + Tokio + SQLite WAL, Windows 11 x64, Light Theme)
- **Mục đích tài liệu này:** Là **bản lưu trữ trung tâm (Single Retrieval Anchor)** ghi lại đầy đủ kết quả rà soát Phase 1–10, toàn bộ các quyết định đã thống nhất với Product Authority, lộ trình 3 Chặng hoàn thiện từ gốc theo đúng nghiên cứu `docs/v2`, và **Bảng Chỉ mục Truy xuất Chọn lọc** để các lượt làm việc sau chỉ cần đọc file này trước rồi mở đúng file nguồn `docs/v2` cần thiết (tiết kiệm tối đa token ngữ cảnh mà không sót bất kỳ quy tắc gốc nào).

---

## 1. Tuyên bố Cắt đứt Đối chiếu V1 & Định vị Sản phẩm Chuẩn `docs/v2`

1. **Chấm dứt hoàn toàn tư duy & đối chiếu V1 (`DIR02–DIR07`, `X.20 REU-R001..R013`, `REU-R095`):**
   - Bridge V2 là ứng dụng **Greenfield độc lập 100%**.
   - Giai đoạn tham khảo cách kết nối CLI từ V1 đã kết thúc vì ống giao tiếp gốc của V2 (`codex app-server` qua JSON-RPC stdio và `agy acp` qua JSON-RPC stdio) đã chạy ổn định.
   - Từ thời điểm này: **bỏ hoàn toàn việc đối chiếu V1**, không bê bất kỳ giới hạn hay thói quen cấu hình thủ công nào của V1 sang V2; không sửa V1 (`crates/`), không phụ thuộc runtime/DB/cấu hình của V1.
2. **Định vị ứng dụng (`DIR01`, `DIR08–DIR10`, `DEC-054`, `DEC-149`):**
   - Ứng dụng desktop cá nhân trên Windows 11 x64, ưu tiên **KISS, YAGNI, dễ hiểu bằng Tiếng Việt, tự động hóa thông minh có kiểm soát, tiết kiệm token/quota Codex & AGY nhưng đảm bảo độ chính xác kỹ thuật cao nhất**.
3. **Giữ nguyên bố cục Giao diện hiện tại (UI Freeze về Layout/Theme):**
   - Khung giao diện 5 trang Light Theme (`Interaction`, `Workflows`, `Agents`, `Artifacts`, `Settings` 3 cột 9 mục) sau Đợt A & Đợt B đã đạt yêu cầu thẩm mỹ và bố cục của Product Authority → **không thiết kế lại hay xáo trộn layout nữa**, chỉ thay đổi nhãn ngôn ngữ sang Tiếng Việt, gỡ bỏ các dropdown chỉnh tay dư thừa ở `Agents`, và bổ sung các nhãn thông tin/nút chức năng đúng đặc tả bên dưới.
4. **Kiến trúc 5 Agent Slot bên trong Bridge V2 giữ nguyên bất biến (`X.5 PAS01–PAS05`, `UNI-R031`):**
   - `PAS01` — **Slot 1 · Codex** (`Codex App Server`): Tổng chỉ huy kỹ thuật (`DA2 Chief Supervisor`), phân tích yêu cầu, lập kế hoạch, định tuyến ngữ nghĩa, xử lý tranh chấp và **Review kỹ thuật cuối bắt buộc (`Mandatory Final Review`)**. Không viết code sản phẩm (`CSG10`).
   - `PAS02` — **Slot 2 · Hydrogen** (`AGY ACP`): Khảo sát, nghiên cứu tài liệu/codebase, triển khai thực thi và kiểm thử.
   - `PAS03` — **Slot 3 · Neon** (`AGY ACP`): Kiến trúc, suy luận phức tạp, triển khai cấp Senior và chẩn đoán lỗi khó.
   - `PAS04` — **Slot 4 · Carbon** (`AGY ACP`): Kiểm định độc lập (`Independent Reviewer`), đối chiếu yêu cầu & kiểm toán chất lượng (`Separation of Duties`).
   - `PAS05` — **Slot 5 · Flexible** (`AGY ACP`): Slot linh hoạt đảm nhận vai trò/model/effort thích ứng khi cần tăng cường hoặc tránh xung đột lợi ích; **bắt buộc xóa ngữ cảnh làm việc (`Clear Context`) sau mỗi nhiệm vụ hoàn thành an toàn** (nhưng vẫn giữ nguyên lịch sử tham gia & ngân sách dùng chung).

---

## 2. Báo cáo Rà soát Toàn diện từ Phase 1 đến Phase 10 (Baseline Audit)

| Phase gốc | Phạm vi chuẩn `docs/v2` | Đánh giá hiện trạng trong `v2/` | Vấn đề / Độ lệch cần xử lý dứt điểm |
|---|---|---|---|
| **Phase 1** | Khung ứng dụng & Giao diện gốc (`X.11`, `X.12`) | **Đạt khung Layout/Theme** (5 trang, Modal chuẩn chiều cao, Dropdown chuẩn callback, Project thật). | **Lệch ngôn ngữ:** Toàn bộ giao diện, thông báo hệ thống và trạng thái đang hiển thị tiếng Anh, gây khó theo dõi cho Product Authority. |
| **Phase 2** | Tích hợp Native Runtime (`X.4`, `X.20`) | **Đạt kết nối cốt lõi** (`codex app-server`, `agy acp`, tối ưu `0ms` gửi lượt đầu Codex, đọc danh sách model & `thought_level` thật từ ACP). | Adapter `agy.rs` đã có sẵn hàm đổi động `apply_model` và `apply_effort` (`session/set_config_option`), nhưng tầng Runtime phía trên chưa khai thác tự động theo từng bước công việc mà vẫn khóa theo cấu hình tĩnh kiểu V1. |
| **Phase 3** | 5 Slot bền vững & Quản lý Phiên (`X.5`) | **Đạt quản lý phiên** (Session Picker, Favorites, phân trang lịch sử, tách biệt Slot ≠ Session, xóa ngữ cảnh `Flexible`). | **Tàn dư V1 trên UI `Agents`:** Vẫn để người dùng tự chọn tay các dropdown `Model`, `Effort`, `Role` (thậm chí cho đổi Provider của `Flexible`), trái với `X.5 §7.1` & `§28` (*AGY Model & Effort là Bounded Adaptive; Flexible cố định runtime AGY ACP*). |
| **Phase 4** | Luật Agent & Quản trị (`Module IX`, `X.17`) | **Đạt nền tảng quản trị** (`DA0..DA3`, khóa ghi `Single Writer`, cấm tự chấm bài `DEC-024`, cô lập 46 file rule hệ thống `DEC-144`). | Toàn bộ thông báo giải thích quyền, lý do chặn cổng bàn giao (`HG-01..07`) và cảnh báo an toàn đang xuất tiếng Anh chuyên ngành dài dòng → cần Việt hóa ngắn gọn, rõ nghĩa. |
| **Phase 5** | Điều phối Runtime & Định tuyến (`Module II`, `IV`, `VIII.6`, `X.6`) | **Đạt khung điều phối tuần tự** (khóa nguyên tử, 7 cổng `HG-01..07`, ngân sách chung `5/5/3/3/2`, `Pause/Cancel` bền vững). | **Thiếu Bộ Định tuyến Tự động `Role + Model + Effort` (`II.6`, `II.7`, `II.12`, `VIII.6`):** Chưa gán và áp tự động `Model` + `Effort` tối thiểu đủ dùng cho từng Assignment theo độ phức tạp `CX1..CX4` & rủi ro `RK`; chưa tự nâng bậc khi lặp lỗi suy luận (`FA01`); chưa hiển thị `Model + Effort + Lý do` trên `Workflows` và `Inspector`. |
| **Phase 6** | Quản lý Ngữ cảnh & Tiết kiệm Token (`Module V`, `X.16`) | **Chưa triển khai đầy đủ** (mới dừng ở nối chuỗi tóm tắt ngắn). | 1. Thiếu phân tách **Full Assembly (`PAM01`)** vs **Delta Assembly (`PAM02`)** (gửi tiếp trên cùng phiên chỉ truyền phần chênh lệch/lỗi cần sửa để giảm mạnh token).<br>2. Thiếu **Blind-first Independent Review (`CAP-P15`, `CAP-R37`, `AAH-P14`)**: cần cắt bỏ lời tự đánh giá chủ quan của Executor khỏi gói giao việc cho Verifier (`Carbon`), chỉ truyền **Yêu cầu gốc + Phạm vi + Diff thực tế trên đĩa**. |
| **Phase 7** | Lập kế hoạch & Thực thi Workflow + VCP (`Module III`, `X.9`, `VCP`) | **Đạt ~60%** (đã có `Plan Card` từ chat với Codex, bỏ `FrameTaskPrompt` lặp, vòng lặp `VERDICT: REVISE`, commit cục bộ theo `target_paths`). | 1. Kế hoạch của Codex cần hỗ trợ cả **1 Task đơn** lẫn **chuỗi nhiều Task phụ thuộc (`T01 -> T02 -> T03`)** (`III.5`, `X.9`) kèm chỉ định `Slot + Vai trò + Model + Effort` cho từng bước.<br>2. **`VCP File-Digest Binding` (`VET-P01–26`):** Cần khóa mã băm `SHA-256` của các file đã kiểm chứng tại thời điểm duyệt để nếu file bị sửa ngoài luồng sau khi duyệt thì tự động chặn commit và cảnh báo. |
| **Phase 8** | Artifacts, Settings & Phục hồi (`X.8`, `X.14–X.15`, `X.18`) | **Đạt ~75%** (SQLite `v6`, `registered_projects`, `app_settings`). | 1. Cài đặt `Ngôn ngữ (Language)` cần hoạt động thật (mặc định **Tiếng Việt**).<br>2. Lưu bền vững danh mục `Artifacts` (Kế hoạch đã duyệt, Báo cáo kiểm định, Bằng chứng commit VCP) vào SQLite/ổ đĩa thay vì chỉ dựng tạm trên RAM.<br>3. Lưu cache bản dịch Tiếng Việt cho các tin nhắn/log tiếng Anh cũ khi dùng tiện ích dịch. |
| **Phase 9** | Kiểm thử Tích hợp & Hiệu chỉnh Tài nguyên (`X.16`, `X.21`) | **Chưa thực hiện trọn gói** (hiện có `78` unit/integration tests). | Cần bộ kiểm thử tích hợp toàn luồng V2 mới (Auto Model/Effort + Delta Context + Blind Review + Multi-task DAG + VCP SHA-256 + Tiếng Việt + kiểm soát tiến trình con `CREATE_NO_WINDOW` không rò rỉ RAM/process). |
| **Phase 10** | Đóng gói & Bàn giao Bản cá nhân (`X.19`) | **Chưa thực hiện** | Cần đóng gói thư mục **Portable Windows 11 x64** sạch gọn (`X.19`), tách bạch file thực thi và thư mục dữ liệu `%LOCALAPPDATA%\BridgeV2`, kèm công cụ dọn sạch các task test nháp cũ khi người dùng muốn bắt đầu sạch. |

---

## 3. Hai Quyết định Thiết kế Trọng tâm Đã Thống nhất với Product Authority

### 3.1. Quyết định về Tự động hóa hoàn toàn `Model + Effort + Role` (`II.6`, `II.7`, `II.12`, `VIII.6`, `X.5 §7.1 & §28`)

1. **Gỡ bỏ toàn bộ Dropdown chọn tay `Effort`, `Model`, `Role` (và `Provider`) trên trang `Agents`:**
   - Trên trang `Agents`, người dùng chỉ thao tác đúng phần quản lý phiên thật: **Chọn phiên (`Chọn phiên` / `+ Tạo phiên mới`)**, **Kết nối / Ngắt kết nối**, **Gỡ liên kết phiên**, và **Xóa ngữ cảnh làm việc** (cho `Slot 5 · Flexible`).
   - Toàn bộ cấu hình `Vai trò · Model · Mức suy luận (Effort)` trên thẻ của 5 Slot chuyển thành **nhãn trạng thái tự động chỉ đọc (Read-only)** hiển thị giá trị thực tế đang áp dụng.
2. **Quy tắc Định tuyến & Áp cấu hình Tự động:**
   - **Slot 1 (`Codex`):** Cố định runtime `Codex App Server`, giữ nguyên cấu hình phiên gốc của người dùng (`Sol / Low` cố định theo `II.7` & `AAH-R10`), tuyệt đối không tự đổi model.
   - **Slot 2..5 (`Hydrogen`, `Neon`, `Carbon`, `Flexible` — tất cả cố định runtime `AGY ACP` theo `X.5 PAS02–PAS05`):**
     - **Khi lập kế hoạch (`bridge-plan`):** Codex phân tích độ phức tạp (`CX1` Đơn giản → `CX4` Rất phức tạp), mức rủi ro (`RK0..RK5`) và yêu cầu độc lập để đề xuất cấu hình tối ưu cho từng bước (`Slot + Vai trò + Hạng Model + Mức suy luận low/medium/high`).
     - **Khi chuẩn bị giao bước chạy (`Model & Effort Resolver` — `AAH-C04`):** Bridge đối chiếu yêu cầu của bước đó với danh sách `available_models` và `available_efforts` (`thought_level`) thật mà phiên `agy acp` của Slot đó báo về:
       - Chọn model phù hợp nhất trong các model khả dụng của AGY (ưu tiên model nhanh/tiết kiệm cho khảo sát & sửa đơn giản `CX1`; model mạnh/suy luận sâu cho kiến trúc, sửa phức tạp, kiểm định rủi ro cao `CX3–CX4`).
       - Chọn **Mức suy luận tối thiểu đủ dùng (`Minimum Sufficient Effort` — `II.7`)**: `Thấp (low)` cho `CX1`, `Trung bình (medium)` cho `CX2`, `Cao (high)` cho `CX3–CX4`.
       - Tự động gọi `session/set_config_option` (`model` và `thought_level`) trên phiên AGY đó trước khi gửi prompt và xác nhận trạng thái thực tế runtime trả về (`ADC08`).
     - **Khi vào vòng Sửa bài (`Revision` — `II.7` & `II.11`):** Lần sửa đầu giữ nguyên mức suy luận + cung cấp bằng chứng lỗi cụ thể (*Resolve Information Before Increasing Effort*); nếu thất bại lặp lại do thiếu chiều sâu suy luận (`FA01`), tự động nâng 1 bậc `Effort` (hoặc nâng hạng model trong giới hạn cho phép) tại điểm dừng an toàn.
     - **Khi Chat trực tiếp (Free Chat) ngoài Workflow:** Áp mức nền tiết kiệm mặc định theo đặc thù Slot (`Hydrogen`: `low/medium`, `Neon`: `medium`, `Carbon`: `medium`, `Flexible`: `low`) mà không bắt chỉnh tay.
   - **Hiển thị minh bạch (`RT-R43`):** Hiển thị rõ **`Tên Agent · Model · Mức suy luận (Effort) · Độ phức tạp`** ở cả 3 nơi: **Thẻ Kế hoạch** trong `Interaction`, **Node bước chạy** trên `Workflows`, và **cột `Inspector` bên phải**.

### 3.2. Quyết định về Hệ thống Tiếng Việt 3 Lớp & Phiên AGY Dịch thuật Siêu nhẹ Độc lập

1. **Lớp 1 — Giao diện & Thông báo Hệ thống Tiếng Việt 100% (`0ms`, `0 token`):**
   - Đặt **`Tiếng Việt`** làm ngôn ngữ mặc định thực sự của toàn bộ ứng dụng (vẫn có thể đổi lại `English` trong `Cài đặt -> Chung` nếu muốn).
   - Việt hóa rõ ràng, tự nhiên, nhất quán toàn bộ: Thanh tiêu đề, Cột điều hướng trái, Thanh trạng thái dưới, 5 trang chính, 9 mục Cài đặt, Cột `Inspector` phải, các nhãn trạng thái (`Sẵn sàng`, `Đang chạy`, `Tạm dừng`, ` Đã hoàn thành`...), 7 cổng kiểm tra bàn giao (`HG-01..07`) và mọi thông báo quyền/lỗi của Rust. (Giữ nguyên các thuật ngữ tên riêng/mã định danh chuẩn như `Codex`, `Hydrogen`, `Neon`, `Carbon`, `Flexible`, `Git`, `SQLite`, `VCP`, đường dẫn file).
2. **Lớp 2 — Đầu ra Tiếng Việt Trực tiếp từ 5 Agent (`0 lượt gọi AI trung gian`):**
   - Khi ứng dụng đang ở chế độ `Tiếng Việt`, mọi gói prompt lập kế hoạch và giao việc điều phối (`Plan Mode`, `Survey`, `Implement`, `Verify`, `Technical Review`) đều đính kèm chỉ dẫn ngôn ngữ ngắn gọn: yêu cầu Agent viết toàn bộ phần phân tích, tên kế hoạch, mục tiêu, các bước thực hiện, bằng chứng kiểm tra và kết luận cho người dùng **trực tiếp bằng Tiếng Việt dễ hiểu** (chỉ giữ nguyên tên file/hàm/lệnh code và dòng chốt máy đọc `VERDICT: APPROVE | PASS | REVISE | FAIL`).
3. **Lớp 3 — Tiện ích Phiên AGY Siêu nhẹ Độc lập chuyên Dịch thuật theo yêu cầu (`Sidecar On-Demand Translator`):**
   - Tuân thủ nghiêm ngặt `X.4` & `X.5` (**không tạo Agent Slot thứ 6**, không cấp quyền đọc/ghi workspace, không can dự vào Workflow/Governance/Ngân sách `5/5/3/3/2`).
   - Cài đặt thành một **kết nối tiện ích `agy acp` siêu nhẹ khởi tạo lười (lazy)**:
     - Chỉ bật lên khi người dùng bấm nút **`🌐 Dịch sang Tiếng Việt`** trên một tin nhắn tiếng Anh cũ (ví dụ lịch sử phiên cũ) hoặc một đoạn log/thông báo lỗi tiếng Anh từ công cụ bên ngoài.
     - Tự động chọn model nhẹ/nhanh nhất khả dụng trên AGY + mức `thought_level = low`, chạy trong thư mục tạm rỗng không gắn quyền dự án.
     - Bản dịch Tiếng Việt trả về được **lưu bền vững vào SQLite** gắn với tin nhắn/log đó (bấm 1 lần là lần sau mở lại app có sẵn ngay, có nút ẩn/hiện bản gốc tiếng Anh để đối chiếu khi cần, không tốn lại token lần 2).
     - Tự động đóng tiến trình dịch nhàn rỗi sau một khoảng nghỉ ngắn (ví dụ 3–5 phút không bấm dịch) để giải phóng `0 MB` RAM nền.

---

## 4. Lộ trình Triển khai 3 Chặng Hoàn thiện (Từ Gốc đến Đóng gói)

### CHẶNG 1 — Việt hóa Toàn diện + Xóa Cấu hình Thủ công V1 & Lắp Bộ Định tuyến Tự động (`Phase 1–5 Alignment`)
- **Mục tiêu:** Giải quyết dứt điểm rào cản ngôn ngữ và cơ chế tự động chọn `Model + Effort + Role`, dọn sạch bóng dáng V1 trên UI/Runtime.
- **Hạng mục triển khai:**
  1. Hệ thống ngôn ngữ `Tiếng Việt` (mặc định) / `English` xuyên suốt toàn bộ file `.slint` và chuỗi chiếu từ Rust (`main.rs`, `governance`, `orchestration`, `runtime`).
  2. Chỉ dẫn xuất Tiếng Việt trực tiếp trong toàn bộ gói prompt điều phối & lập kế hoạch của 5 Slot.
  3. Tiện ích **Sidecar AGY Translator siêu nhẹ** + nút **`🌐 Dịch sang Tiếng Việt`** trên bong bóng chat / log + lưu cache bản dịch vào SQLite + tự tắt khi nhàn rỗi.
  4. Gỡ bỏ toàn bộ dropdown chọn tay `Model / Effort / Role / Provider` ở trang `Agents` & `Settings -> Agents`; khóa `Slot 5 · Flexible` đúng chuẩn `AGY ACP`; hiển thị nhãn trạng thái cấu hình tự động chỉ đọc.
  5. Mở rộng `WorkflowPlanProposal`, `TaskAssignment`, `RuntimeOperation` và `Model & Effort Resolver` để tự động tính toán, xác thực và áp `Model + Effort (thought_level)` theo từng bước + tự nâng bậc có kiểm soát khi sửa lỗi suy luận; hiển thị rõ `Model + Mức suy luận + Độ phức tạp` trên `Plan Card`, `Workflows` và `Inspector`.

### CHẶNG 2 — Tối ưu Ngữ cảnh Tiết kiệm Token, Kế hoạch Đa Task & Khóa VCP `SHA-256` (`Phase 6–8 Completion`)
- **Mục tiêu:** Đạt chuẩn tiết kiệm token và độ chặt chẽ chất lượng của `Module III`, `Module V`, `Module VI` và `VCP`.
- **Hạng mục triển khai:**
  1. **Context Assembly (`V.8`):** Phân biệt `Full Assembly` (giao mới) và `Delta Assembly` (giao sửa/tiếp nối trên cùng phiên hợp lệ — chỉ gửi lỗi phát hiện + diff mới, không lặp lại toàn bộ mô tả dài).
  2. **Blind-first Independent Review (`V.8 CAP-R37`, `VI.8`, `VIII.6 AAH-P14`):** Khi giao bước kiểm định cho `Carbon` (hoặc Verifier độc lập), chỉ truyền **Yêu cầu gốc + Tiêu chí nghiệm thu + Danh sách file & Diff thực tế trên đĩa**, loại bỏ lời tự nhận xét của Executor để đảm bảo kiểm định khách quan và ngắn gọn.
  3. **Multi-Task Workflow Plan (`III.5`, `III.7`, `X.9`):** Cho phép thẻ Kế hoạch của Codex tách yêu cầu lớn thành danh sách `1..N` Task có thứ tự phụ thuộc (`T01 -> T02 -> T03`), hiển thị và chạy tuần tự trọn vẹn trên `Workflows`.
  4. **Bền vững hóa `Artifacts` & Khóa `VCP SHA-256` (`VI.9`, `VET-P01–26`, `X.8`):** Lưu bản ghi `Artifacts` bền vững vào SQLite/file; gắn mã băm `SHA-256` của từng file trong `target_paths` vào bằng chứng kiểm định để chặn commit nếu file bị sửa trái phép sau bước review.

### CHẶNG 3 — Kiểm thử Tích hợp Toàn trình, Dọn dẹp & Đóng gói Bản Portable Cá nhân (`Phase 9–10 Release`)
- **Mục tiêu:** Đảm bảo ứng dụng chạy mượt, nhẹ, không rò rỉ tiến trình và sẵn sàng sử dụng hằng ngày lâu dài.
- **Hạng mục triển khai:**
  1. Thêm nút tiện ích trong `Cài đặt -> Nâng cao` cho phép **Dọn sạch các Workflow/Task thử nghiệm cũ đã hủy hoặc hoàn tất** (giữ nguyên kết nối phiên, yêu thích và cài đặt) để workspace của người dùng luôn sạch gọn.
  2. Kiểm thử tích hợp End-to-End toàn bộ các nhánh (lập kế hoạch, chạy tự động, vòng sửa lỗi + nâng effort, tạm dừng/tiếp tục, hết quota, thu hồi tiến trình con khi tắt app, dịch tiếng Việt, VCP commit).
  3. Xuất gói **Portable Windows 11 x64** hoàn chỉnh (`X.19`) kèm hướng dẫn sử dụng tiếng Việt ngắn gọn.

---

## 5. Bảng Chỉ mục Truy xuất Tài liệu Chọn lọc (Selective Retrieval Index)

> **Quy tắc tiết kiệm ngữ cảnh cho mọi Agent (`DEC-149`):** Khi triển khai hoặc kiểm định từng hạng mục, **đọc file kế hoạch này trước**, sau đó **chỉ đọc đúng các file nguồn được chỉ mục tương ứng với hạng mục đang làm** trong bảng dưới đây (không nạp tràn lan toàn bộ 150 file nghiên cứu vào cùng một lượt).

| Chủ đề / Hạng mục cần tra cứu | Đường dẫn file nguồn chính xác trong `docs/v2/` | Nội dung cốt lõi cần đối chiếu |
|---|---|---|
| **1. Vai trò 5 Slot & Cấp phát quyền** | `docs/v2/research/more-sources/01-agent-roles.md`<br>`docs/v2/research/10-sources/X.5/10.05-persistent-agent-slots-session-management.md` (`§7`, `§18`, `§28`) | `PAS01–PAS05`, `Codex Sol/Low` cố định, 4 Slot AGY (`Neon`, `Hydrogen`, `Carbon`, `Flexible`), chính sách xóa ngữ cảnh bắt buộc của `Flexible` (`FSR01–16`). |
| **2. Tự động chọn `Model + Effort + Role` & Nâng bậc khi lỗi** | `docs/v2/research/more-sources/02-agent-routing.md` (`II.2`, `II.5–II.8`, `II.11–II.12`)<br>`docs/v2/research/more-sources/08.06-autonomous-agent-assignment-handoff.md` (`ASC`, `AAH-C04`, `AAH-P05`, `AAH-R04..R12`) | Thang độ phức tạp `CX1..CX4`, rủi ro `RK0..RK5`, `Minimum Sufficient Effort`, `Resolve Information Before Increasing Effort`, `FA01..FA08`, `RT-R01..R46`. |
| **3. Phân rã Kế hoạch (`1..N` Tasks) & Phê duyệt Kế hoạch** | `docs/v2/research/more-sources/03.05-task-decomposition.md`<br>`docs/v2/research/more-sources/03.06-task-specification.md`<br>`docs/v2/research/more-sources/03.11-plan-approval.md`<br>`docs/v2/research/10-sources/X.9/10.09-workflow-coordination-contracts.md` | Phân biệt `Workflow -> Task -> Assignment`, `Minimum Sufficient Decomposition`, đồ thị phụ thuộc tuần tự, hợp đồng chuyển trạng thái Workflow. |
| **4. Vòng đời Task, Nghiệm thu kép & Ngân sách `5/5/3/3/2`** | `docs/v2/research/more-sources/04.02-task-state-machine.md`<br>`docs/v2/research/more-sources/04.04-task-assignment-dispatch.md`<br>`docs/v2/research/more-sources/04.08-task-revision-reexecution.md`<br>`docs/v2/research/more-sources/04.09-task-acceptance-completion.md`<br>`docs/v2/research/10-sources/X.6/10.06-execution-runtime-operation-coordination.md` | Khóa ghi `Single Writer`, cổng `Reassessment (2)` sau 2 lần sửa trượt liên tiếp, tách biệt `Codex Technical Acceptance` ≠ `User Acceptance` ≠ `Completed`. |
| **5. Lắp ghép Ngữ cảnh `Full vs Delta` & `Blind-first Review`** | `docs/v2/research/more-sources/05.07-context-retrieval-selection.md`<br>`docs/v2/research/more-sources/05.08-context-assembly-prompt-injection.md`<br>`docs/v2/research/more-sources/05.09-context-budget-optimization.md`<br>`docs/v2/research/more-sources/05.11-context-handoff-transfer.md` | `PAM01` (Full) vs `PAM02` (Delta), `Reference-first delivery`, `CAP-P15` / `CAP-R37` (loại bỏ tự đánh giá của Executor khi kiểm định độc lập). |
| **6. Kiểm định Độc lập, Bằng chứng `SHA-256` & VCP Local Commit** | `docs/v2/research/more-sources/06.08-independent-verification-cross-validation.md`<br>`docs/v2/research/more-sources/06.09-verification-evidence-traceability.md`<br>`docs/v2/research/more-sources/06.14-verified-code-preservation-integration.md`<br>`docs/v2/research/more-sources/bridge-v2-verified-code-preservation-addendum.md`<br>`docs/v2/research/more-sources/09.10-git-verified-code-preservation-rules.md` | Không tự chứng nhận (`DEC-024`), ràng buộc `VerificationReference` với file & digest (`VET-P01–26`), chỉ stage/commit đúng `target_paths`, cấm `git push`/rollback phá hủy. |
| **7. Quản trị Quyền, Phê duyệt có điều kiện & Cô lập Rule thật** | `docs/v2/research/09-agent-rules.md`<br>`docs/v2/research/more-sources/07.11-supervisor-user-approval-workflows.md`<br>`docs/v2/research/10-sources/X.17/10.17-security-enforcement.md`<br>`docs/v2/verification/batch-a-original-ui-alignment/pre-batch-a-rule-baseline.json` | 4 tầng quyền `DA0..DA3`, ưu tiên `Deny`, phê duyệt có phạm vi (`Once/Assignment/Task/Workflow`, không `Always`), giữ nguyên 100% mã băm 46 file rule hệ thống (`DEC-144`). |
| **8. Giao diện, Điều khiển Người dùng, Cấu hình Tiếng Việt & Đóng gói** | `docs/v2/research/10-sources/X.11/10.11-user-interaction-flow.md`<br>`docs/v2/research/10-sources/X.12/10.12-ui-layout.md`<br>`docs/v2/research/10-sources/X.13/10.13-user-control-mechanisms.md`<br>`docs/v2/research/10-sources/X.14/10.14-configuration-structure.md`<br>`docs/v2/research/10-sources/X.18/10.18-recovery-mechanisms.md`<br>`docs/v2/research/10-sources/X.19/10.19-packaging-distribution.md`<br>`docs/v2/research/10-sources/X.22/10.22-final-unified-architecture.md` | Luồng hội thoại, bố cục 5 trang, `Pause/Resume/Cancel` bền vững qua khởi động lại, cấu hình `language: vi`, thu hồi tiến trình & đóng gói Portable Windows 11 x64 (`DIR01–DIR10`). |

---

## 6. Trạng thái Hiện tại & Hồ sơ Hoàn tất 3 Chặng

- **Bản kế hoạch tổng thể này:** `ĐÃ HOÀN TẤT TOÀN BỘ 3 CHẶNG (PHASE 1–10)` (`2026-12-13`).
- **Chặng 1 (`Phase 1–5 V2 Alignment`):** `ĐÃ NGHIỆM THU BỞI PRODUCT AUTHORITY` (`84/84` tests pass — `docs/v2/verification/stage-01-v2-alignment/`).
- **Chặng 2 (`Phase 6–8 Completion`):** `ĐÃ KIỂM ĐỊNH ĐỘC LẬP & THỬ NGHIỆM THỰC TẾ` (`89/89` tests pass — `docs/v2/verification/stage-02-context-multitask-vcp/`).
- **Chặng 3, 3.1 & 3.2 (`Phase 9–10 Final Release` + 5 Bất biến Thiết yếu + Đa kế hoạch `.bridge/`, Thông báo Âm thanh/Toast & Theo dõi Quota `5h`/`Tuần`):** `ĐÃ KIỂM ĐỊNH ĐỘC LẬP & ĐÓNG GÓI PORTABLE HOÀN CHỈNH` (`97/97` tests pass, `0` warnings, SQLite Schema `v9`, gói Portable tại `v2/dist/Bridge-V2-0.2.0-windows-x64/` & `.zip` — `docs/v2/verification/stage-03-e2e-and-portable-release/`).
- **Bước cuối:** Product Authority sử dụng và nghiệm thu thực tế trên ứng dụng Portable `Bridge-V2-0.2.0-windows-x64`.
