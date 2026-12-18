# VII — Decision & Escalation (Option C: Unified Specification)

**Trạng thái:** APPROVED — **16/16 tiểu mục (`VII.1`–`VII.16`)**, phương án **Option C** (`Unified Bounded Adaptive Decision & Escalation Coordination`), bao gồm các bổ sung được phê duyệt tường minh: **`BAA-P27`**, **`DDS-P25`**, và **`VII.12` Supplements (`UAM-P29`, `UAM-R69–78`)**.  
**Phạm vi tài liệu:** Đặc tả nghiên cứu hợp nhất, **không phải** báo cáo kiểm chứng runtime, kết quả audit V1 hay quyền triển khai source code. Toàn bộ `TU` giữ trạng thái **UNVERIFIED**; toàn bộ `FC` là nghĩa vụ kiểm chứng tương lai (không phải benchmark hay bộ test bắt buộc mọi task).

---

## 1. Kiến trúc Tổng thể, Phân vai & Bất biến Bắt buộc

### 1.1. Phân vai & Thẩm quyền (`DA0`–`DA4`, `UDL01–10`)
- **`DA3` — User:** Quyền tối hậu đối với mục tiêu sản phẩm, yêu cầu nghiệp vụ, phạm vi workflow, giới hạn tự chủ, mở rộng ngân sách ngoài ủy quyền, thao tác hệ thống/rủi ro đặc biệt, phát hành/deploy và `User Acceptance`. Im lặng, vắng mặt hoặc timeout **tuyệt đối không** là chấp thuận.
- **`DA2` — Codex (Chief Supervisor, phiên Sol cố định):** Quyền quyết định kỹ thuật trong phạm vi ủy quyền (`CA01–18`), trọng tài xung đột kỹ thuật vật chất, gợi ý điều kiện phê duyệt (`UAM-P29`), đánh giá kỹ thuật trước leo thang và **Codex Final Workflow Review bắt buộc (`DDS-P25`)** trước khi bất kỳ workflow thực thi nào đạt `COMPLETED`. Không tự sửa source hay mở rộng phạm vi ngoài ủy quyền.
- **`DA0` — Rust Bridge (`Central Coordinator`):** Điều phối tất định (`deterministic-first`), kiểm tra chính sách, xác thực hiệu lực quyết định/ủy quyền (`P ∩ W ∩ T ∩ R ∩ A ∩ E`), giữ khóa Single Writer/Sequential Execution, lưu bền vững quyết định vật chất và ý định thao tác ngoài, và thực thi scoped local commit thông qua VCP handler. **Không** suy diễn phán đoán ngữ nghĩa.
- **`DA1` — AGY Agents (Neon, Hydrogen, Carbon, Flexible Slot):** Thực thi tự chủ có giới hạn (`AL0–AL5`) theo đúng vai trò và assignment; không tự tăng quyền qua model/reasoning effort, không tự nghiệm thu, không tự stage/commit.
- **`DA4` — Prohibited:** Hành vi bị cấm (không phải một cấp thẩm quyền để leo thang tới).

### 1.2. 11 Khái niệm Tách biệt (`UDR01–11`) & UI
1. **Observation** → **Assessment** → **Recommendation** → **Decision** → **Authorization** → **Execution** → **Verification** → **Technical Acceptance** → **Code Preservation (`VCP`)** → **User Acceptance** → **Workflow Completion (`COMPLETED`)**.
2. **UI & Workflow Visualization (`VII.9–VII.12`, `VII.16`):** Chat với Codex tạo workflow và phê duyệt tương tác; đồ thị workflow hiển thị **read-only** trạng thái/phụ thuộc theo thời gian thực và click vào node để xem chi tiết (lý do chặn, quyết định chờ, điều kiện, phạm vi ảnh hưởng, ngân sách, hành động tiếp theo) — **không** xây n8n-style graph editor. Lựa chọn UI framework giữ mở tới Module X.

---

## 2. Quy chuẩn Namespace Trùng (`VII.x:<ID>`)

Do các tiểu mục `VII.1`–`VII.16` sử dụng namespace cục bộ cho `FC`/`TU` và một số tiền tố ngắn, phải định danh dạng `VII.x:<ID>` khi tham chiếu chéo:

| Tiền tố trùng | Định nghĩa theo tiểu mục / học phần |
|---|---|
| `ARO` | `VII.3:ARO01–12` (Authority Outcomes) vs `VII.4:ARO01–15` (Autonomy Outcomes) vs `VII.8:ARO01–16` (Arbitration Outcomes) |
| `ADP` | `VII.4:ADP01–10` (Adaptation Classes) vs `VI.11:ADP01–05` (Acceptance Profiles) |
| `ARC` | `VII.8:ARC01–14` (Arbitration Context) vs `VII.14:ARC01–12` (Authorization Recovery Checks) |
| `CDS` | `VII.8:CDS01–12` (Conflict Detection Sources) vs `VI.13:CDS01–10` |
| `DVC` | `VII.1:DVC01–12` vs `VII.3:DVC01–12` (Delegation Validity Conditions) vs `VII.14:DVC01–16` (Decision Validity Criteria) |
| `DRT` | `VII.3:DRT01–10` (Delegation Revocation Triggers) vs `VII.14:DRT01–14` (Recovery Triggers) vs `VI.12:DRT01–14` |
| `DRO` | `VII.14:DRO01–14` (Decision Recovery Outcomes) |
| `ES` / `UD` | `VII.1/VII.9:ES0–5` (Escalation Strategies ≠ `VI.9:ES01–12`); `VII.7:UD01–16` (Uncertainty Domains ≠ `II.4:UD01–10`) |
| `RAC` / `TSC` | `VII.10:RAC01–08` (Rerouting Assessment Conditions ≠ `VI.12:RAC`); `VII.6:TSC01–12` (Mandatory Solution Constraints ≠ `VI.7:TSC`) |
| `SDC` / `SDR` | `VII.6:SDC01–14`, `SDR01–24` (Semantic) vs `VII.11:SDC01–20`, `SDR01–14` (Supervisor) |
| `SRT` | `VII.10:SRT01–12` (Strategy Reassessment Triggers) vs `VII.11:SRT01–12` (Supervisor Reassessment Triggers) |
| `UDR` | `VII.7:UDR01–24` (Uncertainty Record) vs `VII.12:UDR01–14` (User Decision Responses) vs `VII.16:UDR01–11` (Decision Chain) |
| `FC` / `TU` | Tiền tố riêng theo tiểu mục (`VII.1–4:FC/TU`, `DDS-*`, `STDS-*`, `UEDS-*`, `CRAS-*`, `ECAS-*`, `AES-*`, `SDC-*`, `UAM-*`, `DSA-*`, `DPR-*`, `DEO-*`, `UDE-*`) |

---

## 3. Tổng hợp 16 Tiểu mục (`VII.1` – `VII.16`)

### VII.1 — Decision & Escalation Architecture (`07.01-decision-escalation-architecture.md`)
- **Kiến trúc:** Bounded Adaptive Delegation-driven Decision & Escalation (`DAR01–15`, `DA0–4`, `DAD01–16`, `CTA01–12`, `DCS0–6`, `DS01–12`, `DCP01–12`, `DRM01–08`, `DCF01–16`, `DVC01–12`, `DCO01–13`, `DOS01–12`, `DRF01–26`, `DOM01–08`).
- **Nguyên tắc cốt lõi:** Minimum Necessary Decision (`MND`) và Minimum Necessary Escalation (`MNE`) — chọn cơ chế đủ thẩm quyền/bằng chứng/an toàn ít tốn kém nhất, không đi theo thang cứng.
- **Policies & Rules:** `DA-P01–P24`, `DA-R01–R48`, `VII.1:FC01–30`, `VII.1:TU01–16`.

### VII.2 — Decision Classification & Hierarchy (`07.02-decision-classification-hierarchy.md`)
- **Kiến trúc:** Phân loại đa chiều độc lập: `DT01–20`, `DCS0–6`, `DSD01–06`, `CX0–4`, `RK0–5` (giữ nguyên risk floor II/VI), `DI0–5`, `DID01–12`, `DRV0–4` (reversibility không tự cấp quyền rollback), `DU0–4`, `DUS01–10`, `DM0–3`, `DPQ0–5`, `DDT01–06`, `DCL0–3`, `MAF01–10`, `DCSO01–10`, `CRT01–10`, `DCRF01–30`, `DCC01–10`, `DCOC01–08`, `DCOP01–16`, `DCOPT01–12`.
- **Thứ tự ưu tiên (không tạo thêm cấp quyền):** Mandatory safety/rules → Approved objective/requirements/authorization → Valid governing decisions → Delegated technical decisions → Local implementation decisions.
- **Policies & Rules:** `DC-P01–P24`, `DC-R01–R48`, `VII.2:FC01–32`, `VII.2:TU01–16`.

### VII.3 — Decision Authority & Delegation (`07.03-decision-authority-delegation.md`)
- **Kiến trúc:** Bounded Adaptive Hierarchical Delegation (`AD01–16`, `UA01–14`, `URA01–10`, `CA01–18`, `BA01–16`, `DLG0–5`, `DLT01–08`, `DBD01–14`, `AP0–6`, `ARO01–12`, `DLRF01–30`, `DAC01–10`, `DOP01–20`, `DAOPT01–12`, `DVC01–12`, `DRT01–10`).
- **Quyền hiệu lực (`Effective Authorization`):** Giao của `Project ∩ Workflow ∩ Package ∩ Task ∩ Role ∩ Assignment ∩ Runtime Permission`. Lệnh cấm bắt buộc/từ chối tường minh luôn thắng. Thiếu quyền không phải là cho phép. Không mở rộng quyền qua model, effort, reset, retry, tách task hay cạn ngân sách.
- **Cấp phép & Dependency:** `Once` / `Assignment` / `Task` / `Workflow` / `Deny` (**cấm** unlimited `Always Allow`). Giữ nguyên `DP0`–`DP4`. Thu hồi quyền (`DRT01–10`) chặn ngay thao tác mới, dừng an toàn thao tác đang chạy, đối chiếu thực tế, **không** rollback code.
- **Policies & Rules:** `DAD-P01–P26`, `DAD-R01–R56`, `VII.3:FC01–36`, `VII.3:TU01–18`.

### VII.4 — Bounded Agent Autonomy & BAA-P27 (`07.04-bounded-agent-autonomy.md`)
- **Kiến trúc:** Bounded Adaptive Role-driven Autonomy (`AL0–AL5` theo `AF01–12`, ma trận vai trò, `AC01–16`, `LD01–24`, `LC01–12`, `VII.4:ADP01–10`, `AB01–16`, `AET01–16`, `VII.4:ARO01–15`, `APF01–24`, `AUC01–10`, `AUO01–18`, `AUOPT01–12`).
- **Native Working Loop & Tự sửa cục bộ (`LC01–12`):** Agent tự khám phá/lập kế hoạch cục bộ/sửa lỗi syntax, type, logic trong assignment (trong một native loop khi runtime hỗ trợ) mà không tự trừ revision budget chính thức, nhưng bị chặn bởi giới hạn tài nguyên/tiến triển và **không** thay thế independent verification.
- **`BAA-P27` — Cross-task Behavioral & Rule Preservation (Approved):** Mọi sửa đổi xuyên task (sửa task A đã hoàn tất/commit để tương thích B và C) **bắt buộc kế thừa** toàn bộ yêu cầu, hành vi đã duyệt, chuẩn chất lượng, ràng buộc kiến trúc, KISS/YAGNI, thay đổi tối thiểu cần thiết, ủy quyền, quy tắc bắt buộc, bảo vệ thay đổi của user, bảo vệ hồi quy, kiểm định độc lập và nghĩa vụ VCP của các thành phần bị ảnh hưởng. Tách `Modification Scope`, `Impact Scope`, `Verification Scope`, `Preservation Scope`; giữ nguyên lịch sử hoàn tất cũ; tạo verified logical commit mới.
- **Policies & Rules:** `BAA-P01–P27`, `BAA-R01–R57`, `VII.4:FC01–33`, `VII.4:TU01–18`.

### VII.5 — Deterministic Decision System & DDS-P25 (`07.05-deterministic-decision-system.md`)
- **Kiến trúc:** Typed Rust policy functions (`DD01–24`, `DDE01–10`, `DDI01–12`, trạng thái sự thật `TRUE/FALSE/UNKNOWN/CONFLICTED/STALE/NOT_APPLICABLE`, ưu tiên `P0–P6`, `DDO01–16`, `DDC01–10`, `DOPT01–12`). Không gọi AI cho quyết định đã đủ điều kiện tất định (`DDS-R01`, `DDS-R47`).
- **`DDS-P25` — Mandatory Supervisor Final Workflow Review (Approved):** Mọi execution workflow đều bắt buộc qua **Codex Final Workflow Review** và đạt **Final Workflow Acceptance** hợp lệ trước `COMPLETED`. Bridge gom báo cáo tổng hợp kèm truy cập source/diff/evidence thực tế; Codex không tin suông `PASS` của agent. Kết quả: `ACCEPTED`, `REVISION_REQUIRED`, `VERIFICATION_REQUIRED`, `REPLAN_REQUIRED`, `USER_DECISION_REQUIRED`, `BLOCKED`.
- **Policies & Rules:** `DDS-P01–P25`, `DDS-R01–R49`, `DDS-FC01–31`, `DDS-TU01–16`.

### VII.6 — Semantic & Technical Decision System (`07.06-semantic-technical-decision-system.md`)
- **Kiến trúc:** Bounded Adaptive Evidence-driven Semantic & Technical Decision (`SD01–20`, `SDL0–4`, `SDC01–14`, `SE01–12`, `TSC01–12`, `TSP01–10`, `SDO01–16`, `SDR01–24`, `FSR01–12`, `SOPT01–12`, `STC01–10`).
- **Quy tắc giải pháp:** Giải pháp phải thỏa 12 ràng buộc cứng `TSC01–12` (đúng hành vi, tuân thủ yêu cầu/AC/rule/kiến trúc/quyền, bảo toàn hành vi cũ, KISS/YAGNI, kiểm chứng được, trong ngân sách) trước khi cân nhắc 10 ưu tiên `TSP01–10`. Không bắt tạo 3 phương án hình thức cho vấn đề đơn giản (`STDS-R27`).
- **Policies & Rules:** `STDS-P01–P26`, `STDS-R01–R56`, `STDS-FC01–34`, `STDS-TU01–18`.

### VII.7 — Uncertainty & Evidence-driven Decisions (`07.07-uncertainty-evidence-driven-decisions.md`)
- **Kiến trúc:** Phân tách tri thức `KS01–07` (`VERIFIED`, `SUPPORTED`, `INFERRED`, `HYPOTHESIS`, `ASSUMED`, `UNKNOWN`, `CONTRADICTED`) khỏi `DU0–4` (`UD01–16`, `MC01–10`, `AES0–4`, `ESC01–08`, `URS01–12`, `TEC01–10`, `TE0–4`, `CPC01–08`, `URO01–14`, `USC01–10`, `UDR01–24`, `UEC01–10`).
- **Vận hành:** Chẩn đoán theo giả thuyết (`hypothesis → discriminating evidence → experiment`), thí nghiệm có ủy quyền (`TE0–4`), theo dõi giả định trọng yếu (`material assumptions`: `OPEN`..`DEFERRED`), cho phép phần việc độc lập tiếp tục có điều kiện (`CPC01–08`) mà không chặn thừa toàn workflow. Self-reported confidence không thay bằng chứng.
- **Policies & Rules:** `UEDS-P01–P26`, `UEDS-R01–R58`, `UEDS-FC01–36`, `UEDS-TU01–18`.

### VII.8 — Conflict Resolution & Arbitration (`07.08-conflict-resolution-arbitration.md`)
- **Kiến trúc:** Phân biệt `CD01–08` (khác biệt phương án/sở thích ≠ xung đột thực sự) trên 20 miền `CFD01–20` (`CDS01–12`, `CM0–4`, `CRP01–12`, `P0–P6`, `ERC01–10`, `AR0–4`, `DCR01–12`, `RFC01–10`, `CDC01–10`, `ARC01–14`, `VII.8:ARO01–16`, `ARC-R01–08`, `CLI01–07`, `CFR01–24`, `CRO01–12`, `CRC01–10`).
- **Cơ chế trọng tài:** Không dùng majority voting (`CRAS-R05`) hay vòng tranh luận hình thức. Executor có quyền phản biện dựa trên bằng chứng (`RFC` / `CDC01–10`), nhưng không được tự đóng finding đang tranh chấp (`CRAS-R23`). Phát hiện vòng lặp xung đột (`CLI01–07`) và buộc tái đánh giá thay vì lặp sửa mù quáng.
- **Policies & Rules:** `CRAS-P01–P26`, `CRAS-R01–R58`, `CRAS-FC01–36`, `CRAS-TU01–18`.

### VII.9 — Escalation Classification & Triggers (`07.09-escalation-classification-triggers.md`)
- **Kiến trúc:** Phát hiện trigger bằng chứng (`ETS01–16`) trên 20 miền `ESD01–20`, mức cần thiết `EN0–4`, khẩn cấp `EU0–3`, phạm vi chặn `EBS0–6`.
- **Trigger & Routing:** 24 Mandatory Escalation Triggers (`MET01–24`), 16 Conditional (`CET01–16`), 10 Non-escalation (`NEC01–10` — không vượt `MET`), 14 Supervisor Triggers (`SET01–14`), 12 User Triggers (`UET01–12`). Xác thực `ETV01–12`, đóng gói `ESC01–18`, chống lặp `ELI01–08`, khử trùng theo vấn đề thực (không gộp chỉ vì giống chuỗi lỗi). An toàn runtime `RSE01–08`, kết quả `ESO01–18`, bản ghi `ESR01–26`, thành phần `ECC01–12`.
- **Policies & Rules:** `ECAS-P01–P26`, `ECAS-R01–R60`, `ECAS-FC01–38`, `ECAS-TU01–20`.

### VII.10 — Adaptive Escalation Strategy (`07.10-adaptive-escalation-strategy.md`)
- **Kiến trúc:** Định tuyến thẳng theo nguyên nhân gốc qua 18 cặp chiến lược `ACS01–18` (`ES0–5`, `ESI01–18`, `RAC01–08`, `AMC01–12`, `AED0–4`, `ECS0–6`, `EHC01–20`, `SRT01–12`, `EPI01–12`, `EST01–12`, `ASO01–18`, `ASR01–26`, `ASC01–12`).
- **Quy tắc năng lực & tiến triển:** Thiếu context → lấy thêm context (không tăng reasoning effort); thiếu logic phức tạp → tăng effort (`RAC`); lệch năng lực model → reroute model; lỗi runtime/khác → chẩn đoán/phục hồi. Giữ bền vững phần việc đúng đã xong, không đánh giá tiến độ bằng token/số dòng code (`AES-R42–43`).
- **Policies & Rules:** `AES-P01–P26`, `AES-R01–R62`, `AES-FC01–40`, `AES-TU01–20`.

### VII.11 — Supervisor Decision Coordination (`07.11-supervisor-decision-coordination.md`)
- **Kiến trúc:** Một phiên Codex Sol duy nhất phục vụ đồng thời Chat, Planning, Technical Decisions, Arbitration, Permission, Replanning và Final Workflow Review (`SRD01–20`, mức `SIL0–4`, 18 bắt buộc `MSI01–18`, loại yêu cầu `SDR01–14`, ngữ cảnh `SDC01–20`, chuẩn bị `SDP01–12`, độ sâu `SDD0–4`, gom nhóm `DBE01–08`, kết quả `SDO01–20`, ràng buộc hiệu lực `BSD01–12`, tái sử dụng `SDRU01–08`, tái thẩm định `SRT01–12`, Final Review `FWR01–18`, hồ sơ `SPR01–26`, tối ưu `SCO01–14`, thành phần `SCC01–14`).
- **An toàn phiên & Chờ cấp quyền:** Trước khi chuyển quyền sang Codex xử lý permission của AGY, phải xác minh AGY đã dừng/tạm ngưng an toàn (kể cả child process), giữ execution lock; sau khi Codex trả lời, phải xác minh Codex idle rồi mới áp dụng phản hồi hợp lệ và tiếp tục AGY. Không tự chuyển quyền Chief Supervisor sang AGY khi Codex cạn quota (`SDC-R64`).
- **Policies & Rules:** `SDC-P01–P28`, `SDC-R01–R68`, `SDC-FC01–44`, `SDC-TU01–20`.

### VII.12 — User Decision & Approval Management & Supplements (`07.12-user-decision-approval-management.md`)
- **Kiến trúc:** Phê duyệt trước ở cấp workflow (`WAP01–16`), 18 miền `UDD01–18`, 10 loại `UDT01–10`, 18 trigger bắt buộc hỏi User `MUT01–18`, gói trình bày `UDP01–12`, 14 phản hồi `UDR01–14`, gom nhóm `UBE01–06`, phạm vi chặn `UBS0–6`, 12 tiêu chí hiệu lực `UVC01–12`, hồ sơ `UPR01–28`, tối ưu `UDE01–12`, thành phần `UAC01–14`.
- **Hai kênh đồng bộ & Phụ lục `UAM-P29` / `UAM-R69–78`:**
  - Cả **Codex Chat tích hợp** và **UI Approvals / Task Inspector** dùng chung một structured decision model với nguồn tin cậy (`trusted user provenance`). Agent tự in text `"USER_APPROVED"` hoàn toàn vô giá trị.
  - Phê duyệt trực tiếp (`Approve`/`Reject`) xử lý thẳng tại Rust không cần gọi lại Codex.
  - **`UAM-P29` (`UAM-R69–78`):** Codex chủ động đề xuất điều kiện phê duyệt khả thi, thực thi được và kiểm chứng được kèm giải thích hậu quả; User có thể chọn, điều chỉnh hoặc bổ sung điều kiện bằng ngôn ngữ tự nhiên (chính sách bắt buộc tự động kế thừa, không thành checkbox tùy chọn). Rust thực thi ràng buộc xác định; kiểm định độc lập xác minh tuân thủ điều kiện. Không bắt User tự nghĩ điều kiện kỹ thuật (`UAM-R78`).
  - Bảo toàn giới hạn: không chấp thuận bằng im lặng/timeout (`UAM-R22–23`), cấm unlimited `Always Allow` (`UAM-R24`), thu hồi (`Revocation`) dừng an toàn và không rollback code.
- **Policies & Rules:** `UAM-P01–P29`, `UAM-R01–R78`, `UAM-FC01–50`, `UAM-TU01–20`.

### VII.13 — Decision Safety & Authorization Enforcement (`07.13-decision-safety-authorization-enforcement.md`)
- **Kiến trúc:** Kiểm soát thực thi dựa trên giao quyền `P ∩ W ∩ T ∩ R ∩ A ∩ E` (`SAL(6)`, `SAD(20)`, `AEO(12)`, `OP(22)`, `OPS(5)`, `CSE(12)`, `SET(5)`, `RSC(12)`, `WSP(10)`, `SVC(16)`, `SAR(26)`, `SES01–14`, `SAE01–16`).
- **Bảo vệ thực tế & Chống TOCTOU:** Phân loại theo **tác động thực** của lệnh/script/working dir/path (kể cả symlink và Windows junction), không dựa vào tên lệnh suông. Kiểm tra lại trước khi chạy và khi thay đổi input (`Check-to-use`). Phân biệt rõ cơ chế chỉ dẫn (`instruction`), tiền kiểm tra (`pre-execution`), chặn cấp quyền (`permission-mediated`), OS/sandbox (`runtime-enforced`) và phát hiện hậu kiểm (`post-execution`) — không tự nhận hỗ trợ OS sandbox nếu runtime chưa xác minh (`DSA-R30–32`).
- **Policies & Rules:** `DSA-P01–P30`, `DSA-R01–R76`, `DSA-FC01–52`, `DSA-TU01–24`.

### VII.14 — Decision Persistence, Validity & Recovery (`07.14-decision-persistence-validity-recovery.md`)
- **Kiến trúc:** Hybrid persistence dùng SQLite (metadata quyết định vật chất `DPR01–32`, không lưu hidden reasoning hay lựa chọn đặt tên vặt), filesystem (artifact bằng chứng), Git refs (candidate/commit), và native session refs (`DPL01–06`, `DPD01–20`, `DPG0–4`, `DCT01–16`, `DB01–12`, `DRL01–10`, `DVC01–16`, `DIT01–16`, `DVR0–4`, `DRC01–10`, `DCI01–08`, `DPC01–08`, `DRT01–14`, `DRO01–14`, `ARC01–12`, `DDP01–08`, `DCR01–14`, `DES01–14`, `DPE01–16`).
- **Hiệu lực vs Áp dụng & Phục hồi:** Tách `Validity` (`CURRENT`..`ARCHIVED`) khỏi `Application` (`NOT_APPLIED`..`NOT_REQUIRED`). Lưu quyết định vật chất trước khi áp dụng và lưu intent trước lệnh ngoài (ACP/Git/script). Khi khởi động lại: khôi phục hồ sơ, đối chiếu thực tế runtime/workspace/Git/`HEAD`/index, không tự hủy DB khi lỗi (`DPR-R71`), không khôi phục quyền đã thu hồi hoặc phản hồi permission cũ (`DPR-R46–47`), không tự chạy lại workflow đã `Pause`/`Stop`, không replay mù hay tạo duplicate commit.
- **Policies & Rules:** `DPR-P01–P30`, `DPR-R01–R76`, `DPR-FC01–52`, `DPR-TU01–24`.

### VII.15 — Decision Efficiency & Optimization (`07.15-decision-efficiency-optimization.md`)
- **Kiến trúc:** Tối ưu **tổng thời gian hoàn tất sản phẩm đúng và ổn định** trong các ràng buộc cứng (`MND0–6`, `ARD0–4`, Context Priority `CP0–4`, `DER01–20`, `DEO01–14`). Chẩn đoán đúng nguyên nhân trước khi đổi model/effort; loại bỏ quyết định thừa bằng tái sử dụng hợp lệ và kiểm tra tất định; không gom task thô bạo làm mất khả năng kiểm định; giữ persistent sessions; chỉ dùng passive metrics vận hành, **không** xây cost-prediction engine hay benchmark.
- **Policies & Rules:** `DEO-P01–P30`, `DEO-R01–R76`, `DEO-FC01–48`, `DEO-TU01–20`.

### VII.16 — Unified Decision & Escalation Coordination (`07.16-unified-decision-escalation-coordination.md`)
- **Kiến trúc hợp nhất:** Gắn thẳng vào **Rust Bridge Coordinator** (`UDL01–10`, `UDR01–11`, `UEP01–18`, `URS01–14`, `UDO01–16`, `USC01–14`, `UEC01–14`, `UFR01–18`, `UCC01–14`, 18 thành phần logic `UDC01–18`, 32 trường logic `UDF01–32`) điều phối trọn mạch từ yêu cầu người dùng → workflow → execution/verification/escalation/arbitration/approval → `VCP` → `Codex Final Workflow Review` (`UFR01–18`) → `14 Completion Conditions` (`UCC01–14`) → `COMPLETED`.
- **Policies & Rules:** `UDE-P01–P36`, `UDE-R01–R90`, `UDE-FC01–64`, `UDE-TU01–24`.

---

## 4. Thống nhất Xuyên Học phần, Migration & Ngân sách

- **Ngân sách chia sẻ giữ nguyên tuyệt đối:** Planning revision = `5`, Shared implementation revision = `5` (cộng dồn khi người dùng mở rộng, ví dụ `5/5 → 5/7`, không reset `0/7`), Dynamic structural replan = `3`, Transport retry = `3`, Mandatory reassessment = `2` lần sửa tương tự thất bại. Giữ nguyên reservation semantics (reserve → consume on start → release only when confirmed unexecuted → hold if unknown).
- **Bảo toàn I–VI & VCP:** Hoàn toàn tương thích với vai trò I, định tuyến II, kế hoạch/commit boundaries III, vòng đời 4 thực thể IV, ngữ cảnh/invalidation V, QA/Cross-task `CTM`/VCP VI. Yêu cầu `BAA-P27` và `DDS-P25` bổ sung chuẩn hóa hành vi xuyên task và rà soát cuối workflow của Codex.
- **Yêu cầu Migration Live (`AGENTS.md` & `ANTIGRAVITY.md`):** Quy tắc live hiện hành giao `git add`/`git commit` thủ công cho Codex và giữ quy trình Codex–Carbon thủ công; kiến trúc V2 chuyển local commit có kiểm chứng sang **Bridge Handler** và bổ sung phối hợp **Bridge + Codex + AGY**. Không chỉnh sửa rule live hiện hành trong giai đoạn tài liệu nghiên cứu này.

---

## 5. Truy xuất Nguồn gốc (16 File Nguồn & SHA-256)

| Tiểu mục | File nguồn (`C:\Users\ADMIN\Downloads\`) | Bytes | SHA-256 |
|---|---|---:|---|
| **VII.1** | `07.01-decision-escalation-architecture.md` | 13,786 | `5CE234E36C17500518686238C0CCAF6FEFDD7FC0B6CCA6E872BD3F91DEB4041B` |
| **VII.2** | `07.02-decision-classification-hierarchy.md` | 16,019 | `8CB657321249E8D90ECF5FE6B2C2C132E57CD47752DF4BF8A6BF8069F2579921` |
| **VII.3** | `07.03-decision-authority-delegation.md` | 16,787 | `CBC48ED99D1B7B828A4BCC4D509A5B46AB8E0EEE52DC055458FC6C4040C75D21` |
| **VII.4** | `07.04-bounded-agent-autonomy.md` | 22,783 | `34B3AD87880D135C42482A809166F85AE1B8687DDE83CC77C47D8248FD6259BE` |
| **VII.5** | `07.05-deterministic-decision-system.md` | 17,895 | `CF47C5759A15B71A5F4E20658771B08C887B44C2277A807D1DEA445CCD4BEBB3` |
| **VII.6** | `07.06-semantic-technical-decision-system.md` | 18,905 | `FAC933EBAE04FCB6FF431EB4345000E61262C6299262D26DB5C6B36E5E719FA8` |
| **VII.7** | `07.07-uncertainty-evidence-driven-decisions.md` | 19,038 | `51472A3BE8CB3B73F3DBA8AD85E2DF89053938E2E953E13115B8448CDA3D7A6D` |
| **VII.8** | `07.08-conflict-resolution-arbitration.md` | 18,073 | `8E6F869FB3D16AF76A0D40F1BC78D2B9168DFD63F1B62707F1A9DD3E138454D6` |
| **VII.9** | `07.09-escalation-classification-triggers.md` | 20,184 | `2735CDE799675048F1F4AEF5CE4D954972D81040A59A4EA3FF44A17AE47BEB8E` |
| **VII.10** | `07.10-adaptive-escalation-strategy.md` | 20,069 | `102A74CCC6ECF6A2AE7B4B13EB624F9B9638560BE6454A62B1EF2ADB3A063BA0` |
| **VII.11** | `07.11-supervisor-decision-coordination.md` | 20,053 | `AFD32308858A714F3D08B120C53A9D6B2FBDE4FABFEF5BF13C147A5FA95DA634` |
| **VII.12** | `07.12-user-decision-approval-management.md` | 20,935 | `068389546B06CC68CBD102D6BB6D88F53107E37772E8ED38748EC80AD65AE787` |
| **VII.13** | `07.13-decision-safety-authorization-enforcement.md` | 23,101 | `892089403A1E623486B52912B202403672A333390F1F3EECBC7A5D6C7CE60D3B` |
| **VII.14** | `07.14-decision-persistence-validity-recovery.md` | 18,476 | `5168063966102048BA525E2AD2973509C8E1FB0DC7703F50945FA0EAEF26AF19` |
| **VII.15** | `07.15-decision-efficiency-optimization.md` | 16,079 | `CD881D0B6B6E30E8588457632C630AC13A0812FFA4CE3CD9776E9DB2F98F4190` |
| **VII.16** | `07.16-unified-decision-escalation-coordination.md` | 25,305 | `79C67415FBFEE3E493F44422826392BAE4804216D90BBF1275D2847673CD162C` |
