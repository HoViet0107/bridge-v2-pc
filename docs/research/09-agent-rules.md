# IX — Agent Rules (Option C: Unified Bounded Adaptive Hybrid Specification)

**Trạng thái nghiên cứu:** APPROVED — **12/12 tiểu mục (`IX.1`–`IX.12`)**, phương án **Option C** (`Bounded Adaptive Hybrid Rule Architecture`), tổng hợp ngày 2026-12-11.  
**Nguồn chuẩn:** 12 tài liệu nghiên cứu gốc `09.01-*.md`–`09.12-*.md` (trong đó `09.04-codex-specific-rules.md` được khôi phục nguyên vẹn không mất mát từ `Source annex 09.04` của `09.00-unified-agent-rules-specification.md` theo ủy quyền tường minh, khớp `32,036` bytes, `610` dòng, SHA-256 `739fc37716960002f29afe7918befc0e399b387e404071046fe483085f36f082`) cùng các tài liệu `09.00-*` đi kèm.  
**Ranh giới tài liệu (`DOCUMENTATION ONLY`):** Đây là đặc tả kiến trúc nghiên cứu hợp nhất cho Module IX (`M9-A01`, `M9-A03`, `M9-A04`, `M9-A05`, `M9-A06`, cùng tóm tắt `M9-A07`). Tài liệu này **không** phải rule đang kích hoạt (`Approved ≠ Active`), **không** phải báo cáo audit V1, **không** phải bằng chứng kiểm thử runtime (`UNVERIFIED`), và **không** chỉnh sửa `AGENTS.md`, `ANTIGRAVITY.md`, `CLAUDE.md` hay mã nguồn Rust/ứng dụng.

---

## M9-A01 — Unified Agent Rules Architecture & Cross-Module Invariants

### 1. Kiến trúc Hợp nhất (Option C — Bounded Adaptive Hybrid)
Bridge V2 áp dụng kiến trúc lai thích ứng có giới hạn (`ARA-P01`, `09.01`–`09.12`):
- Kết hợp chỉ dẫn hành vi tĩnh tối giản, phân phối ngữ cảnh động theo vai trò/nhiệm vụ/trạng thái, kiểm soát tất định bằng Rust tái sử dụng hạ tầng Modules I–VIII, và đánh giá ngữ nghĩa theo yêu cầu (`RAL01–06`).
- **Không** tạo rule engine độc lập, AI rule/compliance agent riêng, database riêng, hay sandbox engine mới theo mặc định (`ARA-P04`, `GVP-R138`). Các danh mục (`RAL`, `RLP`, `PH`, `DA`, `DP`, `ECC`, `C01–C09`) là **ranh giới trách nhiệm logic**, không bắt buộc tách thành module/dịch vụ/bảng DB vật lý tương ứng (phù hợp định hướng **ứng dụng desktop cá nhân**, KISS/YAGNI, Practical-first).
- **Phân biệt bắt buộc:** `Prompt ≠ Sandbox`, `Instruction ≠ Permission`, `Detection ≠ Prevention`, `Reported ≠ Observed ≠ Verified ≠ Accepted ≠ Preserved ≠ Completed`, `Approved ≠ Active`, `Documentation ≠ Implementation`.

### 2. Bất biến Kế thừa & Ranh giới Thẩm quyền (Modules I–VIII + VCP)
1. **Thẩm quyền (`PH01–08`, `RAD01–05`, `DA0–DA4`):**
   - **User (`DA3`):** Chủ sở hữu mục tiêu sản phẩm, phạm vi workflow, chấp thuận/thu hồi quyền, mở rộng ngân sách, `User Acceptance`, quyền phát hành/deploy và kiểm soát trực tiếp repository (`AV-G08`). Im lặng/timeout tuyệt đối không phải chấp thuận.
   - **Codex (`DA2`, slot `SL01`):** Chief Technical Supervisor, nắm quyền quyết định kỹ thuật độc quyền trong ủy quyền, trọng tài xung đột bằng chứng, và **Codex Final Workflow Review bắt buộc (`DDS-P25`)**. Giữ nguyên model/effort user chọn; hết quota không chuyển quyền Chief Supervisor sang AGY.
   - **Rust / Bridge (`DA0`):** Điều phối tất định, tính giao quyền hiệu lực (`Effective Authorization = Project ∩ Workflow ∩ Package ∩ Task ∩ Role ∩ Assignment ∩ Environment`, **Deny precedence**), kiểm soát ngân sách, khóa tuần tự/Single Writer, ghi nhận ý định thao tác ngoài trước dispatch, và **tác nhân duy nhất được staging/local commit trong workflow tự động qua VCP** (`GVP-R134` / `AV-G05`).
   - **AGY Slots (`DA1`, `SL02` Neon, `SL03` Hydrogen, `SL04` Carbon, `SL05` Flexible):** Hoạt động trong phạm vi giao việc; active role không tự sinh quyền; không tự tăng quyền qua model/effort/reset; không tự nghiệm thu độc lập hay tự stage/commit.
   - **5 Persistent Native Slots:** Bảo toàn định danh phiên tự nhiên (`Codex`, `Neon`, `Hydrogen`, `Carbon`, `Flexible`). Năng lực load/refresh/interrupt thực tế ở runtime giữ trạng thái `UNVERIFIED`.
2. **Thực thi tuần tự & Single Writer:** Tuần tự là mặc định (kể cả Codex); đồng thời có điều kiện chỉ khi chính sách, cô lập phạm vi và năng lực runtime được xác minh. `Single Writer` bảo vệ mỗi phạm vi ghi.
3. **Ngân sách chia sẻ tách biệt (`5 / 5 / 3 / 3 / 2`):** Planning Revision = `5`, Implementation Revision = `5`, Dynamic Replanning = `3`, Transport Retry = `3`, Reassessment = `2` (bắt buộc sau 2 lần sửa tương tự thất bại). **Cấm reset** qua đổi agent, đổi model/effort, tách task, restart hoặc same-root replan.
4. **Bảo toàn Git & Công việc User (`VCP` + `09.10` + `09.12`):** Tất cả 5 tác nhân AI (gồm Codex) **không** trực tiếp `stage` hoặc `commit` trong workflow tự động (`GVP-R132–133`, `AV-G02–04`). Không tự động `push`/`pull`/`fetch`/`reset`/`clean`/`amend`/viết lại lịch sử/rollback.
5. **Tạm dừng tức thời khi xác nhận sửa file trái phép (`REV-R141–152`, `AV-S01–12`):** Xác nhận bằng chứng → Rust kích hoạt tạm dừng ngay lập tức, **không đợi task xong**; chặn thao tác kế tiếp, treo quyền writer, phân biệt `stop request` với `confirmed stop`, đối chiếu trạng thái runtime thực tế (kể cả tiến trình con), bảo toàn session/bằng chứng/code hợp lệ, không rollback tự động, không chuyển quyền writer trước khi đối chiếu xong, chỉ resume khi đã xử lý nguyên nhân/thẩm quyền/rủi ro/đủ điều kiện.

---

## M9-A03 — Canonical Rule Catalog (`C01`–`C09`: `94` Canonical Rules)

Tổng hợp từ `7,430` định nghĩa ID duy nhất (`467` `-P`, `1,457` `-R`, `1,030` `-FC`, `595` `-TU`, `3,881` ID danh mục/cấu trúc) cộng `1` mục ví dụ (`09.02:L148` `V2`, tổng `7,431` dòng trong ma trận) và `136` dòng nghĩa vụ chưa đánh số thành **9 Họ Quản trị Chuẩn (`C01`–`C09`)**, **94 Quy tắc Chuẩn**, **9 Nhóm Kiểm chứng Cấp 1 (`C01-EV`..`C09-EV`, với `C09-EV-MIG` là nhóm phụ thuộc trong `C09-EV`)**, và **8 Cụm Ẩn số Kỹ thuật (`POC-61`–`POC-68`)**.

### Bảng 9 Họ Quản trị & Phân bổ Nhóm Kiểm chứng (`9` Nhóm Cấp 1)

| Family | Canonical Scope | Rules | Primary Sources | Verification Group (Top-Level = 9) |
|---|---|---:|---|---|
| **C01** Authority, Hierarchy & Applicability | `C01-R01..R10` | 10 | `09.01`–`09.03`, `09.08`, `09.11`, `09.12` | `C01-EV` (`ARA-FC`, `RHA-FC`, `UAR-FC`) |
| **C02** Supervision & Role Governance | `C02-R01..R12` | 12 | `09.04`, `09.05` | `C02-EV` (`CSR-FC`, `ARR-FC`) |
| **C03** Context, Distribution & Loading | `C03-R01..R10` | 10 | `09.01`, `09.03`–`09.06`, `09.12` | `C03-EV` (`CRL-FC`) |
| **C04** Communication & Reporting | `C04-R01..R10` | 10 | `09.07` | `C04-EV` (`ACOM-FC`) |
| **C05** Execution, Permissions & Runtime Safety | `C05-R01..R14` | 14 | `09.08`, `09.11` | `C05-EV` (`EPS-FC`) |
| **C06** Quality Assurance & Independent Verification | `C06-R01..R12` | 12 | `09.09` | `C06-EV` (`QAV-FC`) |
| **C07** Git & Verified Code Preservation (VCP) | `C07-R01..R10` | 10 | `09.10`, `09.12`, VCP Addendum | `C07-EV` (`GVP-FC`) |
| **C08** Recovery, Persistence & Shared Budgets | `C08-R01..R08` | 8 | `09.08`–`09.11` | `C08-EV` (Budget/Recovery `-FC`) |
| **C09** Rule Governance, Enforcement & Migration | `C09-R01..R08` | 8 | `09.11`, `09.12` | `C09-EV` (`REV-FC`; subordinate `C09-EV-MIG` for `URM-FC`) |

### Danh mục Đầy đủ 94 Quy tắc Chuẩn (`C01-R01`–`C09-R08`)

- **C01 — Authority, Hierarchy & Applicability (`10`):** `C01-R01` User product authority & repo control (`DA3`); `C01-R02` Codex chief technical authority (`DA2`); `C01-R03` Rust deterministic control (`DA0`) & reuse; `C01-R04` 5-tier precedence (`PH0–7` / `RAD01–05`); `C01-R05` Effective authorization intersection (`P∩W∩T∩R∩A∩E`); `C01-R06` Deny precedence; `C01-R07` No authority expansion via prompt/model/effort/confidence; `C01-R08` Exception governance & expiry (`REX01–14`); `C01-R09` Rule versioning, validity & revocation (`RVS01–08`); `C01-R10` No new standalone rule engine by default (`ARA-P04`).
- **C02 — Supervision & Role Governance (`12`):** `C02-R01` Five persistent native slots (`Codex`, `Neon`, `Hydrogen`, `Carbon`, `Flexible`); `C02-R02` Delegation-first bounded Codex supervision (`CSD01–03`); `C02-R03` Exclusive Codex technical decisions & mandatory `DDS-P25` final review; `C02-R04` Active role is not permission; `C02-R05` Neon complex analysis/architecture (`NRG`/`NER-R`); `C02-R06` Hydrogen research/implementation/testing (`HRG`/`HYR-R`); `C02-R07` Carbon independent blind-first review (`CRG`/`CAR-R`); `C02-R08` Flexible slot independence-first & `/clear` participation protection (`FRG`/`FLR-R`, `/clear` ID change open); `C02-R09` Sequential execution default & Single Writer; `C02-R10` Cross-task coordinated modification (`BAA-P27`); `C02-R11` No self-certification/self-acceptance; `C02-R12` Role capability, handoff & bounded AGY escalation (`ARR`).
- **C03 — Context, Distribution & Loading (`10`):** `C03-R01` Five-layer delivery model (`09.01 §4`); `C03-R02` Static cores (`AGENTS.md` / `ANTIGRAVITY.md` V2 targets, live untouched); `C03-R03` Reference-first & minimum sufficient context; `C03-R04` Valid reuse, delta, conditional, refresh & recovery loading; `C03-R05` Compression safety (no weakening of mandatory prohibitions; `09.06:L416` vs `09.10`); `C03-R06` Stale context protection & revocation refresh; `C03-R07` Hypothetical non-additive token models; `C03-R08` No redundant prompts, hidden reasoning, or full history dumps by default; `C03-R09` Context applicability resolution & unresolved-safety preservation; `C03-R10` Prompt caching/compaction non-assumption until verified.
- **C04 — Communication & Reporting (`10`):** `C04-R01` Structured envelope (`AMT`/`AME`); `C04-R02` Evidence references & semantic payload binding; `C04-R03` Event-driven reporting (no AI polling); `C04-R04` Distinguish `Reported ≠ Observed ≠ Verified ≠ Accepted` & honest uncertainty; `C04-R05` Structured handoff & return report contracts (`AHF`); `C04-R06` Zero fabrication & provenance preservation; `C04-R07` Secret/credential redaction in logs & messages; `C04-R08` Codex Chat UI & autonomous workflow record sync; `C04-R09` Stale/duplicate message rejection (`run/task/attempt/session`); `C04-R10` Bounded communication escalation.
- **C05 — Execution, Permissions & Runtime Safety (`14`):** `C05-R01` Distinguish `Capability ≠ Assignment ≠ Authorization ≠ Access ≠ Eligibility ≠ Enforcement` (`EPC01–07`); `C05-R02` Decision/dependency authority tiers (`DA0–4`, `DP0–4`); `C05-R03` Operation flow & actual post-execution effect verification; `C05-R04` Bounded grants (`Once`/`Assignment`/`Task`/`Workflow`; no unlimited Always, no silence/timeout approval); `C05-R05` Prompt ≠ Sandbox & Detection ≠ Prevention; `C05-R06` Windows path/symlink/junction & child-process tree safety; `C05-R07` Safe permission suspension (`WAITING_PERMISSION`); `C05-R08` **Immediate Execution Suspension on confirmed unauthorized file modification (`REV-R141–152` ↔ `AV-S01–12`: no waiting for task completion, block pending ops, suspend writer, distinguish stop request vs confirmed stop, reconcile runtime, preserve session/valid work/evidence, no auto-rollback, no writer transfer before reconciliation, gated resume)**; `C05-R09` Operation category & effect dimension controls (`EOC01–20`, `OED01–12`); `C05-R10` Unknown attribution containment & investigation; `C05-R11` Pre-execution deterministic validation; `C05-R12` Runtime exclusivity & Single Writer lock enforcement; `C05-R13` External command/network/environment gate; `C05-R14` Revocation propagation & active-effect reconciliation.
- **C06 — Quality Assurance & Independent Verification (`12`):** `C06-R01` Evidence-first QA governance; `C06-R02` Approved requirement & acceptance criteria binding; `C06-R03` Self-verification vs independent verification separation; `C06-R04` Participation-aware independence & blind-first review; `C06-R05` Risk-based secondary review & cross-validation; `C06-R06` Candidate-bound evidence & targeted invalidation; `C06-R07` Regression protection & direct/transitive impact analysis; `C06-R08` Technical acceptance authority (`R0` delegated acceptance open); `C06-R09` Mandatory Codex final workflow review (`DDS-P25`); `C06-R10` Distinguish `Verification PASS ≠ Technical Acceptance ≠ VCP ≠ User Acceptance ≠ Completion`; `C06-R11` Cross-task coordinated modification (`BAA-P27`) targeted reverification; `C06-R12` Minimum Sufficient QA (MSQA, no mandatory benchmark engine).
- **C07 — Git & Verified Code Preservation (`10`):** `C07-R01` Read-only AI Git within authorized scope (`GVP-R131` ↔ `AV-G01`); `C07-R02` **All 5 AI actors (incl. Codex) prohibited from direct stage/commit in automated workflows (`GVP-R132–133` ↔ `AV-G02–04`)**; `C07-R03` Rust/Bridge sole staging & local commit mechanism via VCP (`GVP-R134` ↔ `AV-G05`); `C07-R04` Agents propose Logical Commit Boundary only (`GVP-R135` ↔ `AV-G06`); `C07-R05` Eligible VCP needs no per-commit user confirmation (`GVP-R136` ↔ `AV-G07`); `C07-R06` User retains direct repository control (`GVP-R137` ↔ `AV-G08`); `C07-R07` No new Git subsystem by default (`GVP-R138` preserved); `C07-R08` 9-step VCP sequence & gate validation; `C07-R09` No automatic push/pull/fetch/reset/clean/amend/history rewrite/rollback; `C07-R10` Dirty workspace, user-owned work preservation & crash commit reconciliation.
- **C08 — Recovery, Persistence & Shared Budgets (`8`):** `C08-R01` Shared budgets `5/5/3/3/2` (`Planning 5`, `Implementation 5`, `Dynamic Replanning 3`, `Transport Retry 3`, `Reassessment 2`); `C08-R02` No budget reset via agent/model/split/restart/same-root replan + reassessment after 2 similar failures; `C08-R03` Durable external intent before dispatch & SQLite/FS/Git/Native separation; `C08-R04` Reconciled recovery (no blind replay, no duplicate commits/writes); `C08-R05` Manual Pause/Stop/Cancel respect across sleep/restart; `C08-R06` Quota exhaustion isolation (does not consume implementation revision budget); `C08-R07` Uncertain outcome containment until reconciled; `C08-R08` Open resource & retention thresholds (`EP1–4` unverified).
- **C09 — Rule Governance, Enforcement & Migration (`8`):** `C09-R01` Rule lifecycle (`RLP01–08`); `C09-R02` Conflict detection & authority-aware arbitration; `C09-R03` Enforcement coverage taxonomy (`ECC01–07`) — unsupported mandatory control blocks activation; `C09-R04` Violation classification, repeated-violation prevention & actor eligibility reassessment; `C09-R05` Live `AGENTS.md`/`ANTIGRAVITY.md`/`CLAUDE.md` preservation (no live edits now); `C09-R06` Staged evidence-driven migration `M-C`; `C09-R07` `Approved ≠ Active` & `Documentation ≠ Implementation`; `C09-R08` Ongoing rule maintenance, compatibility & verification obligations.

### Quy tắc Bảo toàn Chéo Bắt buộc (`GVP-R131–138` & `REV-R141–152` → `AV-G01–08` & `AV-S01–12`)
1. **`GVP-R131–138` → `AV-G01–08` (`C07`):**
   - `GVP-R131` ↔ `AV-G01`: 5 tác nhân AI chỉ đọc Git trong phạm vi được cấp quyền.
   - `GVP-R132–133` ↔ `AV-G02–04`: Không tác nhân AI nào (gồm Codex và 4 AGY) trực tiếp stage/commit **trong workflow tự động** (giữ nguyên định ngữ `in automated workflows` từ `09.10` để không xung đột với quyền thao tác thủ công của user).
   - `GVP-R134` ↔ `AV-G05`: Rust/Bridge là cơ chế duy nhất stage và local commit qua VCP.
   - `GVP-R135` ↔ `AV-G06`: Agent chỉ đề xuất Logical Commit Boundary.
   - `GVP-R136` ↔ `AV-G07`: VCP đủ điều kiện chạy không cần xác nhận từng commit của user.
   - `GVP-R137` ↔ `AV-G08`: User giữ quyền kiểm soát trực tiếp repository.
   - `GVP-R138` *(không có mã `AV-G` tương ứng trong `09.12`)*: **Được bảo toàn nguyên vẹn** tại `C07-R07` — không tạo subsystem Git mới nếu kiến trúc hiện có đáp ứng được.
2. **`REV-R141–152` → `AV-S01–12` (`C05-R08`):** Ánh xạ 1:1 toàn bộ 12 nghĩa vụ tạm dừng tức thời khi xác nhận sửa file trái phép (`AV-S01`..`AV-S12`), giữ đầy đủ nguyên tắc: không đợi task xong, phân biệt `stop request` vs `confirmed stop`, không rollback tự động, không chuyển writer trước khi đối chiếu xong.

---

## M9-A04 — Distribution Specification (`IX.1`, `IX.3`–`IX.6`, `IX.12`)

1. **Mô hình Phân phối 5 Lớp (`09.01 §4`, `09.06`):**
   - **Lớp 1 — Static Base Rules:** `AGENTS.md` (Universal Core + Codex Core) và `ANTIGRAVITY.md` (Universal Core + AGY Common Core dùng chung cho Neon, Hydrogen, Carbon, Flexible). *Đây là thiết kế mục tiêu V2; không sửa file live hiện tại.*
   - **Lớp 2 — Role-specific Rules:** Bridge nạp theo slot/vai trò đang kích hoạt (`CSD02` / `AGCP` / `NRG`/`HRG`/`CRG`/`FRG`).
   - **Lớp 3 — Task-specific Rules:** Phạm vi tệp (`allowedFiles`/`forbiddenFiles`), tiêu chí nghiệm thu, ràng buộc hợp đồng giao diện.
   - **Lớp 4 — Conditional & Recovery Rules:** Bổ sung theo phase, loại thao tác (`EOC01–20`), trạng thái quyền (`WAITING_PERMISSION`), rủi ro, hoặc phục hồi/tái lập kế hoạch.
   - **Lớp 5 — Deterministic Enforcement:** Rust kiểm tra trực tiếp điều kiện tất định (`RT02`), không đẩy logic nội bộ Rust vào prompt khi không cần thiết.
2. **Chiến lược Nạp Ngữ cảnh (`09.06`):** Full applicable (phiên mới/không tin cậy), Reuse (ngữ cảnh hợp lệ), Delta (thay đổi nhỏ), Conditional (điều kiện mới phát sinh), Refresh (nghi ngờ mất ngữ cảnh), Recovery (sau crash/compact/clear).
3. **Kiểm tra Nén Ngữ cảnh `IX.6` vs `IX.10` (`09.06:L416`):**
   - `09.06:L416` nêu ví dụ rút gọn cho Executor: *"Executor must not stage or commit; authorized VCP uses its designated actor, not an executor exception."*
   - **Ràng buộc chống suy yếu:** Câu rút gọn theo vai trò Executor tại `IX.6` **không được** diễn giải thành cho phép Codex hay các vai trò AI khác tự stage/commit trong workflow tự động. Quy chuẩn tổng quát bắt buộc giữ nguyên từ `IX.10` (`GVP-R132–133`) và `IX.12` (`AV-G02–04`): **toàn bộ 5 tác nhân AI (gồm Codex) đều bị cấm trực tiếp stage/commit trong workflow tự động**.
   - Tương tự, nén ngữ cảnh không được biến *"do not modify verified code unless authorized and reverified"* thành *"avoid modifying verified code"*.
4. **Ước lượng Token (`09.01 §10`, `09.06`):** Các con số token (`16,000` full vs `4,000` adaptive) chỉ là **mô hình giả định không cộng dồn (`hypothetical, non-additive`)**, không phải kết quả đo runtime hay cam kết tiết kiệm thực tế.

---

## M9-A05 — Enforcement & Verification Mapping

1. **Phân loại Thực thi (`RT01–03`) & Mức độ Phủ (`ECC01–07`):**
   - **`RT02` Deterministic (Rust):** Ngân sách `5/5/3/3/2`, khóa Sequential/Single Writer, giao quyền `P∩W∩T∩R∩A∩E`, hết hạn/thu hồi quyền, tương quan `run/task/attempt/session`, kiểm tra hồ sơ `DDS-P25`, cổng VCP & staging cô lập.
   - **`RT03` Hybrid (Semantic + Deterministic):** Sửa đổi xuyên task (`BAA-P27`), phân loại tác động trực tiếp/bắc cầu, đánh giá nguyên nhân gốc, phát hiện lặp lỗi tương tự, xác nhận sửa file trái phép (`AV-S01–12`).
   - **`RT01` Behavioral (AI + Independent Verification):** Tuân thủ KISS/YAGNI, không bịa bằng chứng, chẩn đoán dựa trên bằng chứng, trung thực bất định.
   - **Thang năng lực thực thi (`ECC01–07`):** `ECC01` Preventive → `ECC02` Conditional → `ECC03` Interruptive → `ECC04` Detective → `ECC05` Behavioral → `ECC06` Unsupported → `ECC07` Unknown. **Quy tắc cứng:** Nếu một kiểm soát bắt buộc rơi vào `ECC06` (Unsupported) hoặc `ECC07` (Unknown) mà không có biện pháp bù tương đương được duyệt, **chặn kích hoạt phạm vi tự động phụ thuộc kiểm soát đó**.
2. **Ánh xạ Nghĩa vụ Kiểm chứng (`1,030` `-FC` trong nguồn):**
   - Toàn bộ `1,030` mã `-FC` được ánh xạ về 9 nhóm nghĩa vụ kiểm chứng tài liệu (`C01-EV`..`C09-EV` + `C09-EV-MIG`) trong ma trận truy xuất; mọi mục giữ trạng thái **Documentation Verification Obligation (`NOT_EXECUTED` ở runtime)**, không phải test đã chạy.

---

## M9-A06 — V2 Rule Migration Specification (`M-C`, `09.12`)

1. **Chiến lược Migration Đã duyệt (`M-C`: Evidence-driven Staged Migration):**
   - Bước 1: Kiểm kê rule live hiện hành (`AGENTS.md`, `ANTIGRAVITY.md`, `CLAUDE.md`) ở một pha riêng được ủy quyền sau này.
   - Bước 2: Bảo toàn yêu cầu dự án/user đặc thù (`VidiSub` / GPU / Windows / auth / release constraints).
   - Bước 3: Đối chiếu và giải quyết xung đột tường minh (đặc biệt: chuyển quyền `git add`/`git commit` thủ công của Codex trong `AGENTS.md` Mục 2.2–2.3 sang Rust/Bridge VCP cho workflow tự động V2).
   - Bước 4: Xác thực ứng viên rule tĩnh mới và kiểm soát runtime bắt buộc (`POC-61–68`).
   - Bước 5: Kích hoạt có ủy quyền tại ranh giới an toàn đã đối chiếu, làm mới ngữ cảnh và kiểm chứng trạng thái thực tế.
2. **Ranh giới Tuyệt đối Hiện tại:** Không chỉnh sửa rule live ngay lúc này; không blind replay; không rollback Git tự động.

---

## M9-A07 & M9-A08 — Technical Unknowns, Open Decisions & Conflicts Preserved

1. **Quyết định Mở được Bảo toàn (Không tự bịa mặc định):**
   - **`R0` Delegated Technical Acceptance vs Codex Acceptance:** Phạm vi ủy quyền nghiệm thu kỹ thuật của `R0` so với quyền nghiệm thu của Codex vẫn mở.
   - **`/clear` Session ID Exception:** Chính sách cho phép ngoại lệ tạo/đổi ID phiên sau `/clear` (nếu không có user approval) vẫn mở (`POC-03`, `POC-35`, `POC-63`).
   - **Ngưỡng Tài nguyên & Lưu trữ (`EP1–EP4`, resource/retention thresholds):** Giữ nguyên trạng thái mở/chưa xác minh.
2. **Xung đột & Điểm Chờ Đối chiếu (Không xử lý ngầm):**
   - **Live Git Rules vs V2 VCP (`CONFLICT_MIGRATION_DEFERRED`):** `AGENTS.md` / `ANTIGRAVITY.md` hiện hành vẫn giữ `git add`/`git commit` thủ công cho Codex. Bảo toàn file live; ghi nhận thành yêu cầu migration `M-C`.
   - **`GVP-R138` (`09.10`) vs `AV-G01–08` (`09.12`) (`MAPPING_ASYMMETRY_RESOLVED_BY_PRESERVATION`):** `09.12` chỉ liệt kê `AV-G01–08` (8 mục), không có mục riêng cho `GVP-R138` (no new Git subsystem). Đã bảo toàn `GVP-R138` vào `C07-R07` để không thất thoát.
   - **`GVP-R132–133` vs `AV-G02–04` (`QUALIFIER_PRESERVED`):** Giữ định ngữ `in automated workflows` để bảo toàn quyền điều khiển trực tiếp của user (`AV-G08`).
   - **`09.06:L416` vs `09.10` (`COMPRESSION_GUARD`):** Làm rõ `09.06:L416` không nới lỏng lệnh cấm stage/commit đối với Codex và 4 AGY.
   - **`266` Local ID Collisions across `27` prefixes:** Giải quyết bằng định danh ghép `09.xx:ID` trong ma trận truy xuất; không gộp ngầm.
3. **Ẩn số Kỹ thuật (`595` `-TU` → `POC-61`..`POC-68`, `UNVERIFIED`):** Chi tiết đầy đủ tại [TECHNICAL_UNKNOWNS.md](../TECHNICAL_UNKNOWNS.md).
