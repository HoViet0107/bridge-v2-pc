# II — Agent Routing System

**Approved: 12/12, phương án C.** Research baseline tổng hợp từ quyết định đã ghi nhận và nội dung II.12 còn đầy đủ; không phải bản chép nguyên văn. Các ID chi tiết II.1–II.11 chưa đối chiếu được toàn văn; không tự tái tạo nội dung từng rule. Các schema, ngưỡng, ví dụ và cấu trúc implementation là tham chiếu nghiên cứu, chưa phải contract. Không cấp quyền sửa source.

## II.1 — Bounded Dynamic Task Classification
- TC01 Research → Researcher; TC02 Exploration → Explorer; TC03 Planning → Planner; TC04 Architecture → Architect; TC05 Implementation → Junior/Senior; TC06 Diagnosis → Debugger; TC07 Testing → Tester; TC08 Review → Independent Reviewer; TC09 Cross-validation → Secondary Reviewer; TC10 Audit → Auditor; TC11 Technical Decision → Codex; TC12 Deterministic Operation → Bridge.
- K0 unknown problem; K1 known problem/unknown root; K2 known root/no agreed solution; K3 known solution; K4 implemented; K5 verified. Phân biệt task đơn/composite, primary role và supporting activities; không gộp gate độc lập vào Executor.
- Deterministic-first chỉ với thao tác định nghĩa trước. Classification package ghi task, type, knowledge, evidence, constraints; Codex quyết định reclassification khi evidence thay đổi; agent không tự đổi role/scope.
- Tham chiếu TC-P01–08, TC-R01–12 (chưa khôi phục nguyên văn).

## II.2 — Adaptive Multi-dimensional Complexity Assessment
- CD01 Scope, CD02 Logic, CD03 Dependency, CD04 State & Concurrency, CD05 Integration, CD06 Domain, CD07 Verification, CD08 Reasoning.
- CX0 deterministic; CX1 simple; CX2 moderate; CX3 complex; CX4 highly complex. Baseline kết hợp dominant dimension, interaction và contextual floor; UNKNOWN hợp lệ. Codex quyết định có căn cứ, Bridge chỉ tính phần xác định.
- Đánh giá riêng assignment, review có thể khó hơn implementation. Decompose CX4 nhưng giữ kiểm định tích hợp. CA1 Quick, CA2 Standard, CA3 Deep; gộp trong routing. Không tự đổi effort/model, rollback hoặc hạ complexity vì quota.
- Tham chiếu CX-P01–10, CX-R01–14.

## II.3 — Adaptive Risk-based Governance
- RD01 Functional, RD02 Regression, RD03 Architecture, RD04 Security & Privacy, RD05 Data Integrity, RD06 Reliability, RD07 Performance, RD08 Dependency & License, RD09 Business & Financial, RD10 Operational & Authority.
- Severity, Likelihood (có UNKNOWN), Blast Radius, Detectability, Recoverability: thang 1–5. RK0 negligible đến RK5 extreme. Matrix tham chiếu S/L: [1,1,1,2,2]; [1,1,2,2,3]; [1,2,2,3,4]; [2,2,3,4,5]; [3,3,4,5,5]. Không dùng như công thức tuyệt đối.
- Risk floor theo tác động thực: shared utility RK2; contract/engine quan trọng RK3; auth/license/permission/lock/acceptance/rule enforcement RK4; irreversible severe RK5. Phân biệt inherent, expected residual, verified residual. Gate bắt buộc theo inherent/policy, không tự hạ sau mitigation.
- RK4 trong phạm vi duyệt có thể chạy với kiểm định mạnh; RK5 cần authorization cụ thể. Ngoài scope hỏi user bất kể risk. Risk register lưu assessment, mitigation, evidence, residual, acceptance/reopen. RA1–3 theo độ sâu. R0 delegated acceptance còn cần hòa giải với Codex acceptance.
- Tham chiếu RK-P01–12, RK-R01–18.

## II.4 — Bounded Evidence-driven Uncertainty Resolution
- UD01 Requirement, UD02 Scope, UD03 Codebase, UD04 Root Cause, UD05 Technical Knowledge, UD06 Solution, UD07 Environment, UD08 Impact, UD09 Verification, UD10 Authority & Rule.
- Evidence VERIFIED/SUPPORTED/INFERRED/ASSUMED/UNKNOWN/CONTRADICTED; confidence không thay evidence. UC0 determinate đến UC4 critical; blocking phụ thuộc hành động.
- Requirement → Codex/user; scope → Explorer/Planner; root → Debugger; technical → Researcher; solution → Architect; environment → Bridge/Researcher/Tester; impact → Explorer/Architect; verification → Tester; authority → Bridge/Codex/user.
- UR0 existing evidence, UR1 deterministic discovery, UR2 bounded investigation, UR3 deep investigation, UR4 authority resolution; không bắt buộc đi tuần tự. Evidence Sufficiency Gate kiểm tra objective/scope/rules/authority/prerequisites/criteria và risk controls.
- Assumption Register: owner, evidence, verification, consequence, blocking, status. Không giả định approval, permission, test pass, security, process/recovery state hay acceptance. Hypothesis → prediction → experiment → evidence → conclusion. Minimum Sufficient Investigation có budget/stop/escalation. Nếu thiếu evidence, inconclusive/block; task độc lập chỉ tiếp tục khi an toàn.
- Tham chiếu UC-P01–14, UC-R01–22.

## II.5 — Bounded Adaptive Role Selection
- Registry 14 roles theo học phần I; role definition gồm responsibility, task eligibility, inputs, allowed/forbidden capabilities, outputs, independence, entry/exit, escalation, version. Assignment chỉ thu hẹp quyền.
- RE01 task, RE02 knowledge, RE03 capability, RE04 permission, RE05 independence, RE06 workflow, RE07 output compatibility. Mandatory/Conditional/Optional/Ineligible. Minimum Sufficient Role Chain, supporting activities có giới hạn, không self-certify.
- Junior/Senior phân biệt trách nhiệm và autonomy, không phải model/effort. Trigger theo evidence, không keyword. Reassignment phải checkpoint, lưu evidence, Codex duyệt, không mang quyền cũ sang.
- RT01 deterministic, RT02 simple implementation, RT03 standard implementation, RT04 diagnosis & fix, RT05 research & decision, RT06 architecture & planning, RT07 critical implementation, RT08 disagreement, RT09 milestone audit. Template không cứng; Bridge validate, Codex chọn.
- Tham chiếu RS-P01–15, RS-R01–24.

## II.6 — Bounded Evidence-adaptive Model Selection
- Quyết định user: không benchmark model nội bộ, không smoke/capability benchmark, controlled exploration hay task thử để chấm điểm. Dựa trên thông tin chính thức Google, benchmark công bố và trải nghiệm cộng đồng đối chiếu; chưa thực hiện khảo sát nguồn ngoài trong baseline này. UNKNOWN nếu thiếu evidence. Passive tracking chỉ từ assignment thực.
- MC01 instruction following, MC02 logical reasoning, MC03 code understanding, MC04 code generation, MC05 architecture, MC06 debugging/RCA, MC07 research, MC08 testing, MC09 review, MC10 security, MC11 long context, MC12 tool reliability, MC13 structured output, MC14 uncertainty, MC15 self-verification, MC16 context discipline. CP1–5 hoặc UNKNOWN, không bịa điểm.
- ME01 role, ME02 capability, ME03 tool, ME04 context, ME05 output, ME06 independence, ME07 runtime, ME08 quota, ME09 policy, ME10 effort. Hard constraints trước preference. Model registry versioned: alias, runtime ID, version, effort, tools, context, quota group, evidence/last verified. Model diversity không đồng nghĩa independence.
- Codex Sol Low cố định; AGY Neon/Hydrogen/Carbon/flexible. Chọn model-effort chung, theo role/risk/complexity/context; quota fallback chỉ đã duyệt, không giả định pool riêng. Track quality, compliance, reliability, time, revisions, cost per accepted task; phân biệt model/runtime failure, sample bias và task comparability.
- Model Selection Package: task, assignment, role, assessment, model, basis, alternatives, constraints; alternatives không tự cấp quyền fallback.
- Tham chiếu MS-P01–18, MS-R01–28.

## II.7 — Bounded Adaptive Effort Selection
- Codex Sol Low cố định. Low/Medium/High/Extra High là mức logic; runtime support chưa xác minh. Effort Capability Registry: model ID, supported/default/runtime value, config method, restrictions, verification.
- EF01 complexity, EF02 risk, EF03 uncertainty, EF04 role, EF05 capability, EF06 context readiness, EF07 historical performance. Minimum sufficient effort, không luôn thấp nhất hay Extra High. CX0 không AI; CX1 Low–Medium, CX2 Medium–High, CX3–4 High–Extra High chỉ tham chiếu. Risk cao tăng QA, không mặc nhiên tăng mọi effort.
- Resolve Information Before Increasing Effort. FA01 reasoning → effort; FA02 capability → model; FA03 missing info → evidence; FA04 role → reassign; FA05 solution → diagnosis/design; FA06 compliance → violation handling; FA07 runtime → recovery; FA08 resource → approved fallback/wait; UNKNOWN nếu chưa rõ.
- Continuity mặc định khi revision. Reassessment tại safe checkpoint, evidence lưu, Codex quyết định, runtime confirm, không reset budget hay mở quyền. Không hạ dưới yêu cầu vì quota. Track effort cùng model registry, không benchmark riêng.
- Tham chiếu EF-P01–15, EF-R01–26.

## II.8 — Bounded Context-aware Slot Selection
- SL01 Codex fixed thread Sol Low; SL02 Neon, SL03 Hydrogen, SL04 Carbon fixed model/session persistent; SL05 flexible model/role/effort, fixed session ID, clear after assignment. Slot/session/model/role/effort khác nhau.
- Bốn chiều state độc lập: connection, execution, resource, context. Eligibility: selected session, runtime ổn định, không unfinished assignment, model/effort/resource/rule/context/independence/permission hợp lệ, không uncertainty chưa giải quyết, sequential.
- AF0 none, AF1 project, AF2 module, AF3 task, AF4 assignment. Continuity cho revision/debug/reconnect/quota wait; không override independence. Flexible ưu tiên independence, clean context, cross-validation/dispute, fallback, normal.
- Reservation không phải permission/lock. Clear sau khi assignment safe, evidence/participation lưu và reset verified; không clear giữa assignment. Fixed compact khi cần. Không tạo session mới. Recovery reconnect cùng session, reconcile process/source/artifact trước transfer; không blind retry/rollback.
- Transfer package giữ assignment, old slot, reason, snapshot, completed/remaining, failed approaches, evidence, process, revision count, permissions. Không reset budget hoặc mở quyền. Codex chọn, Bridge validate.
- Tham chiếu SL-P01–18, SL-R01–30.

## II.9 — Context Selection (baseline giới hạn)
- Bounded Adaptive Context Selection theo danh mục đã ghi nhận. Mandatory rules luôn có; project knowledge chọn lọc; workflow/approved plan và task package theo scope; reasoning history tách biệt. Minimum sufficient context, context on demand, continuity chỉ khi còn hiệu lực.
- Flexible clear after assignment, preserve evidence/participation; không coi clear là xóa trách nhiệm. Blind review cần tránh kết luận executor trước independent report. Context stale phải revalidate; không dùng summary thay source/evidence. Bridge assembly xác định, Codex semantic decision.
- Manifest/version/hash, progressive retrieval và chi tiết invalidation cần đối chiếu nguồn gốc trước specification. Tham chiếu CT-P01–20, CT-R01–32 theo danh mục trước đó, chưa xác minh nguyên văn.

## II.10 — Conflict-aware Routing (baseline giới hạn)
- Bounded Participation-aware Conflict Routing. Participation Registry, Separation of Duties, No Self-certification, independence disclosure và conflict-aware reservation. Xét trách nhiệm thực tế, scope và session history, không chỉ model. Clear hoặc đổi model không xóa conflict.
- System audit có thể ghi nhận prior participation nhưng không độc lập xác nhận chính công việc mình làm. Nếu không có reviewer đủ điều kiện, Codex xử lý trong quyền hoặc checkpoint; không hạ mandatory independence. Bridge kiểm tra conflict xác định, Codex xử lý ngữ nghĩa.
- Tham chiếu CF-P01–22, CF-R01–36 theo danh mục trước đó; taxonomy/chi tiết rule chưa khôi phục.

## II.11 — Bounded Failure-driven Progressive Escalation (baseline giới hạn)
- Failure attribution trước escalation; không blind retry. Escalation có thể là effort, model, role, evidence, diagnosis, recovery hoặc authority, không chỉ tăng reasoning. Minimum sufficient escalation; fresh diagnosis khi lặp thất bại; evidence-based de-escalation.
- Max 5 implementation revision dùng chung, transport retry riêng (V1 ghi nhận 3/handoff; cần xác nhận V2 contract). Quota wait không tính revision. Không reset budget khi transfer. Fallback preapproved, eligibility và safe handover; không tự tạo session, không tự rollback, không chuyển Chief Supervisor.
- Runtime uncertainty phải reconcile trước reexecute; preserve locks đến safe stop. Checkpoint khi hết budget/quota hoặc thiếu authority. Independent tasks chỉ tiếp tục tuần tự nếu an toàn.
- FT01–16, ES0–5, EG01–14, ES-P01–25, ES-R01–42: danh mục ghi nhận, chưa khôi phục định nghĩa từng ID.

## II.12 — Bounded Hybrid Adaptive Routing
- 12 thành phần logic không phải 12 AI calls. User ultimate authority, Codex semantic decision, Bridge deterministic enforcement, AGY không tự approve. RL0 workflow policy, RL1 task, RL2 assignment, RL3 adaptive.
- Pipeline: readiness → input assembly → unified assessment → eligibility → optimization → decision package → validation → dispatch → monitoring → reassessment. Bridge prefilter metadata, Codex đánh giá TC/K/CX/RK/UC và role/model/effort/slot/context chung.
- RI01–18 lần lượt: Task Definition, Requirements, Scope, Acceptance Criteria, Rule References, Dependency State, Knowledge State, Relevant Evidence, Model Registry, Agent Slot State, Quota State, Participation History, Context State, Performance History, Failure History, Authorization, Budget State, Workspace State.
- RD01–12: Decision Identity, Assessment, Role Chain, Assignment Configuration, Context Policy, Permission Policy, Quality Requirements, Independence Requirements, Conditional Transitions, Escalation & Fallback, Budget & Stop Conditions, Decision Rationale.
- Hard constraints: authority/scope/rules/capability/permission/independence/session/locks/gates/budget. Soft preferences: model, token/time, continuity, history, quota distribution, utilization, handover, call count. Ưu tiên authority/safety → correctness/quality → completion/reliability → resource → time/convenience (thứ tự tham chiếu).
- Cost per accepted task = tổng routing+execution+verification+revision+supervision+recovery, kể cả task thất bại, chia số accepted. Quota khác đơn vị theo dõi riêng. Tối ưu toàn role chain, reserve reviewer đủ độc lập. Candidate = role/model/effort/slot/context.
- RP0 deterministic, RP1 quick, RP2 standard, RP3 deep (delegate evidence, Codex vẫn Low). RT01–09 templates. Batch chỉ khi plan/scope/requirements/dependencies/rules/gates/context đủ, không blocking uncertainty; ghi assumptions, không parallel. Conditional routing chỉ trigger xác định và preapproved. Direct revision đủ điều kiện không cần Codex mới.
- Reuse template, continuation còn hiệu lực, historical reference (không cấp quyền task mới). IV01–12: requirements, scope, rules, source/contract, dependency, complexity, risk/uncertainty, model/version/capability, slot/session, participation, context, budget/authorization. Phân biệt source change dự kiến và invalidation thực. Validate trước từng dispatch.
- CO01–08: unified decision, deterministic prefilter, batch, conditional, direct revision, evidence reuse, context on demand, event-driven reassessment. Codex gọi khi cần semantic decision/permission/dispute/acceptance; không gọi cho deterministic checks/reconnect/preapproved branches. Mô phỏng 52→32 calls (38.5%) chỉ minh họa, không đo token/quota.
- Passive learning: external evidence + actual workflow performance; không train model, không benchmark, không tự sửa policy. Metrics quality/resource/efficiency/reliability/governance. Registry lưu decision ID/parent/version/task/assessment/candidates/exclusions/route/authorization/evidence/policy/actual route/reassessment/resources/outcome/status.
- Lifecycle Prepared → Proposed → Authorized → Validated → Active → Monitoring → Completed → Archived; ngoại lệ Rejected/Suspended/Invalidated/Superseded/Blocked/Cancelled. Completed không phải Accepted. Planning read-only trước approval; Autonomous theo bounded delegation. Routing Inspector hiển thị rationale, evidence, configuration, permission, gates, history, budget; mockup chưa triển khai.
- KISS: Input Builder, Eligibility & Constraint Validator, Codex Decision Adapter, Policy Engine, Decision State Manager, Knowledge Store là nhóm logic, không mặc định crate/service/table riêng.

### II.12 Policies (đã phê duyệt)
- RT-P01: Unified Routing Decision
- RT-P02: Bounded Routing Authority
- RT-P03: Multi-level Routing Granularity
- RT-P04: Deterministic-first Routing
- RT-P05: Structured Routing Input
- RT-P06: Structured Routing Decision
- RT-P07: Hard Constraint Protection
- RT-P08: Multi-objective Optimization
- RT-P09: Cost per Accepted Task Optimization
- RT-P10: Global Role Chain Optimization
- RT-P11: Joint Candidate Evaluation
- RT-P12: Adaptive Routing Profiles
- RT-P13: Reusable Routing Templates
- RT-P14: Bounded Batch Routing
- RT-P15: Conditional Routing
- RT-P16: Controlled Decision Reuse
- RT-P17: Routing Decision Invalidation
- RT-P18: Decision Validity Gate
- RT-P19: Codex Call Optimization
- RT-P20: AGY Resource Optimization
- RT-P21: Passive Routing Learning
- RT-P22: Routing Performance Tracking
- RT-P23: Versioned Routing Decision Registry
- RT-P24: Routing Decision Lifecycle
- RT-P25: Shared Routing Across Modes
- RT-P26: Routing Explainability
- RT-P27: KISS Routing Architecture

### II.12 Rules (nguyên văn)
- RT-R01: Codex giữ quyền quyết định routing ngữ nghĩa.
- RT-R02: Bridge xác thực và thực thi quyết định.
- RT-R03: AGY không tự phê duyệt routing.
- RT-R04: Duy trì quyền quyết định cuối cùng của người dùng.
- RT-R05: Gộp các quyết định liên quan khi phù hợp.
- RT-R06: Ưu tiên xử lý xác định bằng Bridge.
- RT-R07: Không gọi AI cho thao tác xác định đã được duyệt.
- RT-R08: Sử dụng Routing Input Package có cấu trúc.
- RT-R09: Sử dụng Routing Decision Package có cấu trúc.
- RT-R10: Kiểm tra Hard Constraints trước Soft Preferences.
- RT-R11: Không đánh đổi rules để tiết kiệm tài nguyên.
- RT-R12: Không đánh đổi mandatory quality gate.
- RT-R13: Không đánh đổi independence.
- RT-R14: Tối ưu Cost per Accepted Task.
- RT-R15: Theo dõi riêng các loại quota không thể quy đổi.
- RT-R16: Tối ưu toàn bộ Role Chain.
- RT-R17: Đánh giá đồng thời role, model, effort, slot và context.
- RT-R18: Không bắt buộc mapping model–role cố định.
- RT-R19: Sử dụng routing profile phù hợp.
- RT-R20: Template không được ghi đè yêu cầu task.
- RT-R21: Chỉ batch các task đủ điều kiện.
- RT-R22: Batch Routing không cho phép chạy song song.
- RT-R23: Conditional Routing phải được phê duyệt trước.
- RT-R24: Xác minh trigger trước khi thực hiện transition.
- RT-R25: Chỉ tái sử dụng quyết định còn hiệu lực.
- RT-R26: Historical decision không tự cấp quyền cho task mới.
- RT-R27: Đánh giá lại khi có evidence làm thay đổi routing.
- RT-R28: Xác minh Decision Validity trước dispatch.
- RT-R29: Không bỏ qua budget khi tái sử dụng quyết định.
- RT-R30: Không tạo session mới tự động.
- RT-R31: Duy trì Sequential Agent Execution.
- RT-R32: Duy trì Single Writer Policy.
- RT-R33: Không tự chuyển quyền Chief Supervisor.
- RT-R34: Không tự hạ chất lượng vì quota.
- RT-R35: Sử dụng passive performance tracking.
- RT-R36: Không xây dựng benchmark model nội bộ.
- RT-R37: Không tự thay đổi routing policy.
- RT-R38: Lưu decision version và evidence.
- RT-R39: Lưu cả routing dự kiến và routing thực tế.
- RT-R40: Phân biệt Routing Completed và Task Accepted.
- RT-R41: Planning Mode không tự cấp quyền implementation.
- RT-R42: Autonomous Mode tuân thủ bounded delegation.
- RT-R43: Cho phép kiểm tra lý do lựa chọn agent.
- RT-R44: Không suy diễn dữ liệu UNKNOWN thành PASS.
- RT-R45: Không tạo service độc lập cho mọi policy.
- RT-R46: Giữ kiến trúc routing đơn giản và có khả năng audit.

## Consolidation status
Approved research 12/12. Baseline saved; exact source reconciliation PARTIAL. II.1–II.11 chưa có toàn văn policy/rule; II.12 lưu đủ 27 tên policy và 46 rule. Không tuyên bố đã lưu nguyên văn 204 policies/330 rules. Không benchmark model nội bộ; technical validation runtime riêng, chỉ khi user duyệt. Không sửa app/rules.


---

## Verified Incremental Code Preservation Policy (VCP Amendment — Approved)
- Áp dụng yêu cầu kiểm định độc lập trước khi commit dựa trên participation history và risk floors hiện có.
- Tái sử dụng bằng chứng kiểm định hợp lệ nếu còn hiệu lực và khớp chính xác với commit candidate.
- **Không** tạo thêm vai trò/agent `Git Manager` riêng và **không** gọi AI chỉ để thực thi các lệnh Git tất định.
- Chuyển các quyết định kỹ thuật/ranh giới commit mơ hồ về thẩm quyền kỹ thuật hiện có (Codex).