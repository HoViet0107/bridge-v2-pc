# III — Planning System

**Trạng thái:** Approved **14/14 tiểu mục**, phương án **Option C** cho toàn bộ III.1–III.14.  
**Nguồn gốc:** Tổng hợp từ 14 tài liệu nghiên cứu đã duyệt tại `C:\Users\ADMIN\Downloads\03.01-*.md`..`03.14-*.md` (tài liệu gốc giữ nguyên vai trò nguồn chuẩn chi tiết cho mọi policy, rule, phân loại và ví dụ).  
**Phạm vi tài liệu:** Đây là tài liệu nghiên cứu đã tổng hợp, **không phải** đặc tả implementation cuối cùng hay quyền sửa source code. Theo định hướng phát triển ứng dụng desktop cá nhân (KISS / YAGNI / Minimum Sufficient Architecture), các ranh giới logic dưới đây **không** tự động đòi hỏi tách thành class, service, bảng DB hay module vật lý riêng biệt.

---

## 1. Kiến trúc tổng thể & Định hướng phát triển cá nhân

- **Vị trí trong Bridge V2:** Planning System (Phase III) nằm giữa Agent Roles (Phase I) và Agent Routing (Phase II), chuyển hóa yêu cầu của người dùng thành kế hoạch có phiên bản, được kiểm định độc lập và được kích hoạt có kiểm soát trước khi bước vào Task Lifecycle (Phase IV).
- **Định hướng phát triển ứng dụng cá nhân:** Bridge V2 là ứng dụng desktop dùng cho **cá nhân**, không phải sản phẩm enterprise, SaaS thương mại hay multi-tenant. Thứ tự ưu tiên: (1) Đúng yêu cầu chủ sở hữu, (2) Dễ dùng thực tế, (3) Ra sản phẩm chạy được nhanh, (4) Tự động hóa tin cậy, (5) Tiết kiệm tài nguyên, (6) Dễ bảo trì.
- **Nguyên tắc kỹ thuật áp dụng:** KISS, YAGNI, Practical-first, Minimum sufficient architecture, Minimum sufficient verification, Evolutionary redesign, và Selective reuse hạ tầng đang chạy tốt.

---

## 2. Mục lục 14 tiểu mục (III.1 – III.14)

| Tiểu mục | Chủ đề | Phương án | Tóm tắt quyết định & cơ chế cốt lõi | Nguồn gốc (`C:\Users\ADMIN\Downloads\`) |
|---|---|---|---|---|
| **III.1** | Planning Architecture | Option C | **Bounded Adaptive Planning**: tách Planning Mode và Execution Mode; Planning Depth (`PD0`–`PD3`) thích ứng; Progressive Planning; tách biệt phê duyệt kỹ thuật và phê duyệt người dùng; Minimum Sufficient Planning. | `03.01-planning-architecture.md` |
| **III.2** | Requirement Analysis | Option C | Phân loại yêu cầu (`REQ-*`), Requirement Baseline có phiên bản, làm rõ dựa trên bằng chứng (`evidence-driven clarification`), truy xuất nguồn gốc (`traceability`), suy diễn yêu cầu có giới hạn (`bounded requirement derivation`), tách Requirement khỏi Solution. | `03.02-requirement-analysis.md` |
| **III.3** | Goal & Scope Definition | Option C | Phân cấp mục tiêu (Goal Hierarchy) và Non-goal; phân loại Scope đa chiều; quyền ủy quyền có giới hạn (`delegated authority`); khóa ranh giới Scope và chặn mở rộng Scope trái phép. | `03.03-goal-and-scope-definition.md` |
| **III.4** | Project State Assessment | Option C | Đánh giá trạng thái dự án dựa trên bằng chứng; phân loại trạng thái triển khai; đánh giá tăng dần (`incremental assessment`); ưu tiên tái sử dụng có chọn lọc các thành phần đang hoạt động tốt. | `03.04-project-state-assessment.md` |
| **III.5** | Task Decomposition | Option C | **Adaptive Decomposition**: phân rã công việc theo độ mịn phù hợp (`task granularity`), bảo đảm độ phủ tích hợp (`integration coverage`), nhận thức trạng thái tri thức (`knowledge-state-aware`), Minimum Sufficient Decomposition. | `03.05-task-decomposition.md` |
| **III.6** | Task Specification | Option C | Đặc tả task có cấu trúc, độ sâu thích ứng (`adaptive specification depth`), gắn phiên bản (`version binding`), ngữ cảnh theo tham chiếu trước (`reference-first`), preconditions, constraints, deliverables và acceptance criteria. | `03.06-task-specification.md` |
| **III.7** | Dependency Management | Option C | Đồ thị phụ thuộc có phiên bản (`versioned dependency graph`), điều kiện thỏa mãn phụ thuộc, phụ thuộc có điều kiện, phát hiện chu trình (`cycle detection`), đánh giá tác động và thực thi bắt buộc thứ tự phụ thuộc. | `03.07-dependency-management.md` |
| **III.8** | Task Ordering & Prioritization | Option C | **Eligibility-first scheduling**: lập lịch theo tính hợp lệ trước, sắp xếp topo có ưu tiên (`priority-aware topological ordering`), lập lịch tất định (`deterministic scheduling`), thứ tự thích ứng và thực thi tuần tự (`Sequential Agent Execution`). | `03.08-task-ordering-prioritization.md` |
| **III.9** | Acceptance Criteria | Option C | Tiêu chí nghiệm thu dựa trên bằng chứng (`AC-001`.., `AC-L0`–`AC-L4`, `AC-P01`..), phân cấp độ mạnh bằng chứng, trạng thái đánh giá, độ phủ yêu cầu, yêu cầu kiểm chứng và vô hiệu hóa tiêu chí khi ngữ cảnh/artifact thay đổi. | `03.09-acceptance-criteria.md` |
| **III.10** | Plan Validation & Independent Review | Option C | **Hybrid Validation**: kiểm tra tất định của Bridge + Independent Review; độ sâu review thích ứng; structured findings; revalidation nhắm mục tiêu; Planning Revision Budget; phê duyệt kỹ thuật (tách khỏi User Approval). | `03.10-plan-validation-independent-review.md` |
| **III.11** | Plan Approval & Activation | Option C | Phê duyệt quy trình ủy quyền có giới hạn, gắn chặt phiên bản (`version-bound authorization`), tách biệt **Technical Approval**, **User Approval**, **Task Activation** và **Task Readiness**; cổng kích hoạt bắt buộc trước khi chạy tự động. | `03.11-plan-approval-activation.md` |
| **III.12** | Dynamic Replanning | Option C | Bảo vệ Baseline (`protected baselines`), tái lập kế hoạch có giới hạn (`bounded replanning`), đánh giá trigger, plan deltas, đánh giá tác động, bảo toàn công việc đã nghiệm thu (`accepted work preservation`), Dynamic Replanning Budget và chuyển tiếp kế hoạch an toàn. | `03.12-dynamic-replanning.md` |
| **III.13** | Plan Versioning & Persistence | Option C | Lưu trữ có phiên bản, bản đã commit bất biến (`immutable committed versions`), checkpoint bền vững, hạch toán ngân sách bền vững, định danh phiên (`session identity`), đối chiếu (`reconciliation`) và phục hồi an toàn (`safe recovery`). | `03.13-plan-versioning-persistence.md` |
| **III.14** | Planning Decision & Optimization | Option C | Quyết định lập kế hoạch hợp nhất, ưu tiên xử lý tất định (`deterministic-first`), độ sâu thích ứng, suy luận ưu tiên ủy quyền (`delegation-first`), gom nhóm quyết định (`decision batching`), lập kế hoạch có điều kiện, tái sử dụng bằng chứng, chống overplanning/underplanning. | `03.14-planning-decision-optimization.md` |

---

## 3. Phân quyền, Độc lập & Ranh giới Vòng đời (Cross-Phase Invariants)

- **Phân quyền (Authority Boundaries):**
  - **User:** giữ quyền tối hậu đối với mục tiêu kinh doanh/cá nhân, phạm vi đã duyệt và ranh giới ủy quyền. Im lặng hoặc vắng mặt **không** phải là phê duyệt.
  - **Codex (Chief Supervisor, Sol Low cố định):** giữ quyền quyết định kỹ thuật và phê duyệt kỹ thuật trong phạm vi ủy quyền; không tự mở rộng phạm vi ngoài quyền.
  - **AGY Agents (Neon, Hydrogen, Carbon, Flexible Slot):** thực hiện hoạt động chuyên môn có giới hạn; không tự phê duyệt công việc của mình ngoài thẩm quyền.
  - **Bridge:** điều phối tất định, kiểm tra schema/dependency/policy, lưu checkpoint và thực thi khóa.
- **Độc lập kiểm định (Agent Independence):**
  - Planner tự rà soát không thay thế Independent Review bắt buộc.
  - Agent triển khai không thể tự chứng nhận nghiệm thu độc lập.
  - Xóa ngữ cảnh (`/clear`) không xóa lịch sử tham gia; đổi model không tự động tạo tính độc lập; không bỏ review độc lập để tiết kiệm tài nguyên.
- **Thực thi & Phiên (Execution & Session Continuity):**
  - Giữ **Sequential Agent Execution** và **Single Writer**.
  - Không suy diễn runtime đã dừng chỉ từ thay đổi trạng thái nội bộ; không mở khóa khi hoạt động runtime còn `Uncertain`.
  - Giữ nguyên thread Codex đã chọn và định danh phiên AGY (Neon, Hydrogen, Carbon, Flexible Slot); không tự tạo phiên thay thế; không giả định khả năng phục hồi phiên đã được xác minh.
- **Tách biệt Phê duyệt & Kích hoạt:**
  - `Technical Approval` ≠ `User Approval` ≠ `Task Activation` ≠ `Task Readiness` ≠ `Runtime Permission` ≠ `User Acceptance`.
  - Tái sử dụng tri thức/bằng chứng cũ không tự động cấp quyền phê duyệt.

---

## 4. Ngữ nghĩa Ngân sách (Budget Consistency)

- Bảo toàn tách biệt các loại ngân sách đã duyệt:
  1. **Planning Revision Budget** (III.10)
  2. **Shared Implementation Revision Budget** (`maxRevisionRounds = 5`, Phase I/V1)
  3. **Dynamic Replanning Budget** (III.12)
  4. **Recovery Retry Budget** (`maxTransportRetries = 3` theo mỗi lần chuyển tiếp logic, V1/Phase I)
  5. **Research & Resource Budgets** + đánh giá lại sau các lỗi tương tự lặp lại.
- **Bất biến:** Không reset ngân sách bằng cách đổi `taskId`, phiên bản kế hoạch, phân công lại agent hay phân rã lại task; không gộp các loại ngân sách khác nhau khi chưa có quyết định thiết kế được duyệt.

---

## 5. Kết quả đối chiếu nhất quán & Điểm chưa chốt

- **Không có mâu thuẫn nội tại nghiêm trọng** giữa 14 tài liệu Phase III và các quyết định Phase I–II: các khái niệm lặp lại (như tách phê duyệt kỹ thuật vs người dùng, bảo toàn ngân sách, single writer) là bất biến xuyên suốt có chủ đích.
- **Điểm cần lưu ý / chưa chốt:**
  - Ngưỡng số học cụ thể cho `Planning Revision Budget` và `Dynamic Replanning Budget` đã duyệt ở cấp chính sách (III.10, III.12), nhưng giá trị mặc định cụ thể cần chốt ở giai đoạn đặc tả/cấu hình.
  - Các mục đã ghi nhận từ Phase I–II (`R0` delegated acceptance vs Codex acceptance; ngoại lệ đổi session ID khi `/clear`) vẫn giữ nguyên trạng thái chờ quyết định ở `DECISION_LOG.md`.
- **Technical Unknowns:** Toàn bộ các điểm chưa xác minh kỹ thuật của Phase III (lưu trữ/checkpoint phiên bản kế hoạch, đối chiếu `Uncertain` khi replan, hành vi runtime ACP `/clear` & `compact`, khóa thực thi file/command) được ghi nhận là **UNVERIFIED** trong `TECHNICAL_UNKNOWNS.md`, phân loại theo mức độ chặn thực tế và **không** tự ý chạy thử nghiệm runtime trong nhiệm vụ tài liệu này.

---

## 6. Truy xuất nguồn gốc (Source Traceability & SHA-256)

| File nguồn (`C:\Users\ADMIN\Downloads\`) | Kích thước (bytes) | SHA-256 |
|---|---:|---|
| `03.01-planning-architecture.md` | 14,851 | `05ADEF9DCEF3A447B25ABFF144986D3D800352C43115A28E2D9D7BA2316E120D` |
| `03.02-requirement-analysis.md` | 12,571 | `070FDB9DCAFA15A0541917FB33FDB90FAD12F896BF54D15A9A259DCC7B03434B` |
| `03.03-goal-and-scope-definition.md` | 14,534 | `922D50B75032A6946D63B9794BC4410F37738C9B3CD629883F5B1E0F851F50BA` |
| `03.04-project-state-assessment.md` | 12,045 | `CB71A56D344EE76F9746A7C9AE02AEAEE5032D340021B21C6BB55AF1D6B4E22F` |
| `03.05-task-decomposition.md` | 13,117 | `7A7AFA1971C178DF1D571B0D4FA761F930B733A65F4A312F5E935BA5B1A194E6` |
| `03.06-task-specification.md` | 14,099 | `BC602BFDB031647558B5728FBF4343DAFD95F870335AF4216D537C68361FD075` |
| `03.07-dependency-management.md` | 13,501 | `8F52461E5637C1212B99AFE162E1F8FFA56E33A4442AE5F79DC7F77A3275DFDC` |
| `03.08-task-ordering-prioritization.md` | 17,696 | `361D42EBA06D9A4395BD2C812D9F7A05F00675AFCAD6397AAC90F84D93562BF6` |
| `03.09-acceptance-criteria.md` | 16,179 | `A3F9B394C10BC8229BE892E0FF0146B377F43181A0B83ABD94B69F0D149A36F4` |
| `03.10-plan-validation-independent-review.md` | 18,357 | `71AFE98B1AFE968A0308C295883AC73E4329171C2AE6DDBAE6A3D07BC461574E` |
| `03.11-plan-approval-activation.md` | 15,876 | `E75A4C3E025EC38DCDD6132680999BE8D8ADC737C2E83414EED3BB324D354757` |
| `03.12-dynamic-replanning.md` | 18,758 | `856E723168559562B9953E2C464932BE99FBE63242C7CD51F439B5C98416DB01` |
| `03.13-plan-versioning-persistence.md` | 18,665 | `9C657E212A80BEE3CAA2A3762263F19B21FDA667F61483B41B97838935C79196` |
| `03.14-planning-decision-optimization.md` | 18,365 | `4152C228650E0568BE57EC1F22B0C89AD9CC04030CF2441294695FBA05C3B141` |


---

## 7. Verified Incremental Code Preservation Policy (VCP Amendment — Approved)
- **Commit Boundary trong Kế hoạch & Đặc tả Task:** Bổ sung thông tin ranh giới commit logic (`boundary identity`, `covered task versions`, `expected change scope`, `required verification`, `acceptance criteria`, `authorization reference`, `required preservation evidence`). Một boundary có thể là 1 task độc lập, 1 bug fix, 1 refactoring unit, hoặc 1 nhóm task liên quan tạo thành thay đổi logic hoàn chỉnh. **Không** ép 1 commit/task và **không** tạo chu trình phụ thuộc bằng cách đòi group commit trước khi các task tiên quyết của nó chạy xong.
- **Hiệu chỉnh quy tắc lịch sử:**
  - `III.1` Planner giữ nguyên chỉ đọc.
  - `III.6` Lệnh cấm tự động commit chỉ áp dụng cho agent assignments, **không** chặn Bridge commit handler được ủy quyền.
  - `III.13 VP-R35` được sửa đổi riêng cho phép **local commit đã kiểm chứng do Bridge thực hiện**; `stash`/`reset` tự động vẫn bị cấm.
  - `III.14` Giới hạn chỉ-tài-liệu giữ nguyên.