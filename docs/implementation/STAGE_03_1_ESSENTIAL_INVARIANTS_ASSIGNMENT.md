# BRIDGE V2 — STAGE 3.1 ESSENTIAL DESIGN INVARIANTS ALIGNMENT
## Complexity-Driven Role & Slot Routing (`I`, `II.5`, `V.8`), Operation-Scoped Role Evaluation, Global Sequential Execution Lock (`RT-R31`), Verified Target Modification Gate (`UNI-R044`, `VAR06`) & Project Switch Context Isolation (`X.5 §21`)

### 1. Context & Authoritative Reference

You are **Neon**, continuing directly from your verified Stage 3 implementation in `C:\Users\ADMIN\Videos\window-app\auto-vidisub\.future\codex-agy-bridge\v2`.

During final UAT inspection of a simple `CX1` task (`"Soạn danh sách đi chợ mẫu"`), the Product Authority observed `[Bridge Governance v4.0.1 | Slot: Neon | Role: Senior Executor]` and authorized a comprehensive essential-invariants alignment pass across `v2/` so that every critical behavioral contract in `docs/v2` (`01-agent-roles.md`, `02-agent-routing.md`, `04.08`, `04.09`, `05.08`, `06.08`, `08.06`, `10.05 §21`, `10.22`) is enforced deterministically.

---

### 2. Five Mandatory Core Invariant Fixes

#### Fix 1 — Complexity- & Risk-Driven Executor Role + Connected-Aware Default Executor Slot (`I §§4–5`, `II.5 RT-R18`, `V.8 §3`)
1. **Dynamic Executor Role Resolution (`v2/src/orchestration/plan.rs` & `v2/src/orchestration/mod.rs`):**
   - Stop hardcoding `AgentRole::SeniorExecutor` simply because `slot_id == SlotId::Neon`!
   - Implement `pub fn resolve_executor_role(complexity: &str, risk_level: &str, consecutive_failures: i32) -> AgentRole`:
     - `CX1` or `CX2` with low/standard risk (`RK1` or `RK2`) when `consecutive_failures < 2` $\rightarrow$ **`AgentRole::JuniorExecutor`**.
     - `CX3` or `CX4`, OR high/critical risk (`RK3` or `RK4`), OR escalated after repeated failures (`consecutive_failures >= 2`) $\rightarrow$ **`AgentRole::SeniorExecutor`**.
   - In `v2/src/governance/mod.rs`:
     - Update `AgentRole::selectable_roles_for_slot(SlotId::Neon)` to include **`AgentRole::JuniorExecutor`** alongside `SeniorExecutor`, `Architect`, `Debugger`, `Researcher` (`RT-R18`: *no rigid model–role lock*).
   - In `OrchestrationEngine::create_task_internal` and `enqueue_bounded_revision_cycle`:
     - Assign `op.role = plan::resolve_executor_role(&cx, &rk, consecutive_failures)` for `ImplementChange` and `ReviseImplementation` (except if `executor_slot == SlotId::Codex` under explicit `CSG10`, keep `SeniorExecutor`/`JuniorExecutor` compatible).
   - **Role-Aware Prompt Directive (`V.8 §3 CAP-R03`):**
     - In `assemble_operation_dispatch_prompt`: pass **`op.role`** (NOT `slot_assigned_role`!) into `governance.retrieve_rules_for_dispatch(...)` so the header `[Bridge Governance v4.0.1 | Slot: ... | Role: ...]` always reflects the exact operation role (`Junior Executor` on `CX1/CX2` vs `Senior Executor` on `CX3/CX4` or escalated revision!), and tailor `role_directive` cleanly for `JuniorExecutor` (*concrete, minimal local implementation strictly matching deliverables*) vs `SeniorExecutor` (*architectural invariant & cross-component impact verification within Target Scope*).
2. **Complexity-Aware Executor Slot Selection + Live Connection Preference (`v2/src/orchestration/plan.rs` & `v2/src/runtime/mod.rs`):**
   - Update `append_plan_mode_instruction_localized` in `v2/src/orchestration/plan.rs` so the planning prompt stops hardcoding `"executor_slot":"neon"` as the sole default example: explicitly instruct Codex to prefer **`"hydrogen"`** (`Junior Executor · low`) for simple/local `CX1` tasks and **`"neon"`** for standard/complex `CX2–CX4` tasks!
   - In `resolve_plan_executor_slot_for_complexity(raw: &str, complexity: &str)`: when `raw.trim().is_empty()` (unspecified executor slot in JSON), default **`CX1` -> `SlotId::Hydrogen`** and **`CX2..CX4` -> `SlotId::Neon`**!
   - **Smart Connected-Slot Adaptation on Plan Approval (`RuntimeManager::create_task_from_plan_proposal`):**
     - When `approve_and_start == true`, if a task's planned `executor_slot` is currently **not `Connected`** (`connection_state != Connected`), check whether the other primary executor slot (`Hydrogen` <-> `Neon`) IS currently `Connected` and conflict-free (`!= verifier_slot` and no active/unknown assignment). ONLY when `raw` was not an unavailable conflict, or if the user only connected `Neon` (or only connected `Hydrogen`) in their personal session, seamlessly route to the connected non-conflicting executor slot ONLY when the planned slot is disconnected AND has no bound `selected_session_id` (or keep the explicit planned slot if it has a bound session/is connected in unit tests where all slots are disconnected!). Specifically:
       - If `planned_exec` is `Connected` -> keep `planned_exec`.
       - Else if `planned_exec` is `Disconnected` AND **another** non-conflicting executor slot among `[Hydrogen, Neon]` **IS `Connected`** -> adapt `executor_slot` to that live-connected slot (recording a transparent localized rationale note) so a user who only connected `Neon` + `Carbon` doesn't get blocked when Codex proposes `Hydrogen` for `CX1` (and still runs with **`Role: Junior Executor` · `Effort: low`**!).
       - If **neither** is connected (e.g. offline unit tests or `Create Plan Only`), preserve `planned_exec` untouched!

---

#### Fix 2 — Operation-Scoped Governance Role Evaluation (Eliminating Destructive Cross-Task Approval Revocation) (`IX`, `X.5`, `X.6`)
- **Bug Found:**
  1. `HG-07` (`orchestration/mod.rs:2387-2391`) and `dispatch_orchestrated_operation_atomic` (`runtime/mod.rs:5348-5352`) evaluated `WriteWorkspaceSource` using `slot_assigned_role` instead of **`op.role`**.
  2. `create_task_from_plan_proposal` (`runtime/mod.rs:4350-4371`) called `set_slot_assigned_role`, which triggers `revoke_slot_approvals(exec_slot)` — revoking active approvals of other tasks on that same slot!
- **Required Fix:**
  - In `evaluate_handover_gates` (`HG-07`) and `dispatch_orchestrated_operation_atomic`: evaluate `GovernanceAction::WriteWorkspaceSource` and `acquire_ownership` using **`op.role`** (when `op.role.is_allowed_for_slot(op.slot_id)`, which is true for all valid orchestrated executor roles `JuniorExecutor` / `SeniorExecutor`!), and set `s.assigned_role = op_snapshot.role` cleanly at dispatch without calling `revoke_slot_approvals` during automated planned task creation!
  - Keep `set_slot_assigned_role`'s revocation strictly for explicit manual `AssignSlotRole` governance transitions (`DEF-P4-03`/`05`), and remove the `set_slot_assigned_role` side-effect loop from `create_task_from_plan_proposal` so multi-task chains (`T01` `JuniorExecutor` -> `T02` `SeniorExecutor` on the same slot) never revoke each other's preauthorized `WriteWorkspaceSource` grants!

---

#### Fix 3 — Global Sequential Execution Lock Across Direct Chat & Orchestration (`I §15`, `II.12 RT-R31`, `VIII.6 AAH-R49`)
- **Design Requirement (`01-agent-roles.md §15`):** *"Global Execution Lock: chỉ một agent thực thi tại một thời điểm, kể cả Codex."*
- **Required Fix:**
  1. In `RuntimeManager::send_message` (`v2/src/runtime/mod.rs`): before starting a Direct Manual Chat turn on `slot_id`, check inside the `RuntimeInner` mutex:
     - Block if **any orchestrated operation is currently in-flight** (`g.orchestration.control.active_execution_op_id.is_some()` or any `op.state.is_in_flight()`), OR
     - Block if **any other slot (`other.slot_id != slot_id`) currently has an active turn in-flight** (`Sending` or `Cancelling`).
     - Return a clear localized message (`Tiếng Việt` when `language == "vi"`, `English` otherwise) naming the active slot/operation and instructing the user to wait for completion or click Cancel/Pause first. *(Note: the isolated `SidecarTranslator` is a non-workspace UI translation utility, not one of the 5 Agent Slots, so on-demand UI text translation remains available).*
  2. Symmetrically, in `evaluate_handover_gates` (`HG-03` in `v2/src/orchestration/mod.rs`) and `dispatch_orchestrated_operation_atomic`:
     - Pass `any_slot_turn_active: Option<SlotId>` (true if ANY of the 5 slots `SlotId::ALL` currently has `operation_state == Sending` or `Cancelling`). If `Some(busy_slot)`, `HG-03` fails cleanly with `"Global Sequential Execution Lock (RT-R31): Slot '...' currently has an active turn in progress."` (localized in UI via `localize_handover_blocker`), preventing a workflow step from starting while a Direct Chat turn on `Codex` or another slot is still streaming!

---

#### Fix 4 — Prevent False `Completed` on Live Zero-Change `ImplementChange` Runs (`IV.9 AC-R01`, `VI.8 VAR06`, `X.22 UNI-R044`)
- **Design Requirement (`UNI-R044`, `AC-R01`, `VAR06`):** Native turn completion (`stopReason == end_turn`) is **not** verified step completion if a live `ImplementChange` operation made **zero modifications** to `task.target_paths` on disk (`changed_target_files.is_empty()` when pre/post workspace snapshots were actually captured on an existing workspace) — advancing to `Carbon` (`IndependentVerification`) and `Codex` (`TechnicalReview`) when `0` target files changed wastes two AI turns!
- **Careful Compatibility Design (`v2/src/runtime/mod.rs`):**
  - Distinguish **live workspace execution** vs **synthetic dry-run unit tests**:
    - In `finalize_orchestrated_operation`: inspect whether `op_before.kind == OperationKind::ImplementChange` AND `new_op_state == OperationState::Completed` AND `!op_before.pre_snapshot_json.is_empty()` AND `!post_snapshot_json.is_empty()` AND `changed_target_files.is_empty()`.
    - When `changed_target_files.is_empty()` on `ImplementChange`: check if **at least one target file already exists on disk AND the agent explicitly returned non-empty prose**? Wait — in the user's `TASK-DB87D8` test, `vi-du/danh-sach-di-cho.md` did **not** exist on disk AND `changed_target_files` was empty (`0` target files changed on disk during the step)! Even if a target file existed before (e.g. `src/calc.rs`), if `ImplementChange` modified `0` bytes of any target file (`changed_target_files.is_empty()`), did it implement anything?
    - Check existing unit tests in `v2/src/orchestration/tests.rs` and `v2/src/main.rs`! Some unit tests call `dispatch_orchestrated_operation_atomic(&op_id, false, false)` and then `finalize_orchestrated_operation(...)` **without** writing to disk (or write to disk *before* `dispatch_orchestrated_operation_atomic`, e.g. `main.rs:8983` wrote `calc.rs` *before* line `8988` `dispatch_orchestrated_operation_atomic`!).
    - Look closely at `main.rs:8983-8990` and `main.rs:8806-8820` and `orchestration/tests.rs`!
      - In those synthetic unit tests, `require_live_connection` was `false` (offline test harness), whereas **real live execution** dispatches through `step_next_orchestration` / `spawn_live_orchestrated_turn` (`require_live_connection == true`, or `enforce_target_modification_gate`) — OR even better: check BOTH:
        1. Fix `main.rs:8983-8990` (write `calc.rs` *after* `dispatch` as in real execution) if needed, AND check how many existing tests in `orchestration/tests.rs` call `finalize_orchestrated_operation` without modifying files on disk!
        2. Let's make sure zero existing Phase 5/Stage 1–3 tests break while **100% of live orchestrated turns (`spawn_live_orchestrated_turn`) AND explicit contract tests** enforce the Zero-Change `ImplementChange` Gate!
        3. How should the Zero-Change `ImplementChange` Gate work cleanly and deterministically?
           - Add a helper / parameter or check on `RuntimeOperation` / `ExecutionAttempt`: when a **live** `ImplementChange` turn (`spawn_live_orchestrated_turn`, or when `enforce_material_write_check` is active / target file declared in `target_paths` does not even exist on disk after `ImplementChange`!) finishes `TurnEndKind::Completed` with `changed_target_files.is_empty()`:
             - Transition the operation **not** to `Completed`, and **not** to terminal `Failed` (which would kill the whole task), but back to **`OperationState::Blocked`** (with `task.state = TaskState::Blocked` and `control.control_state = OrchestrationControlState::Idle`), halting auto-progression immediately before `Carbon` (`IndependentVerification`) is called!
             - Set a crystal-clear localized `blocker_reason` and `evidence_summary`:
               - Vietnamese: `"Chưa ghi nhận thay đổi nào trên tệp mục tiêu ({target_paths}) sau lượt Thực thi — đã dừng chuyển bước tự động để không tốn token Kiểm chứng. Bấm Chạy Bước để thực thi lại."`
               - English: `"No modifications detected on target file(s) ({target_paths}) after Implement step — auto-progression halted to save verification tokens. Click Run Step to retry."`
             - And because `OperationState::Blocked` is included in `is_queue_dispatchable()` (verify `is_queue_dispatchable()` in `orchestration/mod.rs`!), clicking `▶ Chạy Bước` (`Run Step`) can cleanly re-dispatch `ImplementChange` on the same `operation_id` without forcing the user to recreate the workflow!

---

#### Fix 5 — Project Context Isolation on Project Switch (`X.5 §21 PSI01–PSI14`)
- **Required Fix (`RuntimeManager::select_registered_project` in `v2/src/runtime/mod.rs` + `on_select_project` in `v2/src/main.rs`):**
  1. **Block Project Switch During Active Execution (`PSI03`):**
     - Inside `select_registered_project(project_id)`: check if `active_operations() > 0` or `orchestration.control.active_execution_op_id.is_some()` or any operation `is_in_flight()`. If so, **reject** the project switch with a clear localized error (`"Không thể chuyển dự án khi đang có lượt AI đang chạy. Vui lòng chờ hoàn tất hoặc Tạm dừng/Hủy trước."`), and surface that feedback in the UI banner/error instead of switching!
  2. **Isolate Live Native Processes Bound to Previous Project Workspace (`PSI02`, `PSI08–10`):**
     - Compare the newly selected project's canonical `workspace_path` against the previous active project's canonical `workspace_path`.
     - If the canonical workspace directory actually changed (`prev_norm_ws != next_norm_ws`):
       - Disconnect any currently `Connected` / `Connecting` / `Reconnecting` native slot child processes (`codex app-server` / `agy acp`) that were spawned with the previous project's `cwd`, transitioning those slots cleanly to `SlotConnectionState::Disconnected` (`active_session_id.clear()`, preserving `selected_session_id`, `favorites`, `budgets`, and all previous project state & evidence `PSI04–06`!) so when the user reconnects or runs in Project B, the native CLI process spawns in **Project B's exact `workspace_path`** with zero cross-project working-directory leakage!
       - Also if `Slot 5 · Flexible` had any residual assignment context from Project A, mark `flexible_context_state = FlexibleSlotContextState::PendingClearAfterCompletion` if it had dirty context.
       - Update `control.active_task_id` to the first non-terminal task belonging to the newly selected project (or `""` if the new project has no tasks yet) so Project A's active task is never accidentally dispatched while viewing Project B!

---

### 3. Automated Tests & Portable Package Rebuild

1. Add a comprehensive automated test suite in `v2/src/main.rs`:
   - `stage3_1_essential_invariants_complexity_role_global_lock_zero_change_gate_and_project_isolation` verifying all **5 fixes**:
     1. `CX1` plan assigns `AgentRole::JuniorExecutor` (even when `executor_slot == Neon`!) and `[Bridge Governance ... | Role: Junior Executor]` appears in the dispatched `PAM01` prompt; `CX3` plan (or `2nd` consecutive failed revision escalation) assigns `AgentRole::SeniorExecutor`; unspecified `executor_slot` defaults `CX1 -> Hydrogen` and `CX2/CX3 -> Neon`, and live-connected executor adaptation routes `Disconnected Hydrogen -> Connected Neon` while keeping `Role: Junior Executor · Effort: low`!
     2. Multi-task plan with `T01` (`CX1` `JuniorExecutor`) + `T02` (`CX3` `SeniorExecutor`) on `Neon` preserves **both** preauthorized `WriteWorkspaceSource` approvals without revoking `T01` or `T02`.
     3. **Global Sequential Execution Lock (`RT-R31`):** While an orchestrated step is `Running` on `Neon`, `send_message` on `Codex` (Direct Chat) is deterministically blocked; and while a Direct Chat turn is `Sending` on `Codex`, `HG-03` blocks orchestrated dispatch on `Neon`!
     4. **Zero-Change `ImplementChange` Gate (`UNI-R044`):** Live `ImplementChange` finishing with `0` modified target files transitions to `Blocked` (not `Completed`), halting auto-progression before `Carbon` verification, and remains re-dispatchable on `Run Step`.
     5. **Project Switch Isolation (`PSI01–14`):** Switching projects is rejected while an operation is `Running`; when `Idle`, switching from Project A (`ws_a`) to Project B (`ws_b`) disconnects Project A's live slot handles cleanly, preserves `selected_session_id` + `5/5/3/3/2` budgets, and scopes `active_task_id` to Project B.
2. Run `cargo test --no-fail-fast` (`93+` passed, `0` failed, `0` warnings).
3. Run `v2/scripts/build-portable-release.ps1` to rebuild `v2/target/release/bridge-v2.exe`, `v2/dist/Bridge-V2-0.2.0-windows-x64/`, and `v2/dist/Bridge-V2-0.2.0-windows-x64.zip` (safely rotating any locked `.exe` via `Move-Item` rename — **NEVER** killing any user window!).
4. Update `docs/v2/verification/stage-03-e2e-and-portable-release/IMPLEMENTATION_REPORT.md` with Section 4 documenting Stage 3.1 verification & updated `SHA256SUMS.txt`.
