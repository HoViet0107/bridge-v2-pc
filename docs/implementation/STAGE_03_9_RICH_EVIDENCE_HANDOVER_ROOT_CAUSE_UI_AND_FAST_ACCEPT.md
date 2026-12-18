# Bridge V2 — Stage 3.9: Rich Structured Evidence Handover (`3,600 B`), Explicit Root-Cause Banner/Inspector Reasons & 1-Click `DA3` Fast-Track Acceptance Override

## 1. Root-Cause Diagnosis (Production Incident `TASK-4A8708` / `GPU-OE-02-A`)

1. **`180`-Byte Evidence Handover Truncation Blindness (`v2/src/runtime/mod.rs:8942–8961`):**
   - `Carbon` (`OP-VER-162F16`, `IndependentVerification`) produced a complete ~4 KB verification report with Sections `1`, `2` (`22/22` toolchain files + `58/58` clean `RapidOcrOnnx 1.2.3` upstream source files), and `3`, ending with `VERDICT: PASS`.
   - `spawn_live_orchestrated_turn` truncated `final_body` to `180 bytes` (`let mut end = s.len().min(180);`) and flattened newlines (`replace('\n', " ")`) + `| VERDICT: PASS`.
   - Because `180` bytes of UTF-8 Vietnamese Markdown is barely one heading + half a sentence, `Codex` (`TechnicalReview`) only received the start of Section 1 inside `[Prior Operation Evidence]` and issued a false `VERDICT: REVISE — Cung cấp phần kết quả của Carbon về toolchain và cây nguồn sạch, kèm sai lệch nếu có`, triggering 2 consecutive revision cycles and halting at `Mandatory Reassessment Required`.

2. **Opaque Root-Cause UI on `Workflows` Banner & `InspectorPanel` (`v2/src/main.rs:4202–4416`):**
   - When `needs_reassessment` (`task.reassessment_required && !task.reassessment_completed`) fired, `v2/src/main.rs:4405–4415` ignored `task.blocker_reason` and showed a generic string (`"Yêu cầu Tái đánh giá Bắt buộc: TASK-4A8708 đã thất bại sửa đổi 2 lần liên tiếp. Vui lòng xem lại nguyên nhân gốc trước khi tiếp tục."`), hiding *who* requested revision and *why*.
   - Selecting a queued `ReviseImplementation` card (`7. Sửa đổi`) in `Workflows` showed `"Chưa có kết quả — bước này đang chờ tới lượt thực thi"` without surfacing the exact `VERDICT: REVISE / FAIL` reason from Step 6 (`Codex`) or Step 5 (`Carbon`).
   - Three callbacks (`on_wf_banner_requeue`, `on_wf_banner_reassess`, `on_wf_banner_accept_tech` in `v2/src/main.rs:6725–6900`) still emitted English-only banner messages.

3. **Missing 1-Click `DA3` Fast-Track Acceptance When `IndependentVerification` Already Passed (`GOV-G01` `DA3 > DA2`):**
   - When `IndependentVerification` (`Carbon`) already completed with `PASS` (no revision verdict) and `Codex` queued a redundant revision cycle (`7. Sửa đổi -> 8. Kiểm chứng -> 9. Duyệt kỹ thuật`), the Product Authority (`DA3`) had no 1-click control on `Workflows` / `Bảng thông tin` to accept the already-verified work, retire the unexecuted trailing revision steps, bind `verified_digest_json` (`EIC12`), and complete the task cleanly without wasting 3 more AI turns.

---

## 2. Authorized Scope & Technical Specification

### Deliverable 1 — Smart Multi-Section `3,600`-Byte Evidence Handover (`v2/src/runtime/mod.rs`, `v2/src/orchestration/mod.rs`, `v2/src/orchestration/plan.rs`)

1. **`build_structured_operation_evidence_summary(final_body: &str, op_id: &str, end_kind: TurnEndKind) -> String` in `v2/src/runtime/mod.rs`:**
   - Replace lines `8939–8961` in `spawn_live_orchestrated_turn` with `build_structured_operation_evidence_summary(&final_body, &op_id, outcome.end_kind)`.
   - Behavior:
     - If `final_body.trim().is_empty()`, return `format!("{} ended with {:?}.", op_id, end_kind)`.
     - Normalize CRLF (`\r\n` -> `\n`) and collapse 3+ consecutive blank lines into `\n\n`, preserving multi-line Markdown headings, bullets, numbered lists, file paths, and SHA-256 digests!
     - **Cap:** `MAX_EVIDENCE_SUMMARY_BYTES: usize = 3_600` (`~850–900` tokens — compact for token efficiency while preserving 100% of typical 3–4 KB `Carbon` / `Neon` / `Codex` reports).
     - If `normalized.len() <= 3_600`: return `normalized` intact (zero information loss!).
     - If `normalized.len() > 3_600`:
       - Take **Head** up to `2,250` bytes on a clean UTF-8 + newline boundary (falling back to char boundary).
       - Take **Tail** up to `1,100` bytes on a clean UTF-8 + newline boundary from the end of `normalized` (guaranteeing final conclusions and any trailing `VERDICT: ...` line are 100% preserved).
       - Scan the omitted middle slice `normalized[head_end..tail_start]` for Markdown section headings (`#`, `##`, `###`, `####`) or bold numbered section lines, collecting up to `8` concise heading titles (`<= 220` bytes total) into a middle bridge marker:
         `\n\n[... Đã lược bớt phần giữa để tối ưu token; các mục có trong báo cáo gốc: <headings> ...]\n\n` (or `[... Middle detail condensed for token efficiency ...]` when no headings exist).
       - Ensure if an explicit `VERDICT:` line existed anywhere in `normalized` and is somehow not in `head` or `tail`, append `\n<verdict_line>` at the very end.

2. **Multi-Line Formatting in `[Prior Operation Evidence]` (`v2/src/orchestration/mod.rs:2912–2922`):**
   - When `prev.evidence_summary` contains newlines (`\n`), format the entry cleanly as a structured block so `diff_note` is clearly visible at the header line and the multi-line report sits cleanly underneath:
     ```rust
     if prev.evidence_summary.contains('\n') {
         prior_evidence.push(format!(
             "### Prior Step {} ({} by {}){}\n{}",
             prev.operation_id,
             prev.kind.label(),
             prev.slot_id.display_name(),
             diff_note,
             prev.evidence_summary.trim()
         ));
     } else {
         prior_evidence.push(format!(
             "- {} ({} by {}): {}{}",
             prev.operation_id,
             prev.kind.label(),
             prev.slot_id.display_name(),
             prev.evidence_summary,
             diff_note
         ));
     }
     ```
   - Keep `is_blind_verification && prev.kind.is_write_capable()` (`CAP-P15` / `CAP-R37` Blind-First withholding) 100% unchanged!

3. **Clean Verdict Reason Extraction (`v2/src/orchestration/plan.rs:1251–1286`):**
   - Verify `response_requests_revision(text)` works cleanly on multi-line `3,600`-byte text (it already scans `.lines().rev()`) and add a public helper `extract_clean_verdict_reason(raw: &str) -> String` (or clean formatting helper) that strips redundant prefixes like `"REVISE — "`, `"REVISE: "`, `"REVISE - "`, `"FAIL — "` when displaying human-readable reasons in UI banners while keeping `response_requests_revision` backward-compatible with all existing tests.

---

### Deliverable 2 — Explicit Root-Cause Display on `Workflows` Banners & `InspectorPanel` (`v2/src/main.rs`, `v2/ui/components/inspector.slint`)

1. **Extract Exact Latest Revision / Blocker Root Cause Helper (`extract_task_latest_revision_or_halt_reason` in `v2/src/main.rs`):**
   - Given `(task, &task_ops, vi)`:
     - Inspect completed `TechnicalReview` / `IndependentVerification` steps in reverse order for `response_requests_revision(&op.evidence_summary)` (identifying the exact step number, slot name e.g. `Bước 6 · Codex` or `Bước 5 · Carbon`, and the exact clean reason after `REVISE` / `FAIL`).
     - Fallback to parsing `task.blocker_reason` (e.g. `"Mandatory reassessment required after 2 consecutive revision failures (...)"` or `"Revision requested by Codex (...)"`).

2. **`reassessment` Banner Root-Cause Clarity (`v2/src/main.rs:4402–4416`):**
   - Instead of generic `"Yêu cầu Tái đánh giá Bắt buộc: TASK-4A8708 đã thất bại sửa đổi 2 lần liên tiếp. Vui lòng xem lại nguyên nhân gốc trước khi tiếp tục."`, show the exact root cause right on the banner:
     - Vietnamese (`vi == true`):
       - With extracted source & reason:
         `"Yêu cầu Tái đánh giá Bắt buộc ({task_id} — 2 lần yêu cầu sửa liên tiếp) · Lý do gần nhất ({source_label}): {clean_reason}"`
       - Fallback if no specific reason exists: existing localized text.
     - English (`vi == false`):
       - `"Mandatory Reassessment Required ({task_id} — 2 consecutive revision requests) · Latest reason ({source_label}): {clean_reason}"`

3. **`InspectorPanel` Root-Cause & Queued Revision Visibility (`v2/src/main.rs:2515–2595`, `4202–4247`):**
   - When `needs_reassessment` is true on `task`:
     - Set `inspector_readiness_summary` to `"Tạm dừng — Yêu cầu Tái đánh giá (2 lần sửa liên tiếp)"` (EN: `"Paused — Mandatory Reassessment Required"`), `inspector_readiness_tone = "amber"`, and `inspector_readiness_blocker` to the exact localized root cause (`"Lý do dẫn tới tạm dừng ({source_label}): {clean_reason}"`) so `Bảng thông tin` ALWAYS shows the exact reason regardless of which node is clicked!
   - When `op.kind == OperationKind::ReviseImplementation` (e.g., `7. Sửa đổi`), update `derive_localized_step_objective` / `localize_operation_outcome_display` (or pass `&task_ops` into a helper) so:
     - `Nhiệm vụ bước này` (`step_objective`) or `Trạng thái bước hiện tại` (`objective` when not yet executed) explicitly includes the triggering review/verification reason from the immediately preceding completed review/verification step (e.g., `"Yêu cầu sửa từ Bước 6 (Codex): Cung cấp phần kết quả của Carbon về toolchain và cây nguồn sạch..."`)! That way clicking `7. Sửa đổi` immediately tells the user *what* Step 7 is supposed to fix!
   - Also auto-focus `sel_idx` (`v2/src/main.rs:4156–4174`): when `sel_idx < 0 && snap.app_settings.auto_sequence_highlight && needs_reassessment`, select the earliest pending `ReviseImplementation` (or latest completed review step) so `Bảng thông tin` opens directly to the relevant step instead of `"Chọn một bước"`!

4. **Bounded Scrollable Outcome Box + Copy Button in `InspectorPanel` (`v2/ui/components/inspector.slint:673–734`):**
   - Since `op.evidence_summary` can now be up to `3,600` bytes (`~40–60` lines), an unbounded `Text` inside `InspectorPanel` would push `Nghiệm thu tác vụ` and `Ngân sách dùng chung` far down.
   - Add a compact `Chép` (`Copy`) pill button next to `🌐 Dịch TV` on `Kết quả thực hiện:` (`clicked => { root.copy-artifact-content(root.selected-node.objective); }`).
   - When `root.selected-node.has-outcome` is true, render `root.selected-node.objective` inside a clean `Rectangle` with bounded `max-height` / fixed comfortable scrollable height when long (e.g., if `dispatched-prompt` uses `height: 156px` `ScrollView`, for `objective` use a `ScrollView` of `height: 184px` when `root.selected-node.has-outcome` and a compact auto-height box when `!root.selected-node.has-outcome`, and similarly bound `translated-vi` in a `height: 164px` `ScrollView` so long Vietnamese translations scroll smoothly too!).
   - Keep `AuxRowModel` single-line summaries in `v2/src/main.rs` truncated cleanly to `~200` chars (collapse `\n` to `" "`) so bottom auxiliary log rows stay single-line!

5. **Localize Remaining Banner Feedback Callbacks (`v2/src/main.rs:6718–6910`):**
   - Localize `on_wf_banner_requeue`, `on_wf_banner_reassess`, and `on_wf_banner_accept_tech` using `let vi = is_vi(&rt.snapshot());`.
   - In `on_wf_banner_reassess`: after `rt.reassess_orchestrated_task(...)` succeeds, if `rt.snapshot().orchestration.control.execution_mode.auto_continues_after_operation()` (`APM03` / `APM04`) and `!rt.snapshot().orchestration.control.manual_pause_active`, automatically call `let _ = rt.step_next_orchestration(&ws);` so automatic workflows resume Step 7 immediately upon reassessment confirmation, while manual mode (`APM01` / `APM02`) displays `"Đã ghi nhận tái đánh giá cho {task_id}. Nhấn Chạy Bước để tiếp tục Bước Sửa đổi, hoặc nhấn Chốt Đạt nếu kết quả Kiểm chứng trước đó đã đủ."`!

---

### Deliverable 3 — 1-Click Product Authority (`DA3`) Fast-Track Acceptance Override (`✓ Chốt Đạt & Bỏ qua Sửa đổi thừa`)

1. ** Eligibility Helper & Runtime Execution (`v2/src/runtime/mod.rs`):**
   - Helper `pub fn can_fast_accept_verified_task(snap: &RuntimeSnapshot, task_id: &str) -> bool` (or method on `RuntimeManager` + pure snapshot helper for `sync_orchestration_projection`):
     Returns `true` iff ALL of the following hold:
     1. `task` exists, `task.state != TaskState::Completed`, `task.state != TaskState::Cancelled`.
     2. `snap.active_operations() == 0` and `snap.orchestration.control.active_execution_op_id.is_none()`.
     3. Zero unresolved `Unknown` / unconfirmed-stop operations and zero `UncertainReconciliationRequired | Suspended` workspace ownerships.
     4. At least one operation on `task_id` has `op.kind == OperationKind::IndependentVerification && op.state == OperationState::Completed` AND `response_requests_revision(&op.evidence_summary).is_none()` (i.e., `Carbon` / Independent Verifier actually completed and did **not** issue `FAIL` / `REVISE`!).
     5. Either `task.reassessment_required && !task.reassessment_completed` OR there is at least one unexecuted revision-cycle operation on `task_id` (`ReviseImplementation` / subsequent `IndependentVerification` / `TechnicalReview` in `Queued | Ready | Waiting | Blocked` after that passing `IndependentVerification`), so this button only appears when a passing `IndependentVerification` was followed by a queued revision loop (never before initial verification!).
     6. If `!task.target_paths.is_empty()`, `verify_all_target_files_exist_non_empty(&task.workspace_path, &task.target_paths).is_ok()`.

   - Method `pub fn accept_verified_work_and_skip_queued_revision(&self, task_id: &str) -> Result<OrchestratedTask, String>`:
     1. Re-verify all 6 safety invariants under lock / disk check (fail-closed with localized Vietnamese/English error if violated).
     2. Compute live `compute_target_files_digest_manifest(&ws_path, &target_paths)` -> `verified_digest_json` so VCP `EIC12` has exact live cryptographic file binding of the verified target files on disk.
     3. Find all unexecuted operations on `task_id` (`!matches!(op.state, OperationState::Completed | OperationState::Cancelled)`):
        - Transition each to `OperationState::Cancelled`, `stop_confirmed = true`, `waiting_reason = None`, `blocker_reason.clear()`, `evidence_summary = "Bỏ qua bởi Người dùng (DA3): Bước Kiểm chứng Độc lập trước đó đã Đạt (PASS)."`, `completed_at = Some(now)` (and deactivate any active `TaskAssignment` on those unexecuted ops).
     4. Record a durable `GovernanceDecisionRecord` (`GOV-G01`, `AuthorityTier::Da3ProductAuthority`, `PermissionOutcome::Allowed`, explanation `"[DA3 Fast-Track Acceptance] Product Authority accepted verified work and retired redundant revision cycle after passing IndependentVerification."`) + audit event `"DA3-FAST-ACCEPT"`.
     5. Update `task`:
        - `task.reassessment_required = false;`
        - `task.reassessment_completed = true;`
        - `task.consecutive_revision_failures = 0;`
        - `task.blocker_reason.clear();`
        - `task.verified_digest_json = verified_digest_json;`
        - `task.technical_accepted = true;` (satisfied via explicit higher-authority `DA3` override after verified `PASS`, preserving `IV.9` audit trail)
        - `task.user_accepted = true;`
        - `task.state = TaskState::Completed;`
        - `task.updated_at = now;`
     6. Update `orchestration.control.control_state = OrchestrationControlState::Completed` (if not manually paused) and `last_feedback`.
     7. Persist all retired `RuntimeOperation`s, deactivated `TaskAssignment`s, `GovernanceDecisionRecord`, `OrchestratedTask`, and `OrchestrationControl` to SQLite, call `self.sync_task_bridge_docs(&task.task_id)`, post a concise audit notice to Group Chat / Codex context if helpful (or event log), and `self.emit()`.

2. **UI Wiring on `WorkflowsPage` & `InspectorPanel` (`v2/ui/pages/workflows.slint`, `v2/ui/components/inspector.slint`, `v2/ui/app.slint`, `v2/src/main.rs`):**
   - Add `in-out property <bool> wf-can-fast-accept-verified: false;` and `callback wf-fast-accept-verified();` on `MainWindow` (`v2/ui/app.slint`), wired to `WorkflowsPage` and `InspectorPanel`.
   - On `WorkflowsPage`:
     - Inside the action buttons of the contextual banner (`v2/ui/pages/workflows.slint:461–473`), whenever `root.can-fast-accept-verified` is `true` (especially on `banner-kind == "reassessment"` or when paused on a queued revision step!), render a prominent green button right alongside `Ghi nhận tái đánh giá (Ngân sách 2)`:
       - Vietnamese: **`✓ Chốt Đạt & Bỏ qua Sửa đổi thừa`**
       - English: **`✓ Accept Verified & Skip Revision`**
   - On `InspectorPanel` (`v2/ui/components/inspector.slint`, near `Nghiệm thu tác vụ` or right below the readiness blocker box):
     - When `root.can-fast-accept-verified` is `true`, render a clear action button:
       - Vietnamese: **`✓ Chốt Đạt & Bỏ qua Sửa đổi thừa (Đã PASS Kiểm chứng)`**
       - English: **`✓ Accept Verified Result & Skip Redundant Revision`**
   - In `on_wf_fast_accept_verified` (`v2/src/main.rs`):
     - Call `rt.accept_verified_work_and_skip_queued_revision(&tid)` and show localized green confirmation banner (`"✓ Đã chốt nghiệm thu {task_id} theo kết quả Kiểm chứng Độc lập (PASS) và hủy các bước sửa đổi thừa."`, or automatically surface `vcp-commit` banner when `vcp_local_commit_enabled` is on!).

---

## 3. Required Regression Tests (`v2/src/orchestration/tests.rs` or `v2/src/main.rs`)

1. **`stage39_structured_3600b_evidence_handover_prevents_codex_truncation_blindness`:**
   - Construct a realistic `~3,400`-byte multi-section Vietnamese `Carbon` `IndependentVerification` report modeled on `TASK-4A8708` (`GPU-OE-02-A`: Section 1 Manifest, Section 2 Toolchain `22/22` `keyFiles` & `RapidOcrOnnx 1.2.3` `58/58` clean upstream files, Section 3 Minor observation, trailing `VERDICT: PASS`), plus a `> 5,000`-byte report case.
   - Verify `build_structured_operation_evidence_summary`:
     - Preserves `100%` of Sections 1, 2, 3, and `VERDICT: PASS` for the `~3,400`-byte report (instead of cutting at `180` bytes!).
     - For the `> 5,000`-byte report, stays `<= 3,750` bytes, preserves UTF-8 boundaries, lists omitted middle `####` section headings, and preserves the trailing `VERDICT:` line intact.
   - Verify `assemble_operation_dispatch_prompt` for `Codex` (`TechnicalReview`) includes Section 2 (`toolchain` + `RapidOcrOnnx 1.2.3`) and `VERDICT: PASS` inside `[Prior Operation Evidence]` while keeping Blind-First withholding (`CAP-P15`) intact for `IndependentVerification`!

2. **`stage39_reassessment_banner_exposes_exact_revise_reason_and_da3_fast_accept_skips_redundant_revision`:**
   - Simulate `TASK-4A8708` where `ImplementChange` (`Neon`) and `IndependentVerification` (`Carbon`, `VERDICT: PASS`) completed on valid workspace target file(s), followed by 2 `TechnicalReview` `VERDICT: REVISE — Cung cấp phần kết quả của Carbon về toolchain và cây nguồn sạch` outcomes that queued `7. Sửa đổi -> 8. Kiểm chứng -> 9. Duyệt kỹ thuật` and triggered `reassessment_required = true`.
   - Verify UI projection (`sync_window_projection` / root-cause extractor) surfaces the exact `Codex` reason (`"Cung cấp phần kết quả của Carbon về toolchain và cây nguồn sạch"`) in `wf_banner_text` and `inspector_readiness_blocker`, and sets `wf_can_fast_accept_verified == true`.
   - Call `rt.accept_verified_work_and_skip_queued_revision(&task_id)`:
     - Verify queued steps `7..9` become `Cancelled` (`stop_confirmed == true`), `task.reassessment_required == false`, `task.technical_accepted == true`, `task.user_accepted == true`, `task.state == TaskState::Completed`, and `task.verified_digest_json` is non-empty and matches the target file SHA-256 on disk!

---

## 4. Guardrails
- Do **NOT** modify `v2/Cargo.toml`, `v2/Cargo.lock`, V1 `crates/`, operational `AGENTS.md` / `.antigravity` / skill files, or `%LOCALAPPDATA%\BridgeV2\state\bridge-v2.sqlite`.
- Do **NOT** run mutating Git commands, launch GUI windows, take screenshots, or kill running `bridge-v2.exe`.
- Preserve the Stage 3.7 embedded `square.jpg` PE `.exe` & window icon (`v2/build.rs` + `v2/ui/assets/app-icon.ico`).
- Run `cargo test` (`0` warnings, all tests passing) and `powershell -ExecutionPolicy Bypass -File scripts/build-portable-release.ps1` inside `v2/`.
