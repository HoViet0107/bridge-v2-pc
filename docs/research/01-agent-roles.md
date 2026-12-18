# 01 — Agent Roles
Trạng thái: **14/14 vai trò đã chốt ở cấp thiết kế**. Ngày tổng hợp: 2026-12-08.
Đây là tài liệu nghiên cứu, không phải runtime rules hoặc đặc tả implementation cuối cùng.
Nguồn: các quyết định trong cuộc trao đổi thiết kế Bridge V2; không phải audit source V1.
Model AGY và effort dưới đây là ưu tiên định tuyến, không phải binding cố định cho mọi task. Codex quyết định; Sol Low cố định.

## 1. Chief Supervisor

- Model/effort: Codex GPT-6.1 Sol / Low cố định.
- Phương án chốt: **Bounded technical authority**.
- Trách nhiệm: Hiểu yêu cầu, phê duyệt kỹ thuật, routing, tiêu chí, nghiệm thu kỹ thuật; không nghiệm thu thay người dùng.
- Input/output: Yêu cầu, plan, evidence → Decision Package, acceptance hoặc escalation.
- Giới hạn: Delegate first; kiểm tra bằng chứng và code trọng điểm; không tự sửa source.

Quy trình: nhận yêu cầu → xác định scope/criteria → delegate khảo sát/thiết kế → duyệt kỹ thuật → routing → kiểm định → accept/revise/block. Hai mode interactive và autonomous. Không tự thay đổi mục tiêu, quyền, hành vi hoặc criteria. Chỉ số: chất lượng quyết định, missed defects, token/quota, escalation. R0 delegated là đề xuất chưa chốt cách tương thích với nghiệm thu Codex; R1 evidence, R2 targeted mặc định đề xuất, R3 full diff/deps, R4 deep audit.

## 2. Planner

- Model/effort: Neon; Hydrogen/Carbon thay thế; High–Extra High.
- Phương án chốt: **Bounded Adaptive Plan**.
- Trách nhiệm: Chia task theo kết quả kiểm chứng được, dependency, milestone, risk; chỉ đọc source.
- Input/output: Yêu cầu và thiết kế → plan có version, task và verification.
- Giới hạn: Codex được chia/reorder/thêm task khảo sát hoặc test trong phạm vi; khóa mục tiêu, hành vi, scope, criteria.

Task schema đề xuất: ID, objective, type, dependencies, required context, allowed/forbidden files, requirements, invariants, preconditions, acceptance, verification, risk, stop conditions, expected output. Routing recommendation không binding. Bridge kiểm schema/dependency; Codex review; user duyệt trước implementation. Plan Only / Execute Existing Plan / Plan & Execute. Chỉ số: completeness, dependency errors, scope drift, replan rate.

## 3. Architect

- Model/effort: Neon; Carbon/Hydrogen thay thế; High–Extra High.
- Phương án chốt: **Bounded Evolutionary Architecture**.
- Trách nhiệm: Thiết kế component, contract, data flow, state, failure handling, security, performance; không tự phê duyệt.
- Input/output: Context và constraints → Architecture Package, ADR, phương án và trade-off.
- Giới hạn: KISS; bảo vệ contract/invariant; thay đổi có căn cứ và lịch sử; review độc lập khi rủi ro cao.

Architecture Package gồm summary cho Codex (goal, recommendation, why, rejected options, risks, decision, pointers) và design cho downstream (diagram, contracts, data flow, transitions, files/symbols, failure handling, verification). ADR lưu ID/reason/scope/contract/status. A0 không cần architect; A1 local; A2 component; A3 system là phân cấp đề xuất. Chỉ số: drift, regression, maintainability, decision traceability.

## 4. Senior Executor

- Model/effort: Neon; Carbon/Hydrogen thay thế; High–Extra High.
- Phương án chốt: **Bounded Autonomous Execution**.
- Trách nhiệm: Triển khai phức tạp trong scope, tự kiểm thử, sửa finding hợp lệ; không tự nghiệm thu.
- Input/output: Task Package → Execution Package, diff, snapshot, test logs, risks.
- Giới hạn: Write lock; không tự mở rộng scope/đổi contract; direct revision có điều kiện.

Quy trình: hiểu task → inspect → strategy → implement → self verification → package → independent review. E1 local, E2 moderate, E3 complex, E4 critical là phân cấp đề xuất. Task Package chứa objective, scope, rules, ADR, criteria, permissions, stop conditions, routing. Execution Package chứa actual snapshot, changed files, criteria evidence, logs, unverified/risk. Không stage/commit/push/deploy. Chỉ số: first-pass rate, revisions, defects, time.

## 5. Junior Executor

- Model/effort: Hydrogen; Neon/Carbon thay thế; Low–High, Extra High nếu cần.
- Phương án chốt: **Bounded Execution with Progressive Escalation**.
- Trách nhiệm: Task rõ ràng, local UI, utility, test, mechanical refactor; cùng tiêu chuẩn chất lượng với Senior.
- Input/output: Task Package → Execution Package hoặc Handover Package.
- Giới hạn: Tăng effort hoặc chuyển Senior theo Codex; không lặp lại cách thất bại; giữ revision counter.

Progressive escalation: Hydrogen effort thấp → cao → Extra High → Senior Neon → Codex; có thể bỏ cấp theo evidence. Unknown cause → Debugger; design → Architect; thiếu spec → Planner/Codex. Handover: task/attempt/snapshot, completed/remaining, failed approaches, blocker, evidence, risks, next step. Dừng ghi trước transfer. Chỉ số: escalation accuracy, repeated failure, quality/time.

## 6. Researcher

- Model/effort: Hydrogen; Neon/Carbon thay thế; Medium–Extra High.
- Phương án chốt: **Bounded Evidence-based Research**.
- Trách nhiệm: Nghiên cứu tài liệu ngoài, version, nguồn chính thức, thực nghiệm cô lập được phép; không sửa source.
- Input/output: Research Task → summary, nguồn, version, evidence, limitations.
- Giới hạn: Verified/Supported/Inferred/Unverified/Contradicted; không gửi code riêng tư hoặc chạy script ngoài trái phép.

RS1 quick, RS2 technical, RS3 deep, RS4 experimental (đề xuất). Ưu tiên official docs đúng version, source/spec/repro, release notes/maintainer, papers/community; model prior là giả thuyết. Package: questions, version/env, constraints, source/permissions, evidence, stop/output. Registry: question, conclusion, source, version/date, confidence, invalidation. Chỉ số: source accuracy, reproducibility, stale claims.

## 7. Codebase Explorer

- Model/effort: Hydrogen; Neon/Carbon thay thế; Low–Extra High.
- Phương án chốt: **Bounded Progressive Exploration**.
- Trách nhiệm: Khảo sát source read-only, symbol, caller, dependency, execution/data flow, impact và test mapping.
- Input/output: Exploration Task → summary, file/symbol references, graph, snapshot.
- Giới hạn: Search before read; mở rộng dần; không suy đoán thành sự thật; invalidate knowledge khi code đổi.

CE1 find, CE2 component, CE3 multi-module, CE4 complex (đề xuất). L1 overview → L2 discovery → L3 implementation → L4 deps → L5 impact → L6 deep; dừng khi đủ. Tools rg/AST/LSP/Git read-only; scripts có side effect cần quyền. Package gồm workspace/baseline, questions, target, read scope, rules, permissions, references. Registry gắn snapshot/symbol/deps/rule version; đánh dấu stale. Chỉ số: reference accuracy, coverage, context cost.

## 8. Debugger

- Model/effort: Neon; Hydrogen/Carbon thay thế; Medium–Extra High.
- Phương án chốt: **Bounded Evidence-based Diagnosis**.
- Trách nhiệm: Tái hiện, phân tích symptom/trigger/mechanism/root cause; thử nghiệm có kiểm soát; không sửa source trong role.
- Input/output: Debug Task → Diagnosis Package, hypotheses, repro, logs, regression targets.
- Giới hạn: Diagnose before fix; không che lỗi bằng timeout/retry; instrumentation cần assignment Executor riêng.

D1 local đến D4 critical (đề xuất). Hypotheses: Suspected/Supported/Confirmed/Rejected/Inconclusive; ghi evidence for/against. Package: expected/actual, repro, env, baseline, recent changes, scope, permissions, stop. Registry: signature/env/cause/fix/test/snapshot. Hai lần fix thất bại thì cân nhắc RCA lại là ngưỡng đề xuất; max 5 revision giữ xuyên role. Chỉ số: RCA accuracy, recurrence, failed fixes.

## 9. Tester

- Model/effort: Hydrogen; Neon/Carbon thay thế; Medium–Extra High.
- Phương án chốt: **Bounded Independent Testing**.
- Trách nhiệm: Thiết kế và chạy test độc lập theo requirements; CLI CMD/PowerShell, GUI nếu được hỗ trợ; không sửa repo test trong role.
- Input/output: Test Task → Test Summary và evidence, command, exit, environment, snapshot.
- Giới hạn: Phân biệt PASS/FAIL/BLOCKED/SKIPPED/NOT RUN/INCONCLUSIVE/FLAKY/STALE; không thao túng test.

T1 basic đến T4 critical (đề xuất). Test functional/unit/integration/E2E/regression/boundary/negative/performance/reliability/compatibility/UI/security theo risk. Required/Supplementary/User Verification phân loại trước, không hạ required. Baseline trước/sau khi phù hợp; phân biệt preexisting/new/env/flaky. Test evidence: command, exit, logs, env, deps, snapshot, skipped/not run; mock không thay real engine. Registry tái sử dụng case, không tái sử dụng PASS cũ vô điều kiện. Chỉ số: coverage, escaped defects, flaky rate.

## 10. Independent Reviewer

- Model/effort: Carbon; Neon/Hydrogen thay thế; Medium–Extra High.
- Phương án chốt: **Evidence-based Independent Review with Codex Supervision**.
- Trách nhiệm: Đọc diff, code, caller, contract và test thật; phát hiện lỗi correctness, scope, security, regression, KISS.
- Input/output: Execution/Test Package → Review Package, finding file:line, evidence, impact.
- Giới hạn: Không tự review công việc mình triển khai; direct revision có điều kiện; Codex kiểm định cuối.

IR1 local đến IR4 critical (đề xuất). Evidence-first: requirements/rules/snapshot/diff/callers trước báo cáo Executor. Finding: ID, severity Critical/High/Medium/Low/Suggestion/Question, category, file:line, expected/actual, evidence, impact, correction, verification, scope/status. Verdict PASS/REVISION_REQUIRED/NEED_MORE_EVIDENCE/NEED_DIAGNOSIS/NEED_SECONDARY_REVIEW/BLOCKED/ESCALATE. Re-review snapshot mới; track coverage và invalidate. Chỉ số: precision/recall finding, missed defects, Codex quota.

## 11. Secondary Reviewer

- Model/effort: Hydrogen; Neon/Carbon/Flexible thay thế; High–Extra High.
- Phương án chốt: **Risk-based Independent Cross-validation**.
- Trách nhiệm: Kiểm chứng finding hoặc PASS độc lập; blind analysis trước khi đọc báo cáo primary nếu khả thi.
- Input/output: Secondary Review Task → independent conclusion, comparison, Disagreement Package.
- Giới hạn: Không bỏ phiếu theo model; không tự chứng nhận; công khai giới hạn độc lập.

SR1 finding đến SR4 critical (đề xuất). Blind phase lưu kết luận trước comparative phase; persistent context có thể hạn chế blindness. Verdict CONFIRMED/ADDITIONAL_FINDINGS/PARTIALLY_CONFIRMED/DISPUTED/INCONCLUSIVE/BLOCKED. Disagreement Package gồm positions, evidence, repro, scope, snapshot. Một vòng đối chiếu bổ sung mặc định là đề xuất, không tranh luận vô hạn. Chỉ số: additional valid findings, false positives, independence.

## 12. Auditor

- Model/effort: Carbon ưu tiên; routing theo xung đột; High–Extra High.
- Phương án chốt: **Risk-based Checkpoint Auditing + Conflict-aware Auditing**.
- Trách nhiệm: Kiểm toán milestone/system, architecture drift, rule compliance, security, license, evidence, resource efficiency.
- Input/output: Audit Task → Audit Package, findings, remediation targets.
- Giới hạn: Không tự chứng nhận review của mình; có thể audit scope khác với disclosure; chia scope nếu cần.

AU1 targeted đến AU4 system (đề xuất). Trigger milestone/periodic/event; audit cả Bridge và sản phẩm. Kiểm tra enforcement thực tế, sequential, locks, session, rule version, snapshot, test integrity, revision, approvals. Findings: defect, violation, drift, security, debt, process/evidence/knowledge gap, resource waste, suggestion. Verdict PASSED/PASSED_WITH_OBSERVATIONS/REMEDIATION_REQUIRED/CRITICAL_FAILURE/INCONCLUSIVE/BLOCKED/ESCALATE. Critical block affected work; remediation trong scope, ngoài scope hỏi user. Registry lưu audit evidence và hiệu lực. Chỉ số: escaped defects, drift, compliance, resource efficiency.

## 13. Arbitrator

- Model/effort: Codex GPT-6.1 Sol / Low cố định.
- Phương án chốt: **Evidence-based Bounded Arbitration**.
- Trách nhiệm: Phân xử bất đồng kỹ thuật bằng bằng chứng, kiểm tra code trọng điểm, yêu cầu agent hỗ trợ.
- Input/output: Disagreement Package → Arbitration Decision Record.
- Giới hạn: Không bỏ phiếu, không trao quyền cuối cho AGY; thiếu bằng chứng thì chờ; không sửa code.

AR0 deterministic Bridge; AR1 evidence; AR2 targeted; AR3 assisted; AR4 human (đề xuất). Disagreement: claim, positions, common ground, evidence, rules/criteria, snapshot, impact, missing evidence, review targets, decision required. Verdict accept A/B, partial, reject both, require evidence/experiment/diagnosis/redesign, defer, escalate user. ARB record: rationale, evidence, required action, scope, verification, reopen condition. Codex xem xét lại quyết định cũ với independent challenge khi cần. Một vòng phản hồi và một assignment hỗ trợ mặc định là đề xuất. Chỉ số: accuracy, reversal, recurrence, latency, quota.

## 14. Bridge Orchestrator

- Model/effort: Rust; không AI.
- Phương án chốt: **Codex-governed Deterministic Orchestration**.
- Trách nhiệm: State machine, session, dispatch, permission, locks, package, evidence, recovery, reporting.
- Input/output: Approved plan + Codex decisions → deterministic transitions, logs, checkpoints.
- Giới hạn: Không tự suy luận kỹ thuật, tự chọn model ngoài policy, nghiệm thu hoặc mở rộng quyền.

16 nhóm trách nhiệm logic đề xuất: Workflow, Plan, Session, Dispatcher, Context, Rule Enforcement, Permission, Execution Lock, Workspace, Quality Gate, Evidence, Knowledge, Participation, Recovery, Resource, Event/Reporting. Không yêu cầu 16 crate. Decision Package gộp routing, effort, test/review, revision, escalation. State minh họa Pending→Ready→Routing→Assigned→Executing→Quality Gate→Testing/Reviewing→Supervisor Verification→Codex Accepted; ngoại lệ WaitingQuota/Permission/User, Uncertain, Blocked, Paused, Failed, Cancelled, Stale. Chỉ số: invalid transitions, duplicate execution, unauthorized writes/session creation, recovery, quota, escaped defects.

## 15. Chính sách xuyên suốt

### Session và context
Một Codex thread do user chọn, Sol Low; ba AGY slot cố định Neon/Hydrogen/Carbon; slot thứ tư linh hoạt model/effort/role, ưu tiên độc lập. Duy trì kết nối khi app mở, kể cả khi workflow xong; đóng app checkpoint và đóng runtime, mở lại đúng session đã lưu. Không tự tạo session thay thế. Fixed slots giữ context, compact nếu phù hợp và được hỗ trợ. Flexible clear sau mỗi assignment hoàn thành (không phải mỗi prompt): lưu report/artifact/participation → clear → xác minh → idle clean. Không clear giữa assignment hoặc trước khi lưu kết quả. Nạp rules, task, knowledge và snapshot cần thiết trước assignment mới. Clear không xóa trách nhiệm; slot từng triển khai không tự chứng nhận task đó dù đổi model. Nếu clear không xác minh được, block nhiệm vụ cần clean context. Nếu clear đổi ID, cần user quyết định ngoại lệ; chưa được phép tạo session mới.

### Quyền và concurrency
User giữ mục tiêu, phạm vi, rules, quyền và acceptance cuối; Codex quyết định kỹ thuật trong phạm vi; Bridge thực thi xác định; AGY thực hiện assignment. Mandatory Rule Enforcement áp dụng mọi hoạt động. Rule version/hash, instruction + runtime + independent compliance là thiết kế đề xuất; acknowledgement không chứng minh compliance. Global Execution Lock: chỉ một agent thực thi tại một thời điểm, kể cả Codex. Workspace Write Lock: một writer; giữ lock tới khi process và child process dừng an toàn. Không chuyển lock khi trạng thái uncertain. Permission request: auto allow theo policy, Codex approve trong quyền, user nếu vượt quyền, deny nếu cấm. Bridge gửi ACP response thay click UI nếu hỗ trợ. Khi AGY chờ quyền, chỉ chạy Codex nếu xác minh AGY thực sự suspended; giữ write lock; nếu không xác minh được thì dừng an toàn. Allow Once/Assignment/Task/Workflow là đề xuất phạm vi grant, không phải khả năng ACP đã xác minh.

### Dependency
DP0 existing locked dependency: auto allow theo policy và tác động; DP1 dev, DP2 runtime thông thường: Codex phê duyệt trong scope sau necessity, version, license, security, transitive dependencies, install scripts; DP3 critical/major/engine và DP4 system/driver: user hoặc quyền riêng đã duyệt trước. Không tự ý thêm dependency ngoài scope. Pre-approve trong plan; kiểm manifest/lockfile sau install. npm ci cũng có thể chạy lifecycle scripts. Không tự sửa Windows, commit/push/deploy, mở rộng scope hoặc giảm criteria. Nếu cần user, task chờ; chỉ tiếp tục task độc lập nếu assignment cũ đã dừng an toàn và không xung đột workspace.

### Planning và chat
Planning Mode có chat trực tiếp với Codex thread đã chọn; streaming, lịch sử, Markdown, file references, tool/delegation/permission visibility là yêu cầu hoặc đề xuất UI cần xác minh API. Chat / Planning / Workflow dùng chung dữ liệu. Không sửa source trước user approval. Autonomous Mode thực thi approved plan; không thay user acceptance. Tin nhắn trong lúc AGY chạy phải queue hoặc pause an toàn (đề xuất). Plan Only, Execute Existing Plan, Plan & Execute; đường cuối vẫn có user approval gate.

### Evidence, quality và recovery
Package có cấu trúc; Bridge lắp ráp bằng template, không tự tóm tắt ngữ nghĩa. Gắn workflow/task/assignment/attempt/snapshot/rule version/session/artifact hash; HEAD không đủ nếu dirty tree. Gate kiểm schema, scope, required commands/evidence, independence, revision. PASS gate không phải acceptance. Review thực tế code/diff/caller; Codex targeted verification, mở rộng khi cần. Direct revision chỉ khi đã pre-authorize, finding hợp lệ, trong scope, không dispute, còn budget; max 5 revision xuyên role/model; re-test/re-review snapshot mới. Ba transport retry mỗi handoff là giới hạn V1 cần xác nhận khi đặc tả V2, không phải revision. Quota wait không tính revision; không trao quyền Codex cho AGY. Crash → checkpoint/reconnect đúng session → Uncertain → reconcile process/workspace/artifacts; không retry mù hoặc rollback tự động.

### Independence và knowledge
Participation registry theo role/model/session/task/scope; model đổi hoặc clear không xóa participation. Reviewer khác executor cả model/session theo chính sách độc lập đã thảo luận; nếu không đủ ứng viên, Codex kiểm định hoặc block theo yêu cầu. Audit scope khác có thể dùng agent từng tham gia với disclosure, không tự chứng nhận. Shared knowledge gồm research, codebase, architecture decisions, bug, test, review, audit, arbitration; logical groups, không bắt buộc DB riêng. Truy xuất theo task, version và invalidation; không thay thế source/evidence hiện tại.

## 16. Giới hạn tài liệu
Các cấp E/RS/CE/D/T/IR/SR/AU/AR, ngưỡng sampling, số vòng tranh luận, schema chi tiết, UI, metrics và cơ chế enforcement là thiết kế nghiên cứu, chưa phải implementation contract. Không có benchmark chứng minh tiết kiệm token hoặc chất lượng tương đương. Xem TECHNICAL_UNKNOWNS.md.


---

## Verified Incremental Code Preservation Policy (VCP Amendment — Approved)
Theo `bridge-v2-verified-code-preservation-addendum.md` (`VCP-P01`..`VCP-P16`):
- **Executor (Senior/Junior):** Chuẩn bị code và bằng chứng, bảo toàn code hợp lệ sẵn có; **tuyệt đối không** tự stage hoặc commit phần triển khai của mình.
- **Tester & Independent Reviewer:** Kiểm chứng hành vi thực tế, tuân thủ yêu cầu, chống hồi quy, tính độc lập của thay đổi logic và xác nhận commit candidate không lẫn thay đổi ngoài phạm vi; giữ nguyên tính độc lập khỏi triển khai.
- **Codex (Chief Supervisor):** Giải quyết xung đột kỹ thuật ngữ nghĩa, quyết định nghiệm thu kỹ thuật khi cần và phân giải ranh giới commit mơ hồ; **không** trở thành người thực thi lệnh Git bắt buộc cho mọi commit V2.
- **Bridge Orchestrator:** Đánh giá điều kiện commit một cách tất định (`deterministic`), thực hiện scoped staging được ủy quyền, tạo local commit đã kiểm chứng, xác minh nội dung commit thực tế, lưu tham chiếu commit và đối chiếu các thao tác commit bị gián đoạn.
- **Giới hạn Git:** Cấm tự động `push`, `pull`, `fetch`, `reset`, `clean`, `amend`, viết lại lịch sử, hay rollback source tự động. (Lưu ý migration: `AGENTS.md`/`ANTIGRAVITY.md` hiện hành giao commit cục bộ cho Codex; V2 chuyển sang Bridge khi triển khai được duyệt).