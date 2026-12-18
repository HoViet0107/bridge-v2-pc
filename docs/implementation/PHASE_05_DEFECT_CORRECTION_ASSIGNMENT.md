# BRIDGE V2 — PHASE 5 DEFECT CORRECTION
## Live Turn Finalizer Unification, Task-Bound UI Write Approval, Post-Cancel Recovery & Canonical Prefix Hardening

### 1. Assignment & Authorization

Carbon has completed independent acceptance verification of **Phase 5 — Runtime Orchestration** (`docs/v2/verification/phase-05-acceptance/`) and issued:

- **Recommendation:** **`NOT_READY_FOR_ACCEPTANCE`** (`CORRECTION_REQUIRED`)
- **Findings:** `0` P0 · **`2` P1** · **`3` P2** · `0` P3 (`DEF-P5-01` through `DEF-P5-05`)

- **Assigned Implementation Agent:** **Neon**
- **Suggested Effort:** High
- **Scope:** Bounded corrective implementation of `DEF-P5-01` through `DEF-P5-05` inside `v2/` only.
- **Phase 6 Status:** **UNAUTHORIZED (`NOT_STARTED`)**. Do not start Phase 6 or redesign the Phase 5 architecture (Carbon verified your Phase 5 core architecture, 7 handover gates, SQLite `v5` schema, and `KL-P4-04`/`KL-P4-05` out-of-workspace containment as sound).

Read Carbon's authoritative findings before modifying source code:
- `docs/v2/verification/phase-05-acceptance/ACCEPTANCE_REPORT.md`
- `docs/v2/verification/phase-05-acceptance/DEFECT_REGISTER.md`
- `docs/v2/verification/phase-05-acceptance/TEST_CHECKLIST.md`
- `docs/v2/verification/phase-05-acceptance/test-evidence/carbon_phase5_adversarial_tests.rs`

---

### 2. Hard Invariants & Safety Rules

1. **Workspace & Stack:** Modify files strictly inside `v2/` (and write verification evidence under `docs/v2/verification/phase-05-defect-correction/`). Preserve Rust + Slint `1.19.1` + Tokio + SQLite + Light Theme + zero new Cargo dependencies. Do not modify V1.
2. **Operational Rule File Isolation (`DEC-144`):** Do **not** touch any of the 50 operational/global native rule/skill files; do **not** create or activate `docs/v2/rules/`. Verify SHA-256 hashes pre- and post-correction.
3. **Zero Mutating Git Commands:** Do **not** execute `git add`, `git commit`, `git reset`, `git checkout`, `git clean`, `git push`, or `git pull`.
4. **Protect Real User SQLite Store:** The user actively uses `%LOCALAPPDATA%\BridgeV2\state\bridge-v2.sqlite` (`schema_version = 5`). Run all automated and desktop mutation tests strictly against isolated `%LOCALAPPDATA%` temp directories so `0` test tasks/approvals/messages ever enter the user's real DB.

---

### 3. Mandatory Defect Corrections (`DEF-P5-01` through `DEF-P5-05`)

#### 3.1 `DEF-P5-01` (P1 — Blocker): Unify `spawn_live_orchestrated_turn` with `finalize_orchestrated_operation` & Wire `APM03`/`APM04` Auto-Progression
- **Root Cause (`v2/src/runtime/mod.rs:5185-5362`):** `spawn_live_orchestrated_turn` runs an incomplete inline finalizer instead of calling `finalize_orchestrated_operation` (`lines 4350-4767`), leaving `ExecutionAttempt` stuck in `Dispatching` (`stop_confirmed = false`) in SQLite, leaving `TaskAssignment.active = true`, skipping `OrchestratedTask.state` updates and `record_revision_failure` (bypassing the 2-failure reassessment gate), skipping `FlexibleSlotContextState::PendingClearAfterCompletion` (bypassing mandatory `Flexible` context clear), mishandling `!confirmed_stop`, and never auto-advancing in `APM03`/`APM04`.
- **Required Correction:**
  1. When `TurnEvent::TurnStarted` arrives in `spawn_live_orchestrated_turn`, persist `Running` + `native_turn_id` durably via `mark_operation_running` (or equivalent store update) without deadlocking.
  2. Replace the duplicate inline finalization block (`lines 5259-5360`) by calling `self.finalize_orchestrated_operation(...)` (removing `#[allow(dead_code)]` from `finalize_orchestrated_operation` and `mark_operation_running` so there is **one** canonical deterministic finalizer for both live turns and deterministic tests).
  3. Wire deterministic post-turn auto-progression for `APM03` (`SelectedTaskExecution`, scoped strictly to `active_task_id`) and `APM04` (`BoundedAutonomousExecution`):
     - When a live turn finalizes with `confirmed_stop == true` and either:
       - `final_state == OperationState::Completed`, OR
       - `final_state == OperationState::Queued` (from a retryable `TransportError` within the `0..3` per-op transport retry budget, with a short bounded backoff such as `400ms`),
     - AND `execution_mode.auto_continues_after_operation()` is `true`, AND orchestration control is **not** `Paused` / `PauseRequested` / `CancelRequested` / `Cancelled`:
     - Automatically attempt `step_next_orchestration(&workspace)`. If the next operation is blocked by a gate (`ApprovalRequired`, `WaitingQuota`, `WaitingReassessment`, `Unknown`, `TechnicalAcceptance`/`UserAcceptance` boundary, or no remaining eligible ops), transition `control_state` cleanly to `Idle` and surface the exact gate/boundary status in `last_feedback` so progression halts safely at every required gate.

#### 3.2 `DEF-P5-02` (P1 — Blocker): Bind UI Write-Approval Flow to Active Orchestrated `task_id` & Scope
- **Root Cause (`v2/src/main.rs:3124-3143`, `3013-3059`):** `on_gov_request_write_approval` hardcodes `task_id = "phase4-check"` with `ApprovalScope::Task`, causing `HG-07` on orchestrated `TASK-XXXXXX` tasks to fail with `Governance Denied (GOV-G02, GOV-G04)` even after Product Authority approves in the UI.
- **Required Correction:**
  1. Update `on_gov_request_write_approval`, `on_gov_check_write`, and `on_gov_check_vcp` in `v2/src/main.rs` so that whenever an active orchestrated task exists (`snap.orchestration.control.active_task_id` / active task), they bind directly to that task's `task_id`, `project_id`, `workspace_path`, and `target_paths` (falling back to `"phase4-check"` / sample path only when `orch.tasks` is empty).
  2. When `evaluate_handover_for_operation` or `dispatch_orchestrated_operation_atomic` evaluates a write-capable orchestrated operation (`ImplementChange` / `ReviseImplementation`) and `HG-07` reports missing approval (`ApprovalRequired` / `Waiting for Approval`), ensure the user can seamlessly request and grant that exact task's write approval:
     - Add a minimal Light-Theme **`Request Write Approval`** action pill on `WorkflowsPage` (shown whenever `HG-07` is blocked on missing write approval for the active task's executor slot, creating—without duplicating if one is already `Pending`—the exact `(executor_slot, "write_workspace_source", task.project_id, task.workspace_path, task.task_id, ApprovalScope::Task)` pending request and navigating or guiding cleanly so approving it in `Agents -> Role & Policies` immediately turns `HG-07` green **`HG-07 OK`**!).

#### 3.3 `DEF-P5-03` (P2): Scoped Task Cancellation & Clean Post-Cancel Recovery
- **Root Cause (`v2/src/runtime/mod.rs:3774-3848, 4886-4893`, `v2/src/orchestration/mod.rs:164-172, 1166-1170`, `v2/src/storage/mod.rs:2434-2442`):** `OrchestrationControlState::Cancelled` stays set forever (`blocks_new_dispatch() == true`), blocking newly created tasks even after restart while `Pause`/`Resume` buttons still show `Pause`, and `cancel_orchestration` cancels all tasks globally instead of scoping to `active_task_id`.
- **Required Correction:**
  1. Scope `cancel_orchestration` to the active orchestrated task (`active_task_id`) and any currently in-flight operation (preserving other independent unstarted tasks, and releasing any `Reserved` budget reservations on operations confirmed cancelled prior to execution).
  2. Keep `CancelRequested` blocking new dispatches while an `Interrupting` turn has `stop_confirmed == false`. Once stop is confirmed (or when no in-flight operation was running), transition `Cancelled` tasks to `TaskState::Cancelled` while allowing newly created or newly selected `Ready` tasks to reset `control.control_state` from `Cancelled` back to `Idle` (and in `reconcile_startup_orchestration`, normalize stale `"cancelled"` control state to `"idle"` on startup while strictly preserving `"paused"` / `manual_pause_active = 1`).

#### 3.4 `DEF-P5-04` (P2): Complete Crash/Unknown Reconciliation Cleanup & Explicit Post-Reconcile Re-Queue
- **Root Cause (`v2/src/runtime/mod.rs:2319-2495`):** Reconciling a crashed `Unknown` operation leaves `TaskAssignment.active = true` (permanently locking `set_slot_assigned_role`), leaves `Reserved` budget reservations stranded, requires two separate UI tabs (`Reconcile Ownership` + `Acknowledge Unknown`), and leaves `Interrupted` operations with no explicit operator recovery path.
- **Required Correction:**
  1. In both `reconcile_workspace_ownership` and `acknowledge_unknown_operation`:
     - Clear `SlotOperationState::Unknown -> Idle` (and persist the updated slot record) when no active turn is running on that slot;
     - Deactivate (`active = false`) and persist (`upsert_orchestration_assignment`) all `TaskAssignment` records belonging to the reconciled `Unknown -> Interrupted` operations on that slot so `slot_has_active_assignment(slot_id)` clears cleanly and `set_slot_assigned_role` is no longer permanently locked;
     - Release/close any `Reserved` `BudgetReservation`s tied to the reconciled `Unknown -> Interrupted` operations (persisting `upsert_orchestration_budget_reservation`) so phantom reservations never permanently deplete shared budgets;
     - Update the parent `OrchestratedTask` state to `TaskState::Blocked` with an honest message (`"Operation interrupted and reconciled by operator — click Re-queue Interrupted or Cancel"`).
  2. Add an explicit, operator-initiated **`Re-queue Interrupted`** method (`requeue_interrupted_operation`) and minimal Light-Theme pill on `WorkflowsPage` (visible **only** when the active task has a reconciled `OperationState::Interrupted` operation with `stop_confirmed == true` and zero unresolved `Unknown`/`Uncertain`/`Suspended` holds). Clicking it transitions that operation back to `Queued` on the **same `operation_id`** (so the next dispatch creates a new `ExecutionAttempt` without auto-replaying during reconciliation).

#### 3.5 `DEF-P5-05` (P2): Canonical Relative Path Resolution in `paths_match_prefixes`
- **Root Cause (`v2/src/governance/mod.rs:3140-3163`):** `paths_match_prefixes` compares lexical paths only, allowing an intra-workspace NTFS junction/symlink inside an approved prefix (`ws\src\junc_docs -> ws\docs` under `allowed_path_prefixes = ["src/"]`) to bypass conditional path restrictions.
- **Required Correction:**
  Update `paths_match_prefixes` (and its callers in `find_matching_approval` and `has_active_product_authority_write_approval`) so that when the workspace exists on disk, each target path (resolving the target or its nearest existing ancestor via `std::fs::canonicalize` + remaining lexical segments, just like `paths_within_workspace`) and each allowed prefix are resolved to canonical workspace-relative component prefixes—failing closed (`false`) if an intra-workspace NTFS junction or symlink points outside the approved prefix directory.

---

### 4. Required Verification & Handover Evidence

1. **Automated Tests (`cargo test` — zero warnings):**
   - Keep all 60 existing tests passing and add dedicated regression tests `def_p5_01` through `def_p5_05` covering:
     - Live turn dispatch (`spawn_live_orchestrated_turn` with mock/disconnected/scripted turn outcomes) verifying `ExecutionAttempt` SQLite persistence (`stop_confirmed = true`, `ended_at` populated), `TaskAssignment.active == false`, `OrchestratedTask.state` transitions, 2-failure mandatory reassessment gate on live turns, `FlexibleSlotContextState::PendingClearAfterCompletion` enforcement on live `Flexible` turns, and `APM03`/`APM04` automatic multi-step progression stopping cleanly at gates & `PauseRequested`;
     - End-to-end UI-equivalent write-approval request -> `Approve` -> `HG-07 OK` -> `ImplementChange` dispatch on `TASK-XXXXXX`;
     - `Cancel` scoped to active task + creating/starting a second task immediately after `Cancel` (and across restart);
     - Simulated crash -> restart -> `reconcile_workspace_ownership` unlocking `set_slot_assigned_role`, clearing stranded `Reserved` budget reservations, and explicit `requeue_interrupted_operation` (zero auto-replay);
     - Live intra-workspace Windows NTFS junction (`mklink /J ws\src\junc_docs ws\docs`) deterministically rejected under `ConditionallyApproved` `allowed_path_prefixes = ["src/"]`.
2. **Clean Release Build (`cargo build --release` — zero warnings):**
   - Compile `v2/target/release/bridge-v2.exe` cleanly so it is ready for the Product Authority's manual acceptance testing.
   - **Do NOT launch the desktop GUI application, do NOT run Win32 mouse/keyboard UI scripts, and do NOT capture UI screenshots.** Per Product Authority directive, automated tests (`cargo test`), release compilation, and thorough code-logic verification are sufficient for agent implementation; the Product Authority will perform live app UI acceptance directly.
3. **Handover Evidence Directory:**
   Write concise `CORRECTION_REPORT.md`, `VERIFICATION_RESULTS.md`, and `test-evidence/` (including `cargo test` / `cargo build --release` logs, pre/post SHA-256 verification of all 50 operational rule files, and untouched real user SQLite DB check — **no `screenshots/` needed**) under:
   `docs/v2/verification/phase-05-defect-correction/`

Stop upon completing Phase 5 defect correction and report for Carbon's targeted Phase 5 final retest.
