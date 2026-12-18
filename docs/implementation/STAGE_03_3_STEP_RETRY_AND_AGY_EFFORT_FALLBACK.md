# STAGE 3.3 — SELF-SERVICE FAILED STEP RECOVERY (`↻ CHẠY LẠI BƯỚC`) & AGY `THOUGHT_LEVEL` CAPABILITY FALLBACK

- **Author:** Carbon (External Development Coordinator & Technical Reviewer)
- **Assignee:** Neon (Implementation Executor)
- **Project Root:** `C:\Users\ADMIN\Videos\window-app\auto-vidisub\.future\codex-agy-bridge`
- **Implementation Root:** `v2/`

---

## 0. Root-Cause Diagnosis from Real Product Authority Usage (`TASK-AFBFB8`)

1. **Bug 1 — AGY `session/set_config_option` (`thought_level`) Hard-Fails Turn When Attached Session Model Does Not Offer `"high"` (`v2/src/adapters/agy.rs:1278–1370`):**
   - On `TASK-AFBFB8`, `OP-AFBFB8-01` (`1. Khảo sát`, `CX3 · medium`) succeeded on `Slot 3 · Neon` (whose bound native session runs model `"Orchestrator (Neon)"` / `"gemini-pro-orchestrator-neon"`).
   - When `OP-AFBFB8-02` (`2. Thực thi`, `CX3 · high`) dispatched on `Neon`, `AgyConnection::send_message` called `self.apply_effort("high")`, and AGY ACP returned:
     `RPC error on session/set_config_option: {"code":-32602,"message":"Thinking level \"high\" is not offered for model \"Orchestrator (Neon)\""}`.
   - Because `send_message` treated `apply_effort` errors as a fatal `TurnEndKind::Failed` before even sending `session/prompt`, `OP-AFBFB8-02` immediately transitioned to `OperationState::Failed` and `TaskState::Failed`!
2. **Bug 2 — Dead-End UI When an Operation Enters `OperationState::Failed` (or `Cancelled` / `Blocked`) (`v2/src/orchestration/mod.rs`, `v2/src/runtime/mod.rs`, `v2/src/main.rs`, `v2/ui/pages/workflows.slint`, `v2/ui/components/inspector.slint`):**
   - `select_next_eligible_operation` skips `OperationState::Failed` and evaluates `OP-AFBFB8-03` (`3. Kiểm chứng`), displaying the confusing secondary symptom:
     `HG-01: Predecessor 'OP-AFBFB8-02' is 'Failed' (must be Completed before handover).`
   - Neither the `Workflows` banner, the `▶ Chạy Bước` button, nor `InspectorPanel` provides a self-service **`↻ Chạy lại bước lỗi` (`Retry Failed Step`)** action for `OperationState::Failed` (only `OperationState::Interrupted` had `requeue_interrupted_operation`). Consequently, once any step hits `Failed`, the user is trapped without a way to retry from that step while keeping Step 1's completed work!

---

## 1. Hard Guardrails (Mandatory)

- Do **NOT** modify `v2/Cargo.toml`, `v2/Cargo.lock`, V1 `crates/`, Git history/index, or any operational `AGENTS.md` / `.antigravity` / skill files.
- Do **NOT** touch the user's live `%LOCALAPPDATA%\BridgeV2\state\bridge-v2.sqlite` database! The user will test the self-service **`↻ Chạy lại Bước`** button directly on their live `TASK-AFBFB8` inside the rebuilt portable `bridge-v2.exe`!
- Do **NOT** launch any GUI windows, take screenshots, or call `Stop-Process` on any running `bridge-v2.exe`.

---

## 2. Required Fixes

### 2.1. Graceful AGY `thought_level` Capability Clamping & Non-Fatal Fallback (`v2/src/adapters/agy.rs`)

Update `AgyConnection::apply_effort` and `AgyConnection::send_message` (`v2/src/adapters/agy.rs:1277–1370`):
1. Build a deterministic fallback candidate list for `requested_effort`:
   - `"high"` -> `["high", "medium", "low"]`
   - `"medium"` -> `["medium", "low"]`
   - `"low"` -> `["low", "medium"]`
   - any other non-empty value `x` -> `[x, "medium", "low"]`
2. If `!self.available_efforts.is_empty()`, filter candidates to those present in `self.available_efforts` (if none match, keep `self.effort_observed` as-is, record a concise `self.config_warning`, and return `Ok(self.effort_observed.clone().unwrap_or_default())` without failing!).
3. If `self.effort_observed.as_deref() == Some(candidate)` already, skip the redundant `session/set_config_option` RPC call altogether (saves 1 round-trip!).
4. When calling `session/set_config_option` (`configId: "thought_level"`):
   - Try candidates in order. If AGY ACP returns an RPC/config rejection (e.g. `-32602`, `"not offered"`, `"unsupported"`, `"invalid"`, or unconfirmed effort) while `self.is_alive()` remains `true`:
     - Try the next fallback candidate (e.g. `"high"` -> `"medium"`).
     - If **no** candidate is accepted by `session/set_config_option` (for example, a fixed-thinking model) **and `self.is_alive()` is still `true`**, record a non-fatal `self.config_warning` (e.g. `"Model does not offer requested thought_level; continuing with session's native thinking level."`) and **continue executing `session/prompt` in `send_message` instead of failing the turn!**
   - Only abort `send_message` before `session/prompt` if `!self.is_alive()` (child process actually exited/broken pipe -> return `TurnEndKind::TransportError { retryable: false }`).

### 2.2. Self-Service Step Retry & Recovery (`retry_recoverable_operation`) (`v2/src/runtime/mod.rs`, `v2/src/orchestration/mod.rs`)

1. Add `pub fn retry_recoverable_operation(&self, task_id: &str, specific_op_id: Option<&str>) -> Result<RuntimeOperation, String>` on `RuntimeManager` (`v2/src/runtime/mod.rs` right next to `requeue_interrupted_operation`):
   - Enforces all safety & governance invariants:
     - Reject if `any_slot_turn_active()` (an operation or direct chat turn is currently running).
     - Reject if any unresolved `OperationState::Unknown`, unconfirmed `OperationState::Interrupting`, or `Uncertain` / `Suspended` workspace ownership hold exists (`"Cần đối soát trước khi chạy lại"`).
     - Locate target task (`task_id` or `control.active_task_id`).
     - Reject if `task.reassessment_required && !task.reassessment_completed` (require explicit `Ghi nhận tái đánh giá` first — never bypass the 2-failure reassessment gate!).
     - Find target operation in `task_id`:
       - If `specific_op_id` is `Some(oid)` (non-empty), verify it belongs to `task_id`; otherwise pick the earliest `sequence_order` operation in `task_id` whose state is `matches!(o.state, OperationState::Failed | OperationState::Interrupted | OperationState::Blocked | OperationState::Cancelled)`.
       - Verify `op.stop_confirmed` is `true`, and verify all `op.depends_on_ops` are `OperationState::Completed` (so completed Step 1 is 100% preserved and out-of-order steps cannot skip an unfinished predecessor!).
       - If `op.kind == OperationKind::ReviseImplementation`, check `check_budget_available("implementation_revision", &g.snapshot.budgets)` (never reset consumed `5/5/3/3/2` shared budgets!).
     - Transition `op` on the **same `operation_id`** to `OperationState::Queued`, `op.waiting_reason = None`, `op.blocker_reason.clear()`, `op.transport_retries_used = 0` (fresh operator-authorized retry cycle), `op.updated_at = now`.
     - Transition `task.state` back to `TaskState::InProgress` (if any prior op in `task_id` is `Completed`) or `TaskState::Ready` (if retrying Step 1), clear `task.blocker_reason`, and if `control.control_state` is `Failed | Cancelled | Blocked`, reset `control.control_state = OrchestrationControlState::Idle` (preserving `manual_pause_active` if manually paused).
     - Persist `op`, `task`, and `control` durably to SQLite, append a journal entry `"OP-RETRY-QUEUED"`, update `.bridge/` docs (`sync_task_bridge_docs`), and `emit()`.
2. Add convenience helper `pub fn retry_and_dispatch_recoverable_operation(&self, task_id: &str, specific_op_id: Option<&str>, workspace: &str) -> Result<String, String>`:
   - Calls `self.retry_recoverable_operation(task_id, specific_op_id)?`.
   - If `!control.manual_pause_active`, immediately dispatches according to `control.execution_mode`:
     - `ReviewOnly` (`APM01`): leaves re-queued in `Queued` and returns status message (never dispatches write op in `ReviewOnly`!).
     - `SelectedTaskExecution` | `BoundedAutonomousExecution`: calls `self.start_orchestration(workspace)`.
     - `ManualTaskExecution` (`Step-by-Step`): calls `self.step_next_orchestration(workspace)`.
3. Improve `HandoverEvaluation` / `select_next_eligible_operation` error reporting (`v2/src/orchestration/mod.rs`):
   - If `select_next_eligible_operation` fails with `HG-01: Predecessor '<PRED>' is 'Failed'` (or `'Interrupted'` / `'Cancelled'`), surface the predecessor `<PRED>`'s actual failure reason clearly rather than blaming the downstream step!
4. Include `Objective: <task.objective>` in `PAM02 Delta` prompt assembly (`v2/src/runtime/mod.rs`):
   - Ensure `[Bridge V2 Delta Continuation — PAM02]` includes `Objective: <task.objective>` right below `Target Scope:` so retrying `OP-AFBFB8-02` after `OP-AFBFB8-01` always carries the exact task objective sentence!

### 2.3. Clear Self-Service UI in `WorkflowsPage` & `InspectorPanel` (`v2/ui/pages/workflows.slint`, `v2/ui/components/inspector.slint`, `v2/ui/app.slint`, `v2/src/main.rs`)

1. **Failed / Cancelled / Blocked Step Banner on `WorkflowsPage` (`v2/ui/pages/workflows.slint` + `v2/src/main.rs`):**
   - Detect `failed_or_halted_head_op`: the earliest unfinished operation in `active_task` whose predecessors are all `Completed` and whose state is `OperationState::Failed | OperationState::Cancelled` (or `OperationState::Blocked` when not covered by `write-approval` / `reassessment` / `disconnected` / `unknown`).
   - Prioritize `"failed-step"` banner **above** generic `ctrl.last_feedback` (`HG-01` fallback)!
   - Set `banner-kind = "failed-step"` (styled with red/amber attention theme) and `banner-text`:
     - Vietnamese: `"Bước <seq> (<op_short> · <Slot>) bị dừng: <actual op.blocker_reason>. Các bước đã xong trước đó vẫn được giữ nguyên — bạn có thể bấm Chạy lại bước này ngay hoặc kiểm tra lại Slot."`
     - English: `"Step <seq> (<op_short> · <Slot>) halted: <actual op.blocker_reason>. Completed prior steps are preserved — click Retry This Step or inspect Slot."`
   - Render two clear action buttons on `banner-kind == "failed-step"` in `workflows.slint`:
     - Primary button **`↻ Chạy lại bước này` (`↻ Retry This Step`)** -> `root.banner-retry-failed()` (wired to `retry_and_dispatch_recoverable_operation`).
     - Secondary button **`Đổi phiên / Kết nối Slot ->` (`Configure Slot ->`)** -> `root.banner-configure-slot()` (making sure `on_wf_banner_configure_slot` also jumps to the `Failed` operation's `slot_id`, not just disconnected slots!).
2. **Smart Top-Right Primary Button (`wf-run-button-label` + `on_wf_run_primary` in `v2/src/main.rs`):**
   - When `failed_or_halted_head_op.is_some()`, set `wf-run-button-label` to **`↻ Chạy lại Bước`** (`↻ Retry Step`), and inside `on_wf_run_primary`, if the active task has a recoverable `Failed | Interrupted | Cancelled` head operation (with `stop_confirmed == true`), call `rt.retry_and_dispatch_recoverable_operation(&tid, None, &ws)` automatically! That way clicking EITHER the banner button OR the top-right blue button recovers and runs Step 2 in 1 click!
3. **Auto-Select Failed/Blocked Node + Retry Button in `InspectorPanel` (`v2/ui/components/inspector.slint` + `v2/src/main.rs`):**
   - In `sync_orchestration_projection` (`v2/src/main.rs`), when choosing the default auto-highlighted node (`auto_sequence_highlight`), prefer `Running/Dispatching` first, then `Failed | Blocked | Interrupted | Waiting`, then `Ready | Queued`, so when Step 2 fails, `Bảng thông tin` automatically focuses Step 2 (`2. Thực thi · Thất bại`) instead of leaving focus on Step 1 (`1. Khảo sát · Hoàn tất`)!
   - Also in `InspectorPanel` (`Workflows` tab), when the currently selected node is in a retryable halted state (`can-retry-selected-step: bool`), show a clean **`↻ Chạy lại bước này` (`↻ Retry This Step`)** button right below the `Độ sẵn sàng / Readiness` blocker box (`retry-selected-step` callback)!

---

## 3. Automated Tests & Portable Rebuild

Add unit/integration tests verifying:
1. **AGY `thought_level` capability fallback (`stage3_3_agy_effort_capability_clamping_and_nonfatal_fallback`):**
   - Clamping `"high"` -> `"medium"` when `available_efforts == ["low", "medium"]`, and continuing without failing when `available_efforts` only offers `"medium"` or rejects `"high"` while process stays alive.
2. **Self-Service Failed Step Retry (`stage3_3_retry_failed_step_preserves_completed_predecessors_and_respects_budgets`):**
   - Task with Step 1 (`Survey` = `Completed`), Step 2 (`Implement` = `Failed` due to `-32602`), Step 3 (`Verify` = `Queued`), Step 4 (`TechReview` = `Queued`):
   - Calling `retry_recoverable_operation` resets Step 2 (`OP-02`, same `operation_id`) to `Queued` and `TaskState` from `Failed` -> `InProgress` while keeping Step 1 `Completed` (`0` re-execution of Step 1!), keeping consumed `5/5/3/3/2` budgets intact, and allowing Step 2 -> Step 3 -> Step 4 to dispatch and complete cleanly!
   - Also verify `retry_recoverable_operation` refuses to bypass `Unknown` reconciliation holds or `reassessment_required` gates!

Run `cargo test` (`0` warnings, `0` failures), rebuild the portable package via `v2/scripts/build-portable-release.ps1`, update `IMPLEMENTATION_REPORT.md`, and report all modified files and new SHA-256 checksums.
