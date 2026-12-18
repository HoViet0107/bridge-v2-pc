# BRIDGE V2 — BATCH B IMPLEMENTATION ASSIGNMENT
## Header Control Fix, Codex First-Turn Optimization, Conversational Plan Card -> 1-Click Workflow DAG Execution & Gated VCP Commit

### 1. Assignment & Scope

You are **Neon**, the implementation Agent for **Bridge V2**.
Product Authority has accepted Batch A (`UI 01..13 Light Theme + SQLite v6 real projects & settings`) and explicitly authorized **Batch B** to complete the end-to-end original `docs/v2` product flow alongside the two approved UX/performance fixes:

1. **P0-A — Header `Pause` & `Cancel` Truthful Idle State (`header.slint` + `main.rs`):**
   - Fix the defect observed by Product Authority where `● READY` showed active-looking `[⏸ Pause]` and red `[⏹ Cancel]` buttons before anything was started.
   - `orch-can-pause`: **true ONLY when** orchestration is actively `Running` (`ctrl.control_state == OrchestrationControlState::Running || ctrl.active_execution_op_id.is_some()`), OR when resume is actionable (`is_paused`), while `PauseRequested` shows disabled `"Pausing…"`. Do **NOT** allow or highlight `Pause` when `Idle` (`READY`).
   - `orch-can-cancel`: **true ONLY when** an operation is genuinely in-flight (`ctrl.active_execution_op_id.is_some()` or `o.state.is_in_flight()` or `snap.active_operations() > 0`) OR orchestration is currently `Running` / `Paused` / `PauseRequested` on an active non-terminal workflow. Queued operations sitting in `Idle` (`READY`, never started) must **NOT** light up `Cancel` in red!
   - In `v2/ui/components/header.slint`: when `Idle` (`!orch-can-pause && !orch-is-paused && !orch-pause-requested && !orch-can-cancel`), hide the `Pause` and `Cancel` buttons cleanly (or only render them when `orch-controls-active` is true, and when rendered keep disabled controls subtly muted gray, never bright red/dark border when unclickable). Hiding `Pause` and `Cancel` completely when `READY` (`Idle` with nothing running/paused) and showing them immediately when `RUNNING` / `PAUSING` / `PAUSED` or an active turn is running makes the header 100% unmistakable and clean.

2. **P0-B — Codex First-Message Dispatch Optimization & Live Progress Feedback (`adapters/codex.rs` + `runtime/mod.rs` + `interaction.slint`):**
   - **Remove blocking pre-turn RPC:** In `CodexConnection::send_message` (`v2/src/adapters/codex.rs`), remove the synchronous `self.proc.call("account/rateLimits/read", Value::Null)` network round-trip before `turn/start`! Instead:
     - Rely on cached `QuotaSnapshot` (already fetched at `connect` and updated asynchronously via `"account/rateLimits/updated"` notifications). Before calling `conn.send_message`, if `g.snapshot.codex_env.quota_snapshot.as_ref().map(|q| q.is_quota_exhausted()).unwrap_or(false)` is true, fail fast only if cached quota is exhausted — wait: if quota may have reset since last check, only do a quick `read_rate_limits` check **when cached snapshot says exhausted** (to allow automatic recovery after reset!), and **skip `account/rateLimits/read` completely (`0ms` overhead) whenever cached quota is non-exhausted or unknown!**
   - **Rich Live Turn Progress Status (`TurnEvent` + `ChatMessageModel` / `interaction.slint`):**
     - When `codex app-server` resumes a huge historical thread (e.g. `362 MB` `.jsonl.zst` rollout files on first `turn/start`), several seconds/minutes can pass before the first `item/agentMessage/delta` arrives.
     - Surface truthful live progress right inside the streaming assistant message card in `InteractionPage`:
       - Immediately on dispatch (`try_begin_turn` / `spawn_live_orchestrated_turn`), set the streaming message `status_hint` / placeholder status (when `body` is still empty and `streaming == true`) to:
         - For Codex initial turn on an existing resumed thread (`turns_executed == 0`): `"Dispatching to Codex & hydrating thread history (large threads take longer on first turn; + New Thread is instant)..."`
         - Once `TurnStarted` arrives: `"Codex is thinking & analyzing workspace..."`
         - When `item/started` or `item/completed` arrives for `reasoning`, `commandExecution`, `fileRead`, etc. in `adapters/codex.rs`, emit `TurnEvent::ToolActivity { summary }` (e.g. `"Codex reasoning..."` or `"Codex inspecting workspace..."`) and update the streaming message's `meta` / live activity pill so the user sees live movement instead of a frozen blank card!
       - In `v2/ui/pages/interaction.slint`: when `msg.streaming && msg.body == ""`, render a clean subtle pulsing/highlighted status row inside the message bubble showing `msg.status-text` (or `msg.meta`) so the card never looks empty or hung while waiting for first token.
     - Also show a subtle non-intrusive tip banner or helper button in `InteractionPage` toolbar (`+ New Codex Thread` quick action button right next to the Session badge when `Slot 1 · Codex` is selected and idle!) so the user can start a fresh, fast, token-efficient thread in 1 click without even leaving `Interaction`!

3. **Core Batch B Feature — Original `docs/v2` Conversational Codex Planning -> Structured Plan Card -> 1-Click `Approve & Start` -> Automated Sequential Multi-Agent Execution & Codex Final Review (`Module III`, `X.8`, `X.9`, `X.11`, `X.12`):**
   - **3.1 `"Draft Plan"` Assisted Prompt Mode / Quick Action in `Interaction` (`Slot 1 · Codex`):**
     - Add a clean `"✦ Ask Codex for Plan"` toggle/button in the `Interaction` composer bar (shown when `Slot 1 · Codex` is active).
     - When toggled ON (or clicked to wrap the user's request), Bridge appends a compact, token-efficient structured output instruction (~120 tokens, never modifying live `AGENTS.md`) asking Codex to inspect/analyze the user's goal for the active Project (`selected_project_path`) and include a machine-readable `bridge-plan` fenced block (` ```bridge-plan ` JSON) at the end of its human-readable explanation:
       ```json
       {
         "title": "Short workflow title",
         "objective": "Clear bounded implementation & verification objective",
         "target_paths": ["relative/path1.rs", "relative/path2.slint"],
         "include_survey": false,
         "executor_slot": "neon",
         "verifier_slot": "carbon",
         "steps_summary": [
           "Neon implements bounded changes in target_paths",
           "Carbon performs independent read-only verification",
           "Codex performs mandatory final technical review"
         ]
       }
       ```
     - Also detect ` ```bridge-plan ` (or ` ```json ` containing `"target_paths"` and `"title"`) automatically on **any** Codex assistant message even if the user didn't toggle `"✦ Ask Codex for Plan"`, so natural conversation with Codex seamlessly produces an interactive Plan Card whenever Codex proposes a plan!
   - **3.2 Deterministic Plan Parser & Validation (`src/orchestration/plan.rs` or in `src/orchestration/mod.rs`):**
     - Parse `WorkflowPlanProposal` from assistant message markdown (`title`, `objective`, `target_paths`, `include_survey`, `executor_slot`, `verifier_slot`, `steps_summary`), stripping or cleanly separating the raw ` ```bridge-plan ... ``` ` fence from the rendered prose so the user sees clean human Markdown **plus** a native Slint **Structured Plan Approval Card** right inside the message card!
     - Validate deterministically:
       - `executor_slot` defaults to `Neon` (or `Hydrogen` / `Flexible` if specified; never `Codex` for write implementation under `CSG10`).
       - `verifier_slot` defaults to `Carbon` (or `Hydrogen` / `Flexible`, deterministically ensuring `verifier_slot != executor_slot` and `verifier_slot != Codex` for independent verification before Codex final `TechnicalReview`).
       - `target_paths` validated via `paths_within_workspace(&project_workspace_path, &target_paths)`. If Codex omitted `target_paths` or gave `"."`, normalize/validate safely within workspace root (e.g. allow `"src"` or specific relative paths; reject `..` or outside-workspace paths with a clear validation warning on the card).
     - Persist approved/linked plan state or task link (`linked_task_id` / `plan_status`) so after clicking `Approve & Start`, the Plan Card updates to `"✓ Approved -> TASK-XXXXXX"` with a `"View Workflow ->"` button (preventing accidental duplicate task creation while keeping full traceability!).
   - **3.3 Native Slint Plan Card inside `Interaction` (`interaction.slint` + `theme.slint`):**
     - When a `ChatMessageModel` has `has_plan: true`, render a crisp Light-Theme **Workflow Plan Proposal Card** below the message prose:
       - Header: `WORKFLOW PLAN PROPOSAL` pill + `plan_title` + target project badge (`Project: <Name>`).
       - Objective summary (`plan_objective`).
       - Scoped Target Paths badge/list (`plan_targets_label`).
       - Visual Role Pipeline chips:
         - Optional `1. Survey (Hydrogen/Neon)` -> `Implement (<Executor>)` -> `Independent Verify (<Verifier>)` -> `Final Tech Review (Codex)`
       - Action Footer (when not yet approved/created):
         - **`✓ Approve & Start Workflow`** (primary blue/green CTA):
           1. Creates the bounded `OrchestratedTask` + DAG operations **without redundant `FrameTaskPrompt`** when the plan already came directly from Codex! Specifically: add `create_planned_task(...)` (or `skip_initial_frame: bool` on task creation) so a Codex-authored Plan Card doesn't waste tokens calling Codex `FrameTaskPrompt` a second time — its operations start directly at `[Optional Survey] -> ImplementChange (Executor) -> IndependentVerification (Verifier) -> TechnicalReview (Codex)`! (Keep existing `create_bounded_task` intact so all 72 existing tests continue to pass 100%!).
           2. Automatically records **Task-scoped `WriteWorkspaceSource` approval** for `executor_slot` on `target_paths` (since the Product Authority explicitly clicked **`Approve & Start Workflow`** on a card displaying the exact `executor_slot`, `workspace_path`, and `target_paths` — satisfying `DA3` explicit bounded preauthorization `VII.11` / `GOV-G01` / `GOV-G02` with zero extra popup friction!).
           3. Sets `ExecutionMode` to `SelectedTaskExecution` (`APM03`) if currently in `ManualTaskExecution` (or honors `SelectedTaskExecution` / `BoundedAutonomousExecution`; if user explicitly chose `ReviewOnly`, keep `ReviewOnly` and show notice), selects the new task as `active_task_id`, switches view (or offers 1-click / smooth switch to `Workflows` while starting dispatch immediately) and starts `start_orchestration(&workspace)`!
         - **`Create Plan Only (Review DAG)`** (secondary button): creates the task & switches to `Workflows` in `Ready` state without auto-dispatching yet, in case the user wants to inspect nodes or step manually.
         - **`Request Plan Revision`** (subtle button): pre-fills the `Interaction` composer with `"Please revise the proposed plan: "` and focuses `Slot 1 · Codex` (consuming/tracking `planning_revision` budget only when revised plan is submitted if applicable, or keeping it lightweight).
   - **3.4 Token-Efficient Handoff Prompts & Honest Completion + Optional VCP Local Stage & Commit (`IV.9`, `VCP Addendum`, `X.14`):**
     - Ensure `build_bounded_dispatch_prompt` passes concise, high-signal context between steps (`Codex Plan Objective + Target Scope` -> `Executor` -> `Executor's factual summary + workspace file diff` -> `Independent Verifier` -> `Both summaries + workspace diff` -> `Codex Final Technical Review`), minimizing token usage while maximizing accuracy.
     - In `Codex TechnicalReview` prompt, instruct Codex to conclude with an explicit verdict marker (`VERDICT: APPROVE` or `VERDICT: REVISE` + concise findings).
       - In `finalize_orchestrated_operation` for `OperationKind::TechnicalReview`:
         - Check the final response text: ONLY mark `task.technical_accepted = true` and `task.state = TaskState::Accepted` when Codex did **not** issue `VERDICT: REVISE` / `VERDICT: REJECT`! If Codex outputs `VERDICT: REVISE` (or `VERDICT: REJECT`), do **not** falsely mark `technical_accepted = true` — instead enqueue a bounded `ReviseImplementation` -> `IndependentVerification` -> `TechnicalReview` cycle (respecting the `Implementation Revision (5)` budget and `2-consecutive-failure Reassessment (2)` gate!) or mark `TaskState::InProgress` / `Blocked` truthfully! (Ensure existing unit tests where mock `TechnicalReview` returns generic completion text without `VERDICT: REVISE` continue to pass `technical_accepted = true`, while an explicit `VERDICT: REVISE` triggers the bounded revision loop!).
       - Similarly for `OperationKind::IndependentVerification`: if the independent verifier outputs `VERDICT: FAIL` or `VERDICT: REVISE`, record revision failure & enqueue bounded revision instead of advancing blindly to `WaitingTechnicalAcceptance`!
     - **Optional Gated VCP Local Commit Action (`VCP Addendum` + `Settings -> Security: vcp.local_commit_enabled`):**
       - When a task reaches `Completed` (both `Codex Technical Acceptance` AND explicit `Product Authority User Acceptance` are true) AND `vcp.local_commit_enabled` is enabled in `Settings -> Security` (and `.git` exists in `task.workspace_path`), surface an explicit **`Preserve Verified Code (VCP Local Commit)`** action button on the `Workflows` green completion banner / `Inspector` (never silent background git commit without explicit user click, and NEVER `git push`!).
       - Clicking **`Preserve Verified Code (VCP Local Commit)`**:
         1. Runs `evaluate_vcp_candidate` through `GovernanceEngine` verifying: `author_slot`, independent `verifier_slot != author_slot`, `codex_technical_acceptance == true`, `user_accepted == true`, and all changed/target files inside `task.workspace_path`.
         2. Runs `git status --porcelain` in `task.workspace_path` to verify modified paths stay strictly within `task.target_paths` (if unrelated dirty files exist outside `target_paths`, only stage exact `task.target_paths` via `git add -- <target_paths>` and verify `git diff --cached --name-only` contains ONLY approved `target_paths`; fail closed without committing if anything outside `target_paths` would be staged!).
         3. Commits locally via `git commit -m "vcp(<task_id>): <task_title>"` (strictly local commit on `task.workspace_path`, NEVER on Bridge V2's own repo during tests unless explicitly targeted in a temp git dir test, and NEVER `git push`!). Records the commit hash into `Artifacts` / `slot_journal`.

---

### 2. Hard Guardrails (Mandatory)

1. **Do NOT modify `v2/Cargo.toml` or `v2/Cargo.lock`.**
2. **Do NOT modify V1 (`crates/`) or any operational rule/skill files (`AGENTS.md`, `ANTIGRAVITY.md`, `CLAUDE.md`, `.antigravity`, global skills).** All 46 SHA-256 hashes in `pre-batch-a-rule-baseline.json` must remain 100% identical.
3. **Do NOT execute Git mutations on the live `auto-vidisub` or `codex-agy-bridge` repository** (unit tests for VCP local commit must use an isolated `std::env::temp_dir()` temporary Git repository!).
4. **Preserve all 72 existing automated tests** and add comprehensive unit/integration tests covering:
   - Header `orch_can_pause` / `orch_can_cancel` idle vs active/paused behavior (`TASK-BD707F` queued in `Idle` must have `can_pause == false` and `can_cancel == false`).
   - Codex `send_message` zero-overhead quota check (skips `account/rateLimits/read` RPC when cached quota is healthy, checks when cached quota was exhausted).
   - `bridge-plan` parser & validator (prose extraction, target path workspace containment, role conflict resolution `verifier != executor`, invalid traversal rejection).
   - 1-click `approve_and_start_planned_task` (`create_planned_task` skipping redundant `FrameTaskPrompt`, recording Task-scoped `WriteWorkspaceSource` approval for `executor_slot`, setting `active_task_id`, and preserving `5/5/3/3/2` shared budgets).
   - Verdict-aware `IndependentVerification` / `TechnicalReview` (`VERDICT: REVISE` enqueues bounded `ReviseImplementation -> IndependentVerification -> TechnicalReview` cycle and increments revision failure counter toward the 2-failure reassessment gate; `VERDICT: APPROVE` advances cleanly).
   - VCP scoped local stage & commit in an isolated temp Git repo (verifies unrelated untracked/modified files outside `target_paths` are untouched and unstaged, and `git push` is never invoked).
5. **Zero compiler warnings** on both `cargo test` and `cargo build --release`. Do NOT leave any running `bridge-v2.exe` process after checks.
6. Write concise implementation evidence to:
   `docs/v2/verification/batch-b-plan-to-execution/IMPLEMENTATION_REPORT.md`
