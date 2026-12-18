# Decision log

IDs được gán khi tổng hợp, không phải ID lịch sử. Approved ở cấp nguyên tắc; chi tiết kỹ thuật vẫn cần đặc tả.

| ID | Chủ đề | Quyết định | Status |
|---|---|---|---|
| DEC-001 | Chief Supervisor | Bounded technical authority | Approved |
| DEC-002 | Planner | Bounded Adaptive Plan | Approved |
| DEC-003 | Architect | Bounded Evolutionary Architecture | Approved |
| DEC-004 | Senior Executor | Bounded Autonomous Execution | Approved |
| DEC-005 | Junior Executor | Bounded Execution with Progressive Escalation | Approved |
| DEC-006 | Researcher | Bounded Evidence-based Research | Approved |
| DEC-007 | Codebase Explorer | Bounded Progressive Exploration | Approved |
| DEC-008 | Debugger | Bounded Evidence-based Diagnosis | Approved |
| DEC-009 | Tester | Bounded Independent Testing | Approved |
| DEC-010 | Independent Reviewer | Evidence-based Independent Review with Codex Supervision | Approved |
| DEC-011 | Secondary Reviewer | Risk-based Independent Cross-validation | Approved |
| DEC-012 | Auditor | Risk-based Checkpoint Auditing + Conflict-aware Auditing | Approved |
| DEC-013 | Arbitrator | Evidence-based Bounded Arbitration | Approved |
| DEC-014 | Bridge Orchestrator | Codex-governed Deterministic Orchestration | Approved |
| DEC-015 | Session | Persistent sessions; đúng thread/session cũ; Sol Low; 3 fixed AGY + 1 flexible | Approved |
| DEC-016 | Flexible | Independence-first; clear after assignment; preserve responsibility | Approved |
| DEC-017 | Concurrency | Sequential Agent Execution và Single Writer | Approved |
| DEC-018 | Rules | Mandatory Rule Enforcement cho mọi hoạt động | Approved |
| DEC-019 | Modes | Planning Mode và Autonomous Execution Mode; user approval trước implementation | Approved |
| DEC-020 | Permission | Codex approve trong quyền; Bridge gửi Allow/Deny nếu runtime hỗ trợ | Approved |
| DEC-021 | Chat | Integrated Codex Chat trong Planning Mode, thread đã chọn | Approved |
| DEC-022 | Dependency | Bounded Dependency Approval DP0–DP4; quyền Codex đủ cho auto, Executor không vô hạn | Approved |
| DEC-023 | Authority | Bounded Delegated Authority; không chuyển final authority sang AGY | Approved |
| DEC-024 | Audit independence | Conflict-aware Auditing; không self-certification | Approved |
| DEC-025 | Revision | Max 5 revision; direct in-scope revision theo policy; không reset khi đổi role | Approved |
| DEC-026 | Recovery | Checkpoint, không blind retry, không tự tạo session mới | Approved |

## Proposed / unresolved
- Evolutionary Redesign V2 và branch riêng; audit V1 trước khi quyết định reuse.
- Các cấp effort/risk/review, sampling, schema, UI, permission grant duration, ngưỡng tranh luận và 16 nhóm trách nhiệm chưa phải contract.
- R0 delegated acceptance cần hòa giải với quyền nghiệm thu Codex.
- Không cho phép ngoại lệ tạo session mới khi clear đổi ID nếu chưa có user approval.

## Module II — Approved decisions
| ID | Section | Approach | Status |
|---|---|---|---|
| DEC-027 | II.1 | Bounded Dynamic Task Classification | Approved C |
| DEC-028 | II.2 | Adaptive Multi-dimensional Complexity Assessment | Approved C |
| DEC-029 | II.3 | Adaptive Risk-based Governance | Approved C |
| DEC-030 | II.4 | Bounded Evidence-driven Uncertainty Resolution | Approved C |
| DEC-031 | II.5 | Bounded Adaptive Role Selection | Approved C |
| DEC-032 | II.6 | Bounded Evidence-adaptive Model Selection | Approved C |
| DEC-033 | II.7 | Bounded Adaptive Effort Selection | Approved C |
| DEC-034 | II.8 | Bounded Context-aware Slot Selection | Approved C |
| DEC-035 | II.9 | Bounded Adaptive Context Selection | Approved C |
| DEC-036 | II.10 | Bounded Participation-aware Conflict Routing | Approved C |
| DEC-037 | II.11 | Bounded Failure-driven Progressive Escalation | Approved C |
| DEC-038 | II.12 | Bounded Hybrid Adaptive Routing | Approved C |

DEC-039: Không benchmark model nội bộ; external evidence + passive actual assignments. Approved. Thay thế đề xuất benchmark model trước đó. Xem research/02-agent-routing.md; nguyên văn II.1–II.11 chưa đối chiếu. Technical validation pending.

## Module III — Approved decisions (Planning System, 14/14 Option C)
| ID | Section | Approach | Status |
|---|---|---|---|
| DEC-040 | III.1 | Bounded Adaptive Planning | Approved C |
| DEC-041 | III.2 | Bounded Evidence-driven Requirement Analysis | Approved C |
| DEC-042 | III.3 | Bounded Goal & Scope Definition | Approved C |
| DEC-043 | III.4 | Evidence-driven Incremental Project State Assessment | Approved C |
| DEC-044 | III.5 | Adaptive Minimum Sufficient Task Decomposition | Approved C |
| DEC-045 | III.6 | Adaptive Structured Task Specification | Approved C |
| DEC-046 | III.7 | Versioned Dependency Graph & Enforcement | Approved C |
| DEC-047 | III.8 | Eligibility-first Deterministic Task Ordering | Approved C |
| DEC-048 | III.9 | Evidence-driven Acceptance Criteria & Invalidation | Approved C |
| DEC-049 | III.10 | Hybrid Plan Validation & Independent Review | Approved C |
| DEC-050 | III.11 | Version-bound Approval & Mandatory Activation Gates | Approved C |
| DEC-051 | III.12 | Bounded Dynamic Replanning & Baseline Protection | Approved C |
| DEC-052 | III.13 | Versioned Persistence, Checkpoints & Safe Recovery | Approved C |
| DEC-053 | III.14 | Unified Deterministic-first Planning Optimization | Approved C |

## Project-level Development Direction & Verification Policy (Approved)
- **DEC-054 (Personal-use Desktop Direction):** Bridge V2 là ứng dụng desktop dùng cho **cá nhân** (không phải enterprise, SaaS thương mại hay multi-tenant). Thứ tự ưu tiên: (1) Đúng yêu cầu chủ sở hữu, (2) Dễ dùng thực tế, (3) Ra sản phẩm chạy được nhanh, (4) Tự động hóa tin cậy, (5) Tiết kiệm tài nguyên, (6) Dễ bảo trì. Áp dụng KISS, YAGNI, Practical-first, Minimum sufficient architecture/verification, Evolutionary redesign và Selective reuse. Ranh giới logic không tự động đòi hỏi tách class, service, bảng DB hay module vật lý riêng. **Status: Approved.**
- **DEC-055 (Benchmark & Verification Policy):** Bảo toàn DEC-039 (không xây hệ thống benchmark model nội bộ). Không thêm framework benchmark nếu chưa được chủ sở hữu duyệt; không lấy hoàn thành benchmark làm điều kiện tiên quyết cho triển khai; ưu tiên đo lường vận hành thụ động và kiểm chứng chức năng thực tế. Phân biệt rõ: (1) Functional verification, (2) Targeted technical capability verification, (3) Proof of concept, (4) Performance benchmarking. **Status: Approved.**

## Module IV — Approved decisions (Task Lifecycle, 12/12 — Bounded Adaptive Deterministic-first Unified Lifecycle Coordination)
| ID | Section | Approach | Status |
|---|---|---|---|
| DEC-056 | IV.1 | Task/Assignment/Attempt/Runtime 4-entity Lifecycle Architecture | Approved |
| DEC-057 | IV.2 | Multi-layer Guarded State Machine & Standardized Reason Codes | Approved |
| DEC-058 | IV.3 | 4-level Readiness, Eligibility, Dispatch & Permission Gates | Approved |
| DEC-059 | IV.4 | Bounded Minimum Sufficient Assignment & Dispatch Correlation | Approved |
| DEC-060 | IV.5 | Non-intrusive Execution Monitoring & Liveness Safety | Approved |
| DEC-061 | IV.6 | Evidence-first Result Contract, Invalidation & Conditional Reuse | Approved |
| DEC-062 | IV.7 | Independent Evidence-driven Verification & Review Gates | Approved |
| DEC-063 | IV.8 | Shared Revision Budget (5) & Mandatory Reassessment (2 similar failures) | Approved |
| DEC-064 | IV.9 | Separated ACCEPTED/COMPLETED & Technical/User Acceptance Gates | Approved |
| DEC-065 | IV.10 | Failure Isolation, Quota Separation & Dependency Propagation Control | Approved |
| DEC-066 | IV.11 | Reconciled Checkpoint Recovery & No Blind Replay | Approved |
| DEC-067 | IV.12 | Unified Central Lifecycle Coordinator (6 logical responsibilities, no microservices) | Approved |


## Cross-Module Policy Amendment — Verified Incremental Code Preservation (Approved)
- **DEC-068 (Verified Incremental Code Preservation Policy, `VCP-P01`..`VCP-P16`):** Phê duyệt chính sách bảo toàn code gia tăng qua local Git commit do Bridge thực hiện tất định sau khi đạt đủ 12 cổng điều kiện commit tại ranh giới commit đã duyệt (`Technical Acceptance → Commit Eligibility → Scoped Staging → Local Commit → Post-commit Verification → Completion`). Hiệu chỉnh có giới hạn các lệnh cấm Git lịch sử ở `III.6`, `III.13 VP-R35`, `IV.5`, `IV.10 FB-R51`, `IV.11 CR-R41` **chỉ** cho Bridge commit handler được ủy quyền; giữ nguyên lệnh cấm Executor tự stage/commit, cấm `push`/`pull`/`fetch`/`reset`/`clean`/`amend`/viết lại lịch sử/rollback tự động.
  - **Migration note (`AGENTS.md`/`ANTIGRAVITY.md`):** Quy tắc live hiện hành giao local commit cho Codex; kiến trúc V2 chuyển sang Bridge. Không sửa `AGENTS.md`/`ANTIGRAVITY.md` trong đợt tài liệu này; xử lý khi triển khai V2 được duyệt.
  - **Ràng buộc cho các học phần sau:** Module V (lưu tham chiếu commit/evidence), Module VI (pre-commit quality gates), Module VIII (bounded automatic local commit), Module IX (quy tắc Git bắt buộc), Module X (hiển thị trạng thái bảo toàn & lịch sử commit). **Status: Approved.**


## Module V — Approved decisions (Context Management, 14/14 — Lifecycle-integrated Deterministic-first)
| ID | Section | Approach | Status |
|---|---|---|---|
| DEC-069 | V.1 | Lifecycle-integrated Context Architecture (no duplicate state/scheduler/AI agent) | Approved |
| DEC-070 | V.2 | Multi-dimensional Context Classification & Hierarchy + VCP bindings | Approved |
| DEC-071 | V.3 | Context Ownership, Authority & Structured Response Ingestion | Approved |
| DEC-072 | V.4 | Incremental Project Knowledge Management & Bootstrap | Approved |
| DEC-073 | V.5 | Version-bound Workflow, Task, Dependency & Revision Context | Approved |
| DEC-074 | V.6 | Persistent Native Session & Memory Management (fixed + flexible slots) | Approved |
| DEC-075 | V.7 | Minimum Sufficient On-demand Context Retrieval & Local Cache | Approved |
| DEC-076 | V.8 | Reference-first Context Assembly & Prompt Injection | Approved |
| DEC-077 | V.9 | Adaptive Context Budget & Priority Protection | Approved |
| DEC-078 | V.10 | Conditional Context Compression & Mandatory Preservation Fields | Approved |
| DEC-079 | V.11 | Controlled Role-aware Context Handoff & Transfer (`CHT`/`HTR`/`HPF`/`HFM`) | Approved |
| DEC-080 | V.12 | Targeted Context Consistency & Invalidation | Approved |
| DEC-081 | V.13 | Durable Context Persistence & Reconciled Recovery | Approved |
| DEC-082 | V.14 | Unified Lifecycle-integrated Context Coordination | Approved |


## Module VI — Approved decisions (Quality Assurance, 16/16 Option C — Lifecycle-integrated)
| ID | Section | Approach | Status |
|---|---|---|---|
| DEC-083 | VI.1 | Bounded Adaptive Evidence-driven QA Architecture (`QAA-P01–26`, `QAA-R01–56`) | Approved C |
| DEC-084 | VI.2 | Bounded Adaptive Requirement-driven Quality Standards & MSQ (`QDS-P01–26`, `QDS-R01–56`) | Approved C |
| DEC-085 | VI.3 | Bounded Adaptive Risk-driven Verification Strategy & MSV (`QVS-P01–26`, `QVS-R01–56`) | Approved C |
| DEC-086 | VI.4 | Bounded Adaptive Traceability-driven Requirement Compliance (`RCV-P01–26`, `RCV-R01–56`) | Approved C |
| DEC-087 | VI.5 | Bounded Adaptive Behavior-driven Functional/Behavioral Verification (`FBV-P01–26`, `FBV-R01–56`) | Approved C |
| DEC-088 | VI.6 | Bounded Adaptive Scope-aware Code & Architecture Review (`CQA-P01–26`, `CQA-R01–56`) | Approved C |
| DEC-089 | VI.7 | Bounded Adaptive Evidence-driven Test Strategy & Execution (`TSE-P01–26`, `TSE-R01–56`) | Approved C |
| DEC-090 | VI.8 | Bounded Adaptive Participation-aware Independent Verification & Cross-validation (`IVC-P01–26`, `IVC-R01–56`) | Approved C |
| DEC-091 | VI.9 | Bounded Adaptive Candidate-bound Evidence & Traceability (`VET-P01–26`, `VET-R01–56`) | Approved C |
| DEC-092 | VI.10 | Bounded Adaptive Evidence-driven Defect & Finding Management (`DFM-P01–26`, `DFM-R01–56`) | Approved C |
| DEC-093 | VI.11 | Bounded Adaptive Evidence-driven Quality Gates & Acceptance (`QGA-P01–26`, `QGA-R01–56`) | Approved C |
| DEC-094 | VI.12 | Bounded Adaptive Evidence-driven Defect Resolution & Reverification (`DRV-P01–26`, `DRV-R01–56`) | Approved C |
| DEC-095 | VI.13 | Bounded Adaptive Dependency-aware Regression Protection & Impact Analysis (`RPI-P01–26`, `RPI-R01–56`) | Approved C |
| DEC-096 | VI.14 | Bounded Adaptive Verified Incremental Code Preservation (`VCP-P01–26`, `VCP-R01–56`) | Approved C |
| DEC-097 | VI.15 | Bounded Adaptive Outcome-driven Workflow & Product QA (`WPQ-P01–26`, `WPQ-R01–56`) | Approved C |
| DEC-098 | VI.16 | Bounded Adaptive Lifecycle-integrated Unified QA Coordination & Cross-task Coordinated Modification (`UQA-P01–26`, `UQA-R01–64`, `CTM-P01–10`) | Approved C |


## Module VII — Approved decisions (Decision & Escalation, 16/16 Option C — Unified Bounded Adaptive)
| ID | Section | Approach | Status |
|---|---|---|---|
| DEC-099 | VII.1 | Bounded Adaptive Delegation-driven Decision & Escalation Architecture (`DA-P01–24`, `DA-R01–48`) | Approved C |
| DEC-100 | VII.2 | Bounded Adaptive Multi-dimensional Decision Classification (`DC-P01–24`, `DC-R01–48`) | Approved C |
| DEC-101 | VII.3 | Bounded Adaptive Hierarchical Delegation & Effective Authorization Intersection (`DAD-P01–26`, `DAD-R01–56`) | Approved C |
| DEC-102 | VII.4 | Bounded Adaptive Role-driven Autonomy + **`BAA-P27`** Cross-task Behavioral & Rule Preservation (`BAA-P01–27`, `BAA-R01–57`) | Approved C |
| DEC-103 | VII.5 | Bounded Adaptive Policy-driven Deterministic Decision System + **`DDS-P25`** Mandatory Final Workflow Review (`DDS-P01–25`, `DDS-R01–49`) | Approved C |
| DEC-104 | VII.6 | Bounded Adaptive Evidence-driven Semantic & Technical Decision System (`STDS-P01–26`, `STDS-R01–56`) | Approved C |
| DEC-105 | VII.7 | Bounded Adaptive Evidence-driven Uncertainty Management (`UEDS-P01–26`, `UEDS-R01–58`) | Approved C |
| DEC-106 | VII.8 | Bounded Adaptive Evidence-driven Conflict Resolution & Arbitration (`CRAS-P01–26`, `CRAS-R01–58`) | Approved C |
| DEC-107 | VII.9 | Bounded Adaptive Policy & Evidence-driven Escalation Triggers (`ECAS-P01–26`, `ECAS-R01–60`) | Approved C |
| DEC-108 | VII.10 | Bounded Adaptive Cause-driven Escalation Strategy (`AES-P01–26`, `AES-R01–62`) | Approved C |
| DEC-109 | VII.11 | Bounded Adaptive Delegation-driven Supervisor Coordination (`SDC-P01–28`, `SDC-R01–68`) | Approved C |
| DEC-110 | VII.12 | Bounded Adaptive Delegation-driven User Approval Management + **`UAM-P29` / `UAM-R69–78`** Supplements (`UAM-P01–29`, `UAM-R01–78`) | Approved C |
| DEC-111 | VII.13 | Bounded Adaptive Policy-driven Safety & Authorization Enforcement (`DSA-P01–30`, `DSA-R01–76`) | Approved C |
| DEC-112 | VII.14 | Hybrid Structured Decision Persistence, Validity & Adaptive Recovery (`DPR-P01–30`, `DPR-R01–76`) | Approved C |
| DEC-113 | VII.15 | Bounded Adaptive Outcome-driven Decision Optimization (`DEO-P01–30`, `DEO-R01–76`) | Approved C |
| DEC-114 | VII.16 | Unified Bounded Adaptive Decision & Escalation Coordination (`UDE-P01–36`, `UDE-R01–90`) | Approved C |


## Module VIII — Approved decisions (Autonomous Execution, 18/18 Option C)
| ID | Section | Approach | Status |
|---|---|---|---|
| DEC-115 | VIII.1 | Bounded Adaptive State-driven Autonomous Execution Architecture (`AEA-P01–28`, `AEA-R01–60`) | Approved C |
| DEC-116 | VIII.2 | User-controlled Autonomy Levels & Execution Modes (`PM01–03`, `APM01–04`, `AEM-P01–26`, `AEM-R01–58`) | Approved C |
| DEC-117 | VIII.3 | Progressive Workflow Activation & Readiness `RL0–RL4` (`WAR-P01–29`, `WAR-R01–65`) | Approved C |
| DEC-118 | VIII.4 | Bounded Adaptive Event-driven Execution Loop `ELP01–08` (`AEL-P01–31`, `AEL-R01–73`) | Approved C |
| DEC-119 | VIII.5 | Bounded Adaptive Dependency-aware Task Scheduling & Progression (`ATS-P01–30`, `ATS-R01–70`) | Approved C |
| DEC-120 | VIII.6 | Bounded Adaptive Agent Assignment & Context-aware Handoff (`AAH-P01–30`, `AAH-R01–72`) | Approved C |
| DEC-121 | VIII.7 | Bounded Adaptive Persistent Runtime & Session Orchestration (`ARS-P01–31`, `ARS-R01–78`) | Approved C |
| DEC-122 | VIII.8 | Bounded Adaptive Policy-driven Permission & Operation Handling (`APO-P01–31`, `APO-R01–81`) | Approved C |
| DEC-123 | VIII.9 | Bounded Adaptive Evidence-driven Execution Monitoring & Progress Tracking (`MON-01–20`) | Approved C |
| DEC-124 | VIII.10 | Bounded Adaptive Evidence-driven Result Processing & Quality Control (`RES-01–25`) | Approved C |
| DEC-125 | VIII.11 | Bounded Adaptive Cause-driven Failure Handling & Self-correction (`FAIL-01–34`) | Approved C |
| DEC-126 | VIII.12 | Bounded Adaptive Evidence-driven Dynamic Replanning `L0–L4` (`ADAPT-01–40`) | Approved C |
| DEC-127 | VIII.13 | Bounded Adaptive Contract-driven Cross-task Integration & Product Assembly `I0–I4` (`INT-01–46`) | Approved C |
| DEC-128 | VIII.14 | Bounded Adaptive Scope-aware Workspace Management & VCP `W0–W4` (`WS-01–56`) | Approved C |
| DEC-129 | VIII.15 | Bounded Adaptive Unattended Execution & Selective Human Intervention `E0–E2`/`B0–B4` (`UE-01–70`) | Approved C |
| DEC-130 | VIII.16 | Bounded Adaptive Hybrid Persistence, Reconciliation & Continuity `D0–D3`/`RC0–RC4` (`PRC-01–76`) | Approved C |
| DEC-131 | VIII.17 | Bounded Adaptive Deterministic-first Execution Efficiency & Resource Management (`ERM-01–83`) | Approved C |
| DEC-132 | VIII.18 | Bounded Adaptive State-driven Unified Autonomous Execution Coordination (`UEC-01–90`) | Approved C |

### Module VIII — Clarifications, Direct-Audit Traceability Notes & Migration Obligations
- **`VIII.12` Budget Clarification:** `VIII.12` **không** đưa ra ngân sách tái lập kế hoạch mới và **kế thừa đầy đủ 5 ngân sách chia sẻ đã phê duyệt** ở các học phần `III–VII` và `08.01–08.08`: **Planning Revision = `5`**, **Implementation Revision = `5`**, **Dynamic Replanning = `3`**, **Transport Retry = `3`**, **Reassessment = `2`**. Câu chữ tại `08.12 §10` (*"No new numeric replanning budget is approved"*) chỉ có nghĩa không lập ngân sách bổ sung ngoài 5 ngân sách chia sẻ trên.
- **Direct Traceability Audit vs `08.00-requirement-traceability-matrix.md`:** Đối chiếu trực tiếp 18 file gốc `08.01`–`08.18` xác định `08.00-requirement-traceability-matrix.md` bỏ sót `339` dòng danh mục/điều kiện viết liền hoặc bảng/đạn chưa tách (`08.03/PR,WR,TR,AR,OR`, `08.06/ASC..AAH-C`, `08.01/AEP..AEI`, `08.02/AL..AEM-C`, `08.04/ELP..AEL-C`, `08.05/TSC..ATS-C`, `08.07/RIM..ARS-C`, `08.08/OPT..APO-C`, cùng các thang phân cấp `08.12`, `08.14`–`08.18`), đồng thời gộp nhiều mục trên một dòng ở `ATS-P`, `ARS-P/R/FC/TU` và `APO-P/R/FC/TU`; toàn bộ phần bổ khuyết đã được ghi nhận vào **Supplement Register** của [08-requirement-traceability-matrix.md](specifications/08-requirement-traceability-matrix.md) và [08-autonomous-execution.md](research/08-autonomous-execution.md).
- **`VCP` Live Rule Migration Obligation (Module IX):** Quy tắc live `AGENTS.md` (Mục 2.2–2.3) & `ANTIGRAVITY.md` hiện hành vẫn giữ quyền `git add`/`git commit` thủ công cho Codex. Bảo toàn nguyên vẹn rule live hiện tại; ghi nhận làm yêu cầu migration cho Module IX / triển khai V2 tương lai.
- **Unresolved Decisions Kept Open:** Tài liệu thống nhất tiếp tục giữ các mục mở (`R0` delegated acceptance vs Codex acceptance; `/clear` session ID exception; giá trị mặc định cụ thể cho `EP1–EP4`, resource/retention limits tại `08.17` & `08.14`), không tự bịa mặc định hay xác nhận kỹ thuật.
- **Research vs Verification Boundary:** `DEC-115`..`DEC-132` phản ánh phê duyệt nghiên cứu/kiến trúc (`Approved C`), **không** đồng nghĩa đã audit V1 hay đã kiểm chứng runtime.


## Module IX — Approved decisions (Agent Rules, 12/12 Option C — Bounded Adaptive Hybrid)
| ID | Section | Approach | Status |
|---|---|---|---|
| DEC-133 | IX.1 | Bounded Adaptive Hybrid Rule Architecture (`ARA-P01–20`, `ARA-R01–40`, 5 delivery layers, no default rule engine) | Approved C |
| DEC-134 | IX.2 | Rule Hierarchy, Authority, Versioning & Exception Governance (`PH01–08`, `RAD01–05`, `RHA-P01–25`, `RHA-R01–65`) | Approved C |
| DEC-135 | IX.3 | Universal Agent Rules & Core Obligations (`UAR-P01–30`, `UAR-R01–108`) | Approved C |
| DEC-136 | IX.4 | Codex-Specific Bounded Adaptive Technical Supervision (`CSD01–03`, `CSR-P01–32`, `CSR-R01–96` — lossless recovery from Annex 09.04) | Approved C |
| DEC-137 | IX.5 | AGY Role-Specific Rules (`SL02–SL05`, `ARR-P01–36`, `AGC-R01–30`, `NER/HYR/CAR/FLR-R01–40`, `RTR-R01–12`) | Approved C |
| DEC-138 | IX.6 | Bounded Adaptive Context-Aware Rule Loading (`CRL-P01–36`, `CRL-R01–70`) | Approved C |
| DEC-139 | IX.7 | Structured Agent Communication & Reporting Rules (`ACOM-P01–40`, `ACOM-R01–90`) | Approved C |
| DEC-140 | IX.8 | Execution, Permission & Runtime Safety Rules (`DA0–4`, `DP0–4`, `EPS-P01–45`, `EPS-R01–120`) | Approved C |
| DEC-141 | IX.9 | Quality Assurance & Independent Verification Rules (`QAV-P01–45`, `QAV-R01–120`) | Approved C |
| DEC-142 | IX.10 | Git & Verified Code Preservation Governance (`GVP-P01–50`, `GVP-R01–138` incl. all-AI no direct stage/commit in automated workflows) | Approved C |
| DEC-143 | IX.11 | Rule Enforcement, Conflict & Immediate Execution Suspension (`REV-P01–52`, `REV-R01–152`) | Approved C |
| DEC-144 | IX.12 | Unified Agent Rules & Staged V2 Migration `M-C` (`AV-G01–08`, `AV-S01–12`, `URM-P01–56`, `URM-R01–160`) | Approved C |

### Module IX — Clarifications, Provenance & Open Decisions
- **Source `09.04` Lossless Recovery:** `09.04-codex-specific-rules.md` thiếu bản gốc rời trong `Downloads` và được khôi phục nguyên vẹn không mất mát từ `Source annex 09.04` của `09.00-unified-agent-rules-specification.md` theo ủy quyền tường minh (`32,036` bytes, `610` dòng, SHA-256 `739fc37716960002f29afe7918befc0e399b387e404071046fe483085f36f082`).
- **`GVP-R131–138` & `REV-R141–152` → `AV-G01–08` & `AV-S01–12`:** Bảo toàn đầy đủ ánh xạ chéo; giữ định ngữ `in automated workflows` của `GVP-R132–133` và bảo toàn `GVP-R138` (không tạo subsystem Git mới) vào `C07-R07` dù `09.12` chỉ có `AV-G01–08`.
- **`IX.6` (`09.06:L416`) vs `IX.10`:** Câu ví dụ rút gọn về Executor tại `09.06:L416` không nới lỏng lệnh cấm trực tiếp stage/commit đối với Codex và 4 slot AGY trong workflow tự động.
- **Open Decisions & Boundary:** Giữ nguyên trạng thái mở cho `R0` delegated acceptance, ngoại lệ `/clear` session ID, và ngưỡng `EP1–4`/tài nguyên/lưu trữ. `Approved ≠ Active`; live `AGENTS.md`/`ANTIGRAVITY.md`/`CLAUDE.md` giữ nguyên không sửa.


## Module X — Conservative Documentation Handover (`22` subsections / `23` source versions)
| ID | Scope | Summary | Status |
|---|---|---|---|
| DEC-145 | `DIR01–DIR10` | Personal greenfield V2 modular monolith, Windows 11 x64, no V1 repair/upgrade/migration/backward-compat, X.20 restricted native chat/comm reuse only, KISS/YAGNI, preserve I–IX/VCP governance | Approved (Handover Preserved) |
| DEC-146 | `UG01–UG06` / `UM01–UM20` | 6 logical responsibility groups (`X.22`) & 20 provisional unified mechanisms (`UM01–UM20`) — navigation/synthesis only, **not** validated canonical equivalence | Provisional / Handover |
| DEC-147 | `X.3` Dual Versions | Retain both `X.3` (612 IDs, working baseline) and `X.3-earlier` (598 IDs); 420 identical, 178 changed, 14 later-only (`SCOPE_SENSITIVE` = 14); no silent supersession | Open Adjudication |
| DEC-148 | `C01–C10` Conflicts | Escalate `C01–C10` (early V1 reuse vs `DIR04–07`, eager vs lazy sessions, Flexible clearing vs reuse, prevention vs detection, `X.3` ambiguity, etc.) to existing authority; `FV = NOT_EXECUTED`, `TU = UNRESOLVED`, `Implementation = NOT_AUTHORIZED` | Escalated / Open |


## Product Authority Directive — Research Baseline Closure (2026-12-11)
| ID | Scope | Directive | Status |
|---|---|---|---|
| DEC-149 | Research Closure & Next Phase | Accept existing Modules I–X documentation as the **research reference baseline** and **administratively close** the research/consolidation phase without another exhaustive semantic audit. Preserve all original docs, IDs, and unresolved items (`X.3` adjudication, `C01–C10`, `POC-01–74` = `UNVERIFIED`, Module X exhaustive semantic equivalence = `NOT_COMPLETE`) honestly without marking them verified/resolved. **Reuse existing working Codex and Antigravity connection mechanisms from V1** unless an actual compatibility issue requires changes. Do not treat every research requirement as mandatory for first-version implementation; resolve conflicts/unknowns only when directly affecting a required feature. Apply KISS/YAGNI; preserve essential governance, user control, code protection, and execution safety. **Next phase: UI/UX Design** (incremental technical design per actual feature; implementation not yet started). | Approved (Product Authority) |