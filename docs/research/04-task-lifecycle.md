# IV — Task Lifecycle

**Trạng thái:** Approved **12/12 tiểu mục** (`IV.1`–`IV.12`), kiến trúc chốt: **Bounded Adaptive Deterministic-first Unified Lifecycle Coordination**.  
**Nguồn gốc:** Tổng hợp từ 12 tài liệu nghiên cứu đã duyệt tại `C:\Users\ADMIN\Downloads\04.01-*.md`..`04.12-*.md` (tài liệu gốc giữ nguyên vai trò nguồn chuẩn chi tiết cho mọi policy, rule, schema, classification và ví dụ).  
**Phạm vi tài liệu:** Tài liệu nghiên cứu đã tổng hợp, **không phải** đặc tả implementation cuối cùng hay quyền sửa source code. Theo định hướng ứng dụng desktop **cá nhân** (KISS, YAGNI, Practical-first, Minimum sufficient architecture), 6 trách nhiệm điều phối logic ở `IV.12` **không** đòi hỏi tách thành 6 service hay process độc lập.

---

## 1. Kiến trúc tổng thể & Phân vai

- **User:** Quyền tối hậu đối với mục tiêu, phạm vi, ủy quyền, ngân sách và nghiệm thu sản phẩm (`User Acceptance`).
- **Codex (Chief Supervisor, Sol Low cố định):** Quyền quyết định kỹ thuật được ủy quyền và nghiệm thu kỹ thuật (`Technical Acceptance`); không tự sửa source hay thay thế User Acceptance.
- **Bridge (Central Lifecycle Coordinator):** Điều phối vòng đời tất định (`deterministic-first`), sở hữu trạng thái được bảo vệ (`Guarded State Ownership`), thực thi cổng/ngân sách/khóa, lưu checkpoint và phục hồi; **không** thay thế phán đoán kỹ thuật ngữ nghĩa bằng suy diễn tất định thiếu căn cứ.
- **AGY Agents (Neon, Hydrogen, Carbon, Flexible Slot):** Thực hiện chuyên môn có giới hạn (triển khai, nghiên cứu, kiểm thử, review, chẩn đoán); không tự phê duyệt công việc của mình.
- **Evidence:** Cơ sở xác thực bắt buộc cho mọi bước kiểm định và nghiệm thu.

---

## 2. Mục lục 12 tiểu mục (`IV.1` – `IV.12`)

| Tiểu mục | Chủ đề | Tóm tắt quyết định & cơ chế cốt lõi | Nguồn gốc (`C:\Users\ADMIN\Downloads\`) |
|---|---|---|---|
| **IV.1** | Task Lifecycle Architecture | Vượt qua mô hình thô `Pending → Running → Completed`; tách 4 thực thể **Task / Assignment / Attempt / Runtime Execution**; task không thuộc sở hữu cố định của agent; Identity Model rõ ràng. | `04.01-task-lifecycle-architecture.md` |
| **IV.2** | Task State Machine | Tách riêng state machine cho **Task**, **Assignment**, **Attempt** và **Runtime**; reason codes chuẩn hóa; chuyển trạng thái có bảo vệ. | `04.02-task-state-machine.md` |
| **IV.3** | Task Readiness & Eligibility | Phân biệt 4 mức: **Task Readiness**, **Assignment Eligibility**, **Dispatch Eligibility** và **Runtime Permission**; Hard Gates vs Soft Preferences; Authorization Gates. | `04.03-task-readiness-eligibility.md` |
| **IV.4** | Task Assignment & Dispatch | Ranh giới thực thể Assignment vs Dispatch; phân loại Assignment; Minimum Sufficient Assignment; tương quan Dispatch (`dispatch correlation`). | `04.04-task-assignment-dispatch.md` |
| **IV.5** | Task Execution & Monitoring | Giám sát thực thi không xâm lấn; observability & signals; monitoring depth; liveness & timeout mà không suy diễn sai runtime đã dừng. | `04.05-task-execution-monitoring.md` |
| **IV.6** | Task Result & Evidence | Result contract; tách **Agent Report / Claim** khỏi **Evidence**; phân loại bằng chứng thực thi thực tế; truy xuất, phát hiện xung đột, vô hiệu hóa (`invalidation`) và tái sử dụng có điều kiện. | `04.06-task-result-evidence.md` |
| **IV.7** | Task Verification & Review | Kiểm định dựa trên bằng chứng; cổng kiểm định; vai trò & tính độc lập của Reviewer / Secondary Reviewer; Verification Plan. | `04.07-task-verification-review.md` |
| **IV.8** | Task Revision & Re-execution | Phân biệt **Retry / Resume / Revision / Re-execution / Rerouting / Replanning / Recovery**; điều phối vòng sửa; **Shared Implementation Revision Budget (5)** và đánh giá lại bắt buộc sau **2 lần sửa tương tự thất bại**. | `04.08-task-revision-reexecution.md` |
| **IV.9** | Task Acceptance & Completion | Tách **ACCEPTED** khỏi **COMPLETED** và **Technical Acceptance** khỏi **User Acceptance**; cổng hoàn tất & transaction; giải phóng dependency chỉ sau khi đạt chuẩn hợp lệ (không dựa chỉ vào Executor `SUCCESS`). | `04.09-task-acceptance-completion.md` |
| **IV.10** | Task Failure, Blocking & Cancellation | Phân loại lỗi/chặn/hủy; tách **BLOCKED / SUSPENDED / FAILED / CANCELLED / SUPERSEDED**; routing xử lý; tách quota exhaustion khỏi revision budget; cô lập lỗi & lan truyền dependency. | `04.10-task-failure-blocking-cancellation.md` |
| **IV.11** | Task Checkpoint & Recovery | Schema checkpoint & ranh giới lưu bền vững; phân loại & pipeline phục hồi; phục hồi phiên native; đối chiếu runtime (`runtime reconciliation`), child processes & khóa; không replay mù các thao tác ngoài chưa rõ. | `04.11-task-checkpoint-recovery.md` |
| **IV.12** | Unified Task Lifecycle Coordination | **Central Lifecycle Coordinator** hợp nhất: Command/Event Processing, Guarded State Ownership, Unified Next Action Resolution, Dependency-aware Scheduling, Adaptive Routing, Autonomous Loop, Authority & Shared Budget Enforcement, Conditional Codex Invocation, Verification/Revision, Acceptance/Completion, Failure Isolation, Reconciled Recovery, Workflow Finalization. | `04.12-unified-task-lifecycle-coordination.md` |

---

## 3. Các phân biệt khái niệm bắt buộc (Semantic Distinctions)

1. **Thực thể thực thi:** `Task` (đơn vị công việc kế hoạch) ≠ `Assignment` (lần giao cho một vai trò/agent) ≠ `Attempt` (lần thử kỹ thuật trong assignment) ≠ `Runtime Operation` (tiến trình/turn thực tế ở Codex hoặc AGY).
2. **Tính sẵn sàng & hợp lệ:** `Task Readiness` (đủ điều kiện kế hoạch/dependency) ≠ `Assignment Eligibility` (đủ điều kiện chọn agent/slot) ≠ `Dispatch Eligibility` (an toàn để gửi lệnh thực tế lúc này).
3. **Báo cáo & Nghiệm thu:** `Agent Report` / `Claim` (tự khai của agent) ≠ `Evidence` (bằng chứng kiểm chứng được) ≠ `Verification` (kiểm định độc lập) ≠ `Acceptance` (phê duyệt).
4. **Trạng thái kết thúc:** `ACCEPTED` (đã được chấp nhận về mặt tiêu chí) ≠ `COMPLETED` (đã qua cổng hoàn tất, cập nhật dependency/checkpoint/cleanup sạch); `Technical Acceptance` (Codex) ≠ `User Acceptance` (User).
5. **Hành động phục hồi & sửa lỗi:** `Retry` (thử lại lỗi vận chuyển cùng yêu cầu) ≠ `Resume` (tiếp tục phiên/lượt đang tạm dừng) ≠ `Revision` (sửa theo finding review) ≠ `Re-execution` (chạy lại bước thực thi) ≠ `Rerouting` (đổi vai trò/slot theo chính sách) ≠ `Replanning` (sửa cấu trúc kế hoạch) ≠ `Recovery` (khôi phục sau sự cố/restart).
6. **Trạng thái dừng/loại bỏ:** `BLOCKED` (chờ điều kiện/phụ thuộc/quyết định ngoài) ≠ `SUSPENDED` (tạm dừng chủ động hoặc chờ quota) ≠ `FAILED` (thất bại không tự phục hồi) ≠ `CANCELLED` (bị hủy có kiểm soát) ≠ `SUPERSEDED` (bị thay thế bởi phiên bản kế hoạch/task mới).
7. **Tính hiệu lực theo thời gian:** `Historical Completion` (từng hoàn tất trong quá khứ) ≠ `Current Validity` (còn hiệu lực với baseline/evidence hiện tại hay đã bị invalidate).

---

## 4. Bất biến kiến trúc bắt buộc (20 Invariants) & Ngân sách

- **20 Bất biến bảo toàn:** (1) Sequential Agent Execution, (2) Single Writer Protection, (3) Deterministic-first Coordination, (4) Evidence-driven Verification, (5) Explicit Authority Enforcement, (6) Minimum Sufficient Role Chain, (7) Shared Implementation Revision Budget, (8) Mandatory Reassessment sau 2 lần sửa tương tự thất bại, (9) Native Codex thread & AGY session preservation, (10) Không blind replay thao tác ngoài chưa rõ, (11) Không tự động rollback source, (12) Không implicit technical acceptance, (13) Không implicit user acceptance, (14) Không mở rộng scope trái phép, (15) Không hạ cấp acceptance criteria bắt buộc, (16) Không reset ngân sách bằng đổi agent/model/tách task/restart/replan cùng gốc, (17) Không mở khóa dependency chỉ từ Executor `SUCCESS`, (18) Không dispatch chồng khi an toàn runtime còn `Uncertain`, (19) Không gọi AI thừa, (20) Không dựng hạ tầng enterprise thừa (microservices, Kafka/RabbitMQ, Kubernetes, full event sourcing, internal benchmarking platform).
- **Ngân sách tách biệt (không gộp chung):**
  - Planning revision budget: `5`
  - Shared implementation revision budget: `5`
  - Dynamic structural replanning budget: `3` (trong phạm vi duyệt)
  - Transport retry budget: `3` (theo chính sách đã duyệt)
  - Bảo toàn ngữ nghĩa reservation / consumption / release / reconciliation; hết quota **không** tự trừ implementation revision budget.

---

## 5. Truy xuất nguồn gốc (Source Traceability & SHA-256)

| File nguồn (`C:\Users\ADMIN\Downloads\`) | Kích thước (bytes) | SHA-256 |
|---|---:|---|
| `04.01-task-lifecycle-architecture.md` | 15,449 | `887683954FA70C323FCC5CD5DF468292044C4A3060207998924260D4A0A8325F` |
| `04.02-task-state-machine.md` | 17,452 | `5424E633E1CC1D7870D1383C7E58A2427517F610CE3352808F8E0AA909BC634A` |
| `04.03-task-readiness-eligibility.md` | 17,719 | `1873AC642CCBAC166FDA42C5AC9776322AC61D8CAE0BEBAB77FFCF81D7819C48` |
| `04.04-task-assignment-dispatch.md` | 18,902 | `0D5D013B00D692BC5876D4E2F61FD7CDDEAA33C1866CECE73564F8794123A511` |
| `04.05-task-execution-monitoring.md` | 18,461 | `DC66D1EC67AD85B1C379A26BCD9FE3BE2313FB4BB15BD53A00FCA21CBE45447E` |
| `04.06-task-result-evidence.md` | 20,615 | `F9EB5EBE2A0BEE4A0BC1FF448A7059D7F32A5F1B65F55B3C7A8A229EEB27B979` |
| `04.07-task-verification-review.md` | 14,665 | `AABFA338B8E318079E7CEE78AB944641139D59A25950D9C680307C95ECDE52CE` |
| `04.08-task-revision-reexecution.md` | 24,134 | `1AC622AE78FAEF56F0AE2AB5DFED16B1849AAF1119C4E39FEABFDD9B7F7FB41C` |
| `04.09-task-acceptance-completion.md` | 20,742 | `0E735BD9A97F05D25B70DCD4720726F370F3A98513200E020064CFFBBFEB5237` |
| `04.10-task-failure-blocking-cancellation.md` | 23,792 | `24C84FA2A07328A0D9C97B63866A14EB2E334A0C1BA323B8AB2B79A09B2CF175` |
| `04.11-task-checkpoint-recovery.md` | 22,256 | `93B4FD9544B0061667DECCAD41869248702AE318994EE560782D239AC2BF931D` |
| `04.12-unified-task-lifecycle-coordination.md` | 23,407 | `5EF4A265267B4E1E3A84F94822D9C8E32DF878C47AD6846BC9225FA7248986F2` |


---

## 6. Verified Incremental Code Preservation Policy (VCP Amendment — Approved)

### 6.1. Tích hợp theo tiểu mục (`IV.1` – `IV.12`)
- **IV.1–IV.3:** Giữ nguyên kiến trúc vòng đời và state machine (không thêm task state thừa); coi bảo toàn code là một thao tác vòng đời; đánh giá commit readiness và thẩm quyền khi áp dụng.
- **IV.4–IV.6:** Giữ nguyên lệnh cấm Git đối với agent (`IV.4`, `IV.6 RE-R22` cho evidence collector); `IV.5` chỉ cho phép Bridge handler dưới VCP; ghi nhận Git `HEAD`, index và workspace baseline; gắn kết thay đổi đã kiểm chứng với bằng chứng và bảo toàn thay đổi của user.
- **IV.7–IV.8:** Bắt buộc kiểm định độc lập và kiểm định lại sau revision trước khi commit; chặn commit khi triển khai chưa hoàn tất hoặc thất bại; giữ regression checks và gắn kiểm định với đúng commit candidate.
- **IV.9 (Boundary-closing flow):** Đối với task đóng một commit boundary đã duyệt:  
  `Technical Acceptance → Commit Eligibility → Scoped Staging → Local Commit → Post-commit Verification → Completion`  
  (Task không có nghĩa vụ commit giữ nguyên luồng hoàn tất cũ; `Technical Acceptance` vẫn tách biệt khỏi `User Acceptance`).
- **IV.10–IV.11:** Nếu thực thi commit thất bại, bảo toàn code đã nghiệm thu và ghi nhận trạng thái bảo toàn đang chờ (`pending`); đối chiếu `HEAD`/history/index và operation record trước khi retry khi crash (`IV.10 FB-R51`, `IV.11 CR-R41` chỉ cho phép reconciliation và local commit mới hợp lệ); cấm duplicate commit, cấm viết lại lịch sử và cấm tự động rollback source.
- **IV.12:** Tích hợp xử lý commit vào `Central Lifecycle Coordinator` hiện có; không tạo hệ thống quản lý Git enterprise riêng.

### 6.2. 12 Cổng điều kiện Commit (`Commit Eligibility Gates`) & Quy trình Staging An toàn
- **12 Cổng bắt buộc:** (1) Boundary đã duyệt & đang hoạt động, (2) Ủy quyền local commit hợp lệ, (3) Hành vi đúng đã kiểm chứng, (4) Đạt acceptance criteria bắt buộc, (5) Hoàn tất kiểm định độc lập, (6) Technical acceptance hợp lệ, (7) Không còn blocking findings, (8) Bằng chứng hiện tại khớp candidate, (9) Đạt scope & regression checks, (10) Không lẫn thay đổi ngoài phạm vi của user, (11) Runtime & workspace an toàn, (12) Nội dung staged khớp chính xác và re-validate authorization + `HEAD` ngay trước commit (không lấy build success thay cho functional verification).
- **Quy trình 11 bước an toàn:** (1) Xác định `HEAD` & baseline → (2) Xác định thay đổi logic đã kiểm chứng → (3) Kiểm tra staged/unstaged hiện có → (4) Bảo toàn thay đổi của user → (5) Stage đúng candidate được ủy quyền (cấm `git add .` và `git commit -a`; chặn nếu không thể cô lập sạch) → (6) Kiểm tra exact staged diff → (7) Lưu operation intent → (8) Tạo local commit (không âm thầm bypass hook bắt buộc; kiểm tra side effects) → (9) Xác minh commit hash, parent, tree → (10) Lưu commit evidence (`hash`, `parent`, `boundary`, `task versions`, `acceptance`, `evidence`, `changed-resource refs`, `authorization`, `outcome`, `timestamp`) → (11) Hoàn tất nghĩa vụ vòng đời (không tạo empty commit).

### 6.3. Phục hồi Commit (`Commit Recovery`) & Ngân sách
- Khi crash lúc commit: khôi phục operation record, kiểm tra `HEAD`/history/index/workspace để xác định commit đã được tạo hay chưa trước khi retry; không tạo commit trùng, không viết lại lịch sử. Lỗi transport/persistence khi commit **không** trừ `Shared Implementation Revision Budget (5)` và không reset ngân sách.