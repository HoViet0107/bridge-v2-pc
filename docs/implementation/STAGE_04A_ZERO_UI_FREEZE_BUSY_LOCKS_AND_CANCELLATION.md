# Bridge V2 — Stage 4A: Zero UI-Thread Freeze, Universal `< 16ms` Button Busy-Lock, Full Cancellation (`Codex DA2` / `Slot Connect` / `Steps`), Timeouts & Safe `<= 3s` Window Shutdown

## 1. Authorized Scope (`Stage 4A` — Production Hardening Batch 1)

Authorized by Product Authority following Hydrogen's 27-finding Production Concurrency & UX Audit (`docs/v2/verification/PRODUCTION_CONCURRENCY_AND_UX_AUDIT_REPORT.md`).
Stage 4A resolves **all `P0` and `P1` UI-freeze, busy-lock, race-condition, cancellation, timeout, and clean-shutdown items**:
- **`AUD-01`, `AUD-02`, `AUD-03`, `AUD-04`, `AUD-05`:** Eliminate **100%** of UI-thread blocking (`tokio_rt.block_on`, synchronous `git.exe` subprocesses, synchronous recursive SHA-256 hashing, multi-file `.bridge` Markdown exports, and multi-task SQLite creation loops) from Slint UI callbacks.
- **`AUD-10`, `AUD-11`, `AUD-12`:** Close all concurrent state races during Codex DA2 arbitration, slot connection/creation, and 400ms auto-retry backoff.
- **`AUD-16`, `AUD-17`, `AUD-18`, `AUD-19`, `AUD-20`, `AUD-21`, `AUD-23`:** Wire full cancellation & bounded timeouts across Codex DA2 arbitration (`60s` + real `oneshot` cancel), `SidecarTranslator` (`90s` + cancel/reset), `read_codex_rate_limits` (`15s` + unconditional `proc.shutdown()`), adapter CLI calls (`10–15s` + `.kill_on_drop(true)`), `5s` post-cancel force-kill grace timer on `send_message`, abortable slot connect (`AbortHandle` + `⏹ Hủy kết nối`), RAII `ResetFlagOnDrop` panic/abort guards on async busy flags, and `<= 3s` clean `window().on_close_requested` + `shutdown_all()` termination.
- **`AUD-24`, `AUD-25`, `AUD-26`, `AUD-27`:** Enforce universal **`< 16ms` Button Busy-Lock & Cancel-Restores-Ready** lifecycle across all 5 pages, `AppHeader`, `InspectorPanel`, `SessionPickerDialog`, and `AddProjectDialog`.

*(Keep `Cargo.toml` and `Cargo.lock` 100% untouched; apply KISS & YAGNI; preserve all 116 existing automated tests while adding dedicated Stage 4A concurrency, non-blocking, busy-lock, cancellation, and shutdown regression tests).*

---

## 2. Detailed Technical Deliverables

### Deliverable 1 — Zero UI-Thread Blocking (`AUD-01` .. `AUD-05`) + RAII Busy Guards (`AUD-23`)

1. **Reusable RAII Busy-Flag Drop Guard (`ResetFlagOnDrop` in `v2/src/runtime/mod.rs`):**
   - Implement a compact stack guard:
     ```rust
     struct ResetOnDrop<F: FnOnce()>(Option<F>);
     impl<F: FnOnce()> ResetOnDrop<F> {
         fn new(f: F) -> Self { Self(Some(f)) }
     }
     impl<F: FnOnce()> Drop for ResetOnDrop<F> {
         fn drop(&mut self) {
             if let Some(f) = self.0.take() { f(); }
         }
     }
     ```
   - Use `ResetOnDrop` across all async tasks (`detect_runtimes`, `refresh_all_quotas`, `refresh_provider_sessions`, `translate_or_toggle_vi`, Codex DA2 mediation/arbitration, async dispatch preflight, async VCP commit, async plan approval, async fast-accept/reconcile/settings sync, and `spawn_folder_browser`) so **no busy flag can ever stay stuck `true` even on task abort or unwind**!

2. **Track Explicit Background Action Busy States in `RuntimeSnapshot` (`v2/src/runtime/mod.rs`):**
   - Add lightweight snapshot flags (all `false` / empty by default):
     - `pub orch_busy_action: String` (e.g. `""` when idle, or localized/coded busy reason such as `"dispatching"`, `"vcp_committing"`, `"fast_accepting"`, `"accepting_existing"`, `"reconciling"`, `"approving_plan"`)
     - `pub approving_plan_uids: HashSet<String>` (disables the clicked Plan Card's `Approve & Start` / `Create Plan Only` buttons immediately in `< 16ms`!)
     - `pub settings_busy_action: String` (e.g. `""` vs `"syncing_bridge_docs"`, `"cleaning_tasks"`, `"registering_project"`)
     - `pub default_workspace_browsing: bool` (prevents duplicate PowerShell `FolderBrowserDialog` spawns on `SettingsPage`!)
     - `pub retry_backoff_in_flight: bool` (keeps orchestration visibly busy & cancellable during the 400ms auto-retry backoff sleep — `AUD-12`!).
   - Helper `pub fn has_any_orchestration_busy(&self) -> bool` on `RuntimeSnapshot`:
     `self.active_operations() > 0 || self.codex_mediating_permission || !self.orch_busy_action.is_empty() || self.retry_backoff_in_flight || self.orchestration.control.active_execution_op_id.is_some()`

3. **Eliminate `block_on` in `resolve_blocked_step_via_codex_and_rerun` (`AUD-01`):**
   - Keep `pub fn resolve_blocked_step_via_codex_and_rerun(&self, workspace: &str) -> Result<String, String>` (or add `spawn_resolve_blocked_step_via_codex_and_rerun` for the Slint UI callback while keeping test helpers deterministic if any test calls it):
     - First Check: verify no existing turn/mediation/busy action is running, locate `(task, head_op, vi)` via `locate_active_recoverable_head_op()`, verify `Slot 1 · Codex` is `Connected` & `Idle`!
     - Synchronously under `self.inner.lock()` (`< 1ms`): clear `auto_da2_postblock_attempts` & `in_turn_da3_escalated_ops` for `head_op.operation_id`, set `g.snapshot.codex_mediating_permission = true`, set `g.snapshot.codex_mediating_banner_text = "⏳ Codex (DA2) đang thẩm định bước bị chặn..."`, mark `Slot 1 · Codex` `operation_state = SlotOperationState::Sending` (`AUD-10`), and call `self.emit()`!
     - Spawn `arbitrate_post_block_step_with_codex(&task, &head_op, &ws, false)` onto `self.tokio_rt.spawn(...)` (with `ResetOnDrop` clearing `codex_mediating_permission` and restoring Codex `Idle` on completion/cancel/error, and updating `orchestration.control.last_feedback` + `self.emit()`)!
     - Return `Ok(banner_msg)` in **`< 1ms`** — **zero `tokio_rt.block_on` on the UI thread!**

4. **Non-Blocking Async UI Wrappers for Heavy Git / SHA-256 / Multi-File Operations (`AUD-02`, `AUD-03`, `AUD-04`, `AUD-05`, `AUD-27`):**
   - Preserve existing synchronous `RuntimeManager` methods (`step_next_orchestration`, `start_orchestration`, `retry_and_dispatch_recoverable_operation`, `user_grant_scope_and_rerun_blocked_step`, `accept_existing_target_files_and_proceed`, `accept_verified_work_and_skip_queued_revision`, `preserve_verified_code_vcp_commit`, `create_task_from_plan_proposal`, `acknowledge_unknown_operation`, `reconcile_workspace_ownership`, `sync_all_project_bridge_documents`, `cleanup_finished_and_draft_tasks`) intact so **all 116 existing synchronous unit/integration tests continue to pass without changing test semantics**!
   - For the Slint UI callbacks in `v2/src/main.rs`, add non-blocking `spawn_*_async` methods on `RuntimeManager` (using `self.tokio_rt.spawn` + `tokio::task::spawn_blocking`):
     1. `spawn_start_or_step_orchestration_async(&self, workspace: String, is_start: bool)` (`on_wf_run_primary`)
     2. `spawn_retry_recoverable_operation_async(&self, task_id: String, specific_op_id: Option<String>, workspace: String)` (`on_wf_banner_retry_failed`, `on_inspector_retry_selected_step`)
     3. `spawn_user_grant_and_rerun_async(&self, workspace: String)` (`on_wf_user_grant_and_rerun`)
     4. `spawn_accept_existing_and_verify_async(&self, workspace: String)` (`on_wf_accept_existing_and_verify`)
     5. `spawn_fast_accept_verified_async(&self, task_id: String)` (`on_wf_fast_accept_verified`)
     6. `spawn_vcp_local_commit_async(&self, task_id: String)` (`on_wf_banner_vcp_commit`)
     7. `spawn_approve_or_create_plan_async(&self, proposal: WorkflowPlanProposal, start_immediately: bool, on_done: ...)` (`on_approve_plan_and_start`, `on_create_plan_only` — latches `approving_plan_uids.insert(plan_uid)` + `orch_busy_action = "approving_plan"` + `emit()` in `< 1ms`, creates tasks + `.bridge` files on `spawn_blocking`, and invokes `slint::invoke_from_event_loop` to switch to `WorkflowsPage` cleanly when ready!)
     8. `spawn_reconcile_or_ack_async` (`on_acknowledge_unknown`, `on_gov_reconcile_ownership`)
     9. `spawn_sync_bridge_docs_async` & `spawn_cleanup_finished_tasks_async` (`on_sync_bridge_docs`, `on_cleanup_finished_tasks`)
   - Every `spawn_*_async` method:
     - Atomically checks `!g.snapshot.has_any_orchestration_busy()` (rejecting duplicate rapid clicks immediately!), sets `orch_busy_action` (or `settings_busy_action`) + localized `"⏳ Đang xử lý..."` `last_feedback` in `< 1ms`, calls `self.emit()` so buttons disable immediately on the UI frame (`< 16ms`), executes the heavy `git` / SHA-256 / SQLite / `.bridge` work on `spawn_blocking`, records any `Err` cleanly into `orchestration.control.last_feedback` (or `settings` feedback callback) and clears `orch_busy_action` via `ResetOnDrop` + `self.emit()`!

---

### Deliverable 2 — Codex DA2 Busy Lock, Cancellability, Timeouts & Clean `<= 3s` Window Shutdown (`AUD-10..12`, `AUD-16..21`)

1. **Codex DA2 Slot Busy State, Real Cancellation & `60s` Timeout (`AUD-10`, `AUD-17`):**
   - Inside `query_codex_da2_readonly(&self, prompt: &str)` (`v2/src/runtime/mod.rs:9684`):
     - Under `self.inner.lock()` before running the turn (for real non-mock connections, and also track `codex_da2_cancel_tx` for cancel tests!):
       - Verify `s.connection_state == Connected && s.operation_state == Idle`.
       - Set `s.operation_state = SlotOperationState::Sending` (with `s.current_assignment = "Codex (DA2) Permission Arbitration".into()`), create `(cancel_tx, cancel_rx) = oneshot::channel::<()>()`, and register `g.cancels.insert(SlotId::Codex, cancel_tx)`!
       - Emit `self.emit()` and arm a `ResetOnDrop` guard that removes `g.cancels.remove(&SlotId::Codex)` and restores `Slot 1 · Codex` `operation_state = SlotOperationState::Idle` (and `current_assignment = "Idle (Chief Supervisor)"`) when `query_codex_da2_readonly` exits via `Ok`, `Err`, timeout, or cancel!
     - Wrap `conn.send_message(prompt, None, None, cached_quota.as_ref(), ev_tx, cancel_rx)` in a `60s` bound: if 60s elapses without completion, fire an internal cancel/timeout signal or wrap with `tokio::time::timeout(Duration::from_secs(60), ...)` (if timed out, call `conn.proc_interrupt_or_shutdown` / mark timed out cleanly so `guard` drops without leaking a wedged handle!). Better yet: spawn a `60s` timer task that triggers `cancel_tx` automatically after `60s` so `CodexConnection::send_message` sends `turn/interrupt` cleanly on its `cancel_rx` branch!
   - Guard all conflicting entry points when `g.snapshot.codex_mediating_permission || !g.snapshot.orch_busy_action.is_empty() || g.snapshot.retry_backoff_in_flight`:
     - `RuntimeManager::send_message` (`4625`): block Direct Chat while `codex_mediating_permission` / `orch_busy_action` / `retry_backoff_in_flight` is active (`HG-03` / `RT-R31` sequential lock).
     - `step_next_orchestration`, `locate_active_recoverable_head_op`, `select_registered_project`, `cleanup_finished_and_draft_tasks`, `disconnect_slot(SlotId::Codex)` (treat `codex_mediating_permission` as an active op!).
   - In `cancel_orchestration()` (`v2/src/runtime/mod.rs:6339`):
     - Check if `g.snapshot.codex_mediating_permission` or `g.retry_backoff_in_flight` is active!
     - If `was_codex_mediating` is true, also call `self.cancel_active_turn(SlotId::Codex)` (firing Codex's `cancel_tx`!) in addition to cancelling `active_slot`! That immediately unblocks `query_codex_da2_readonly` -> unblocks `escalation_pump.await` (`9338`) -> lets `finalize_orchestrated_operation` finish cleanly -> and restores all action buttons to Ready!
     - If post-turn auto-DA2 or Flow B manual DA2 was cancelled (when `active_execution_op_id` was `None`), clear `codex_mediating_permission`, keep the blocked step safely in its halted recoverable state (`Blocked` / `Failed`, **without** cancelling the whole task to `TaskState::Cancelled`!), set `control_state = OrchestrationControlState::Idle`, set `last_feedback = "Đã hủy lượt thẩm định Codex (DA2) — bạn có thể bấm Chạy lại hoặc Cấp quyền trực tiếp."`, and `self.emit()` so the 3 resolution buttons immediately light back up!

2. **400ms Auto-Retry Backoff Guard (`AUD-12`):**
   - Across `tokio::time::sleep(Duration::from_millis(400)).await` (`v2/src/runtime/mod.rs:9574`), set `g.snapshot.retry_backoff_in_flight = true` (cleared via `ResetOnDrop`) and select against a cancel channel / check `manual_pause_active || control_state.blocks_new_dispatch()` right after waking so `Pause` / `Cancel` during those 400ms aborts the retry deterministically.

3. **Slot Connection Pre-Checks & `⏹ Hủy kết nối` Abort (`AUD-11`, `AUD-21`):**
   - At the very top of `bind_and_connect_existing_session` (`2454`) and `create_new_session_for_slot` (`2546`), reject `matches!(s.connection_state, SlotConnectionState::Connecting | SlotConnectionState::Reconnecting)` **before** mutating `session_generation` or clearing `s.messages`!
   - Store `connect_aborts: HashMap<SlotId, tokio::task::AbortHandle>` on `RuntimeInner`. When `spawn_slot_connect` spawns the Tokio task, store `jh.abort_handle()` in `g.connect_aborts` (cleaned up on completion if epoch matches).
   - In `disconnect_slot(slot_id)` (`3223`), remove and call `.abort()` on any active `AbortHandle` in `g.connect_aborts`, transitioning `Connecting | Reconnecting -> Disconnected` immediately and killing the connecting child CLI (`kill_on_drop(true)`).

4. **Bounded Timeouts Across Translator, Quota & Adapter Subprocesses (`AUD-18`, `AUD-19`, `AUD-20`):**
   - **`SidecarTranslator` (`v2/src/runtime/translator.rs:172`):** Store an `Arc<Mutex<Option<oneshot::Sender<()>>>>` active cancel token on `SidecarTranslator` (fired on `shutdown()` AND after a `90s` turn timer!). If `conn.send_message` times out (`90s`) or cancels, take & shutdown `guard.take()` and return a localized error so `translating_keys` always unlocks!
   - **`read_codex_rate_limits` (`v2/src/adapters/codex.rs:355`):** Wrap `call_initialize(&mut proc)` in `tokio::time::timeout(Duration::from_secs(15), ...)` and ensure `proc.shutdown().await` runs unconditionally on both `Ok` and `Err` paths so `quota_refresh_lock` can never wedge!
   - **Adapter CLI Commands (`v2/src/adapters/codex.rs:52–120`, `v2/src/adapters/agy.rs:2155–2205`, `2420`):** Add `.kill_on_drop(true)` and `tokio::time::timeout(Duration::from_secs(12), ...)` to `codex --version`, `codex app-server`, `tasklist`, `agy conversations list`, `agy --version`, and `delete_session`.
   - **5-Second Post-Cancel Grace Timer (`v2/src/adapters/codex.rs:835`, `v2/src/adapters/agy.rs:3008`):** In `CodexConnection::send_message` and `AgyConnection::send_message`, once `cancel_sent == true`, arm a `5s` deadline (`tokio::time::sleep(Duration::from_secs(5))`) in `tokio::select!`; if the child CLI still hasn't finished its cancelled turn after `5s`, call `self.proc.shutdown().await`, set `self.alive = false`, and return `TurnEndKind::Cancelled` deterministically so `"Đang hủy…"` never hangs forever!

5. **Clean `<= 3s` Window Close & Shutdown (`AUD-16`):**
   - In `v2/src/main.rs` (right before `ui.run()`), register:
     ```rust
     ui.window().on_close_requested(|| {
         let _ = slint::quit_event_loop();
         slint::CloseRequestResponse::HideWindow
     });
     ```
   - In `RuntimeManager::shutdown_all(&self)` (`v2/src/runtime/mod.rs:8736`):
     1. First lock `self.inner.lock()`: drain and trigger **every** `cancel_tx` in `g.cancels`, and abort every `AbortHandle` in `g.connect_aborts`!
     2. Trigger the `SidecarTranslator`'s active cancel token!
     3. Wrap the async `translator.shutdown()` + per-slot `conn.shutdown()` loop inside `tokio::time::timeout(Duration::from_secs(3), ...)` so closing Bridge V2 (`✕`, `Alt+F4`, or Taskbar Close) **always** exits cleanly within `<= 3 seconds` with zero lingering child processes!

---

### Deliverable 3 — Universal `< 16ms` Button Busy-Lock & Cancel-Restores-Ready Across All 5 Pages (`AUD-24` .. `AUD-27`)

1. **`AppHeader` (`v2/ui/components/header.slint`, `v2/ui/app.slint`, `v2/src/main.rs`):**
   - Add `in property <bool> orch-is-cancelling: false;` (`orch-is-cancelling` on `MainWindow`).
   - In `compute_header_orch_controls` (`v2/src/main.rs:4101`):
     - Treat `snap.codex_mediating_permission || !snap.orch_busy_action.is_empty() || snap.retry_backoff_in_flight` as active running orchestration:
       - When `snap.codex_mediating_permission` is true: `orch_control_label = "CODEX DA2"` (VI: `"CODEX ĐANG DUYỆT"`), `tone = "blue"`, `controls_active = true`, `can_cancel = !is_cancelling`!
     - Set `is_cancelling = ctrl.control_state == OrchestrationControlState::CancelRequested || SlotId::ALL.iter().any(|&s| snap.slot(s).operation_state == SlotOperationState::Cancelling)`.
     - When `is_cancelling` is `true`, `controls_active = true`, **`can_cancel = false`**, and `header.slint` renders the button disabled with label **`"Đang hủy…"` / `"Cancelling…"`** (preventing repeated Cancel spam while showing instant `< 16ms` feedback!). Once native stop confirms, `controls_active` / `can_cancel` clear and action buttons on `Workflows` / `Interaction` restore to Ready!
   - Lock `AppHeader`'s `Dự án ▾` dropdown (`locked: root.project-switch-locked`) whenever `snap.has_any_orchestration_busy()` is `true`!

2. **`WorkflowsPage` & `InspectorPanel` (`v2/ui/pages/workflows.slint`, `v2/ui/components/inspector.slint`, `v2/ui/app.slint`, `v2/src/main.rs`):**
   - Add `in property <bool> can-run-primary: false;` and `in property <bool> action-busy: false;` + `in property <string> action-busy-label: "";` to `WorkflowsPage` and `InspectorPanel` (wired from `MainWindow`: `wf-can-run-primary`, `wf-action-busy`, `wf-action-busy-label`).
   - Compute `wf_action_busy = snap.has_any_orchestration_busy() || ctrl.control_state == OrchestrationControlState::CancelRequested`.
   - Compute `wf_can_run_primary`: `true` **only** when `!wf_action_busy`, `!has_unresolved_unknown_or_hold`, `!needs_reassessment`, `active_task` exists and `!matches!(task.state, TaskState::Completed | TaskState::Cancelled)`, and there is a dispatchable or recoverable step (and not blocked on missing manual write approval when `banner_kind == "write-approval"`).
   - In `workflows.slint:200–226`:
     - Bind `run-ta.enabled: root.can-run-primary && !root.action-busy;` with muted styling (`opacity: 0.52`, `mouse-cursor: default`) when disabled, and display `root.action-busy-label` (e.g. `"⏳ Đang chạy..."` / `"⏳ Codex đang duyệt..."`) when `root.action-busy` is `true`!
   - Gate **every** contextual banner action button (`workflows.slint:303–539`) and **every** `InspectorPanel` action button (`inspector.slint:440–448, 636–681, 1009–1013`) on `enabled: !root.action-busy` (plus existing preconditions like `codex-connected-for-mediation`), updating VCP Commit / Codex DA2 button text to `"⏳ Đang xử lý..."` while `action-busy` is `true`!

3. **`InteractionPage` & `ExpandedEditorDialog` (`v2/ui/pages/interaction.slint`, `v2/ui/components/expanded_editor.slint`, `v2/src/main.rs`):**
   - Add `in property <bool> target-cancelling: false;` and `in property <bool> target-connecting: false;` and `in property <bool> plan-action-busy: false;` (or per-message `msg.plan-approving: bool` on `ChatMessageModel`).
   - When `target_view.operation_state == SlotOperationState::Cancelling`, show the `⏹ Đang hủy…` button with **`enabled: false`** (`opacity: 0.6`, `mouse-cursor: default`) instead of allowing repeated Cancel clicks!
   - Disable `Gửi` (`Send`) and `+ Thread mới` whenever `target_sending || target_connecting || snap.has_any_orchestration_busy()` (`RT-R31` Global Sequential Lock — visually reflected on the Send & `+ Thread mới` buttons!).
   - Disable Plan Card `✓ Duyệt & Bắt đầu Quy trình` and `Chỉ tạo Kế hoạch` immediately (`< 16ms`, showing `"⏳ Đang khởi tạo quy trình..."`) when `snap.approving_plan_uids.contains(&plan.plan_uid)` or `snap.has_any_orchestration_busy()`!

4. **`AgentsPage`, `SessionPickerDialog` & `NavSidebar` (`v2/ui/pages/agents.slint`, `v2/ui/components/session_picker.slint`, `v2/ui/components/sidebar.slint`):**
   - In `agents.slint:674–681`: add `enabled: !root.selected-agent.is-busy && !root.action-busy;` to **`Chọn phiên khác...`** (`Change Session...`) and **`+ Tạo phiên mới...`** (`+ New Session...`), plus **`Xác nhận đã đối soát`**, **`Đối soát & Mở khóa`**, and **`+ Yêu cầu quyền ghi`** (also prevent duplicate identical `Pending` approval rows on rapid click!).
   - In `agents.slint:682–695`: add a **`⏹ Hủy kết nối` (`Cancel Connect`)** danger button (`clicked => { root.disconnect-slot(root.selected-agent-index); }`) whenever `root.selected-agent.is-connecting` (`Connecting | Reconnecting`) is `true` (`AgentSlotModel.is-connecting: bool`) so the user can abort any slow/stuck CLI connection in `< 16ms` and immediately restore `Kết nối` / `+ Tạo phiên mới...` to clickable!
   - In `session_picker.slint:615–638`: gate `+ Thread mới` / `+ Phiên mới` and `Kết nối phiên này` on `!root.slot-busy`.
   - In `sidebar.slint:435–455`: add `enabled: !root.quota-refreshing;` and `mouse-cursor: root.quota-refreshing ? default : pointer;` on `q-ref-ta`.

5. **`SettingsPage` & `AddProjectDialog` (`v2/ui/pages/settings.slint`, `v2/ui/components/add_project_dialog.slint`):**
   - Add `default-workspace-browsing` (`enabled: !root.default-workspace-browsing`) on the `SettingsPage` default workspace folder browse button (`settings.slint:619–637`).
   - Add `settings-busy` (`!snap.settings_busy_action.is_empty() || snap.has_any_orchestration_busy()`) disabling `↻ Đồng bộ INDEX.md` (showing `"⏳ Đang đồng bộ..."` when `"syncing_bridge_docs"`), `Dọn tác vụ đã xong/hủy`, `Dọn cả tác vụ nháp` (showing `"⏳ Đang dọn dẹp..."` when `"cleaning_tasks"`), `+ Thêm vào .gitignore`, and `AddProjectDialog` `Đăng ký dự án`.

---

## 3. Required Stage 4A Automated Regression Tests

Add deterministic unit/integration tests covering:
1. **`stage4a_resolve_via_codex_is_non_blocking_marks_codex_busy_and_supports_cancel_restoring_ready`:**
   - Simulates a slow Codex DA2 arbitration (e.g. waiting on a channel/barrier for up to several seconds).
   - Verifies calling `spawn_resolve_blocked_step_via_codex_and_rerun` (the UI handler path!) returns in **`< 50ms`** (never blocking on the Codex turn!), immediately sets `snap.codex_mediating_permission == true` and `Slot 1 · Codex` `operation_state == SlotOperationState::Sending`, blocks concurrent `send_message(SlotId::Codex, ...)` and `step_next_orchestration`, enables Header `Cancel` (`can_cancel == true`), and when `cancel_orchestration()` is called mid-arbitration, immediately interrupts Codex, clears `codex_mediating_permission`, restores `Slot 1 · Codex` to `Idle`, preserves the task in its recoverable halted state (NOT `TaskState::Cancelled`!), and restores `wf_action_busy == false` so resolution buttons re-enable!
2. **`stage4a_slot_connect_blocks_concurrent_new_session_wipe_and_disconnect_aborts_inflight_connect`:**
   - Verifies that while a slot is `Connecting`, calling `create_new_session_for_slot` or `bind_and_connect_existing_session` returns `Err` **without** wiping existing `s.messages` or bumping `s.session_generation`, and calling `disconnect_slot` aborts the in-flight connect handle and restores `SlotConnectionState::Disconnected` cleanly.
3. **`stage4a_workflow_button_busy_locks_and_shutdown_cancels_active_turns_within_timeout`:**
   - Verifies `wf_can_run_primary` is `false` when a task is `Running`, `Completed`, awaiting `reassessment`, or `orch_busy_action` is non-empty; verifies `is_cancelling` disables duplicate Cancel clicks (`can_cancel == false`, `is_cancelling == true`); and verifies `shutdown_all()` completes promptly (`< 3.5s`) even when a live turn is active by firing all cancel tokens first.

---

## 4. Guardrails
- Zero modifications to `v2/Cargo.toml`, `v2/Cargo.lock`, V1 `crates/`, operational `AGENTS.md` / `.antigravity` / skill files, or `%LOCALAPPDATA%\BridgeV2\state\bridge-v2.sqlite`.
- No mutating Git commands, no GUI window launches/screenshots, no `Stop-Process` on `bridge-v2.exe`.
- Preserve the Stage 3.7 embedded `square.jpg` PE `.exe` & window icon.
- Run `cargo test` (`119+` passed, `0` failed, `0` warnings) and `powershell -ExecutionPolicy Bypass -File scripts/build-portable-release.ps1` inside `v2/`.
