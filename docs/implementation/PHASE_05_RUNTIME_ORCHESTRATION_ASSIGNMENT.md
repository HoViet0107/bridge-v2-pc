# BRIDGE V2 — PHASE 5 IMPLEMENTATION
## Deterministic Runtime Orchestration, Sequential Handover & User Execution Control

### 1. Authorization & Role

The Product Authority has officially accepted **Phase 4 — Agent Rules & Governance Engine** (`READY_FOR_ACCEPTANCE` approved on 2026-12-12) and authorized **Phase 5 — Runtime Orchestration**.

- **Assigned Implementation Agent:** **Neon**
- **Suggested Effort:** High
- **External Development Coordinator & Independent Reviewer:** Carbon
- **Authorization Scope:** Phase 5 (`Runtime Orchestration`) **only**. Do **not** proceed automatically to Phase 6 (`Token & Context Optimization`) or Phase 7 (`Workflow Execution & VCP Commits`).

The research program remains administratively closed under `DEC-149`. Do not reopen research or introduce enterprise orchestration infrastructure.

---

### 2. Project Boundaries & Technology Stack

- **Project root:** `C:\Users\ADMIN\Videos\window-app\auto-vidisub\.future\codex-agy-bridge`
- **V2 implementation directory:** `v2/` (all code changes must remain strictly inside `v2/` and verification evidence under `docs/v2/verification/phase-05-implementation/`)
- **Authoritative documentation:** `docs/v2/`
- **Mandatory stack (preserve Phase 1–4 baseline):**
  - Rust + **Slint `1.19.1`** + Tokio + SQLite (`rusqlite`, WAL) + consistent **Light Theme** + Windows 11 x64.
  - Existing working native `codex app-server` and `agy --acp` slot adapters (`v2/src/adapters/`).
  - **Strictly prohibited:** Tauri, Electron, WebView2, browser/HTML/JS frontends, Node.js, external message brokers/queues, separate background daemons, or unapproved Cargo dependencies. Apply **KISS** and **YAGNI** throughout.

### 3. Mandatory Safety & Isolation Invariants

1. **Operational Native Rule File Isolation (Touch-Nothing Rule):**
   - Do **not** modify, overwrite, delete, or replace any existing operational or global instruction/skill files (`AGENTS.md`, `ANTIGRAVITY.md`, `CLAUDE.md`, `.antigravity/*`, `.agents/**`, `~/.codex/AGENTS.md`).
   - Static native rule authoring/migration remains deferred (`DEC-144`); do **not** generate or activate `docs/v2/rules/` in Phase 5.
   - Verify and record SHA-256 integrity of operational rule files before and after implementation.
2. **Preserve V1 & User Data:**
   - Do **not** modify V1 files outside `v2/`.
   - Migrate SQLite additively (`schema_version = 4 -> 5`) without resetting or corrupting existing user conversations (`154` messages), favorites (`3`), persistent slot bindings (`5` slots), governance records, or shared budgets (`5/5/3/3/2`).
3. **Zero Mutating Git Commands:**
   - Execute **zero** mutating Git operations (`git add`, `git commit`, `git reset`, `git checkout`, `git clean`, `git stash`, `git push`, `git pull`). Read-only workspace observation (`git status --porcelain=v1 -uall` / `git rev-parse HEAD`) is permitted for workspace snapshot evidence.
4. **Internal 5-Slot Architecture Invariant:**
   - Preserve the 5 internal slots (`Codex`, `Hydrogen`, `Neon`, `Carbon`, `Flexible`). Inside Bridge V2, **`Codex` (`Slot 1 · DA2`)** remains Chief Technical Supervisor (`CSR-R55`, `DDS-P25`), with user-selected model/effort preserved and **zero** automatic model/provider fallback on quota exhaustion (`DEC-023`).

---

### 4. Selective Authoritative References

Retrieve only the sections needed for Phase 5 (do not load the entire research corpus simultaneously):

- `docs/v2/DECISION_LOG.md` (`DEC-020`–`DEC-035`, `DEC-054`, `DEC-068`, `DEC-144`, `DEC-149`)
- `docs/v2/DEVELOPMENT_HANDOVER.md` & `docs/v2/verification/phase-04-final-retest/KNOWN_LIMITATIONS.md` (`KL-P4-04`, `KL-P4-05`, `KL-P4-06`)
- `docs/v2/research/02-agent-routing.md` (`II.8` Slot Selection, `II.10` Conflict-aware Participation Routing, `II.11` Failure Attribution & Retry/Revision separation)
- `docs/v2/research/04-task-lifecycle.md` (`IV.1–IV.12`: `Task` / `Assignment` / `Attempt` / `RuntimeOperation` separation, readiness & handover gates, recovery)
- `docs/v2/research/08-autonomous-execution.md` (`VIII.1–VIII.8`: sequential execution baseline, execution modes `APM01–APM04`, runtime & session orchestration)
- `docs/v2/research/10-sources/X.6/10.06-execution-runtime-operation-coordination.md` (`ER-01`–`ER-15`, operation state machine, central logical queue, `HG-01`–`HG-07` handover gates, execution evidence)
- `docs/v2/research/10-sources/X.13/10.13-user-control-mechanisms.md` (`Start`, `Pause`, `Resume`, `Cancel`, persistence, honest feedback)

---

### 5. Phase 5 Implementation Requirements

#### 5.1 Distinct Orchestration Entities & State Dimensions (`IV.1–2`, `X.6 §§4 & 7`)
Implement a clean, deterministic Rust orchestration module (e.g., `v2/src/orchestration/mod.rs` integrated cleanly with `RuntimeManager`, `GovernanceEngine`, and `Storage`) modeling:
1. **`OrchestratedTask`:** Logical task unit (`Draft` / `Ready` / `InProgress` / `WaitingVerification` / `WaitingTechnicalAcceptance` / `Accepted` / `Completed` / `Paused` / `Blocked` / `SuspendedQuota` / `Failed` / `Cancelled`) — preserving `Technical Acceptance (Codex)` != `User Acceptance` and `Accepted` != `Completed`.
2. **`TaskAssignment` & `ParticipationRecord`:** Binds `(task_id, role, slot_id, native_session_id, scope_paths, authority_tier)` and records immutable participation history (`Author` / `Modifier` / `Reviewer` / `Supervisor`) for conflict-of-interest checks.
3. **`RuntimeOperation` & `ExecutionAttempt`:**
   - Operation kinds: `FrameTaskPrompt` (Codex `DA2`), `SurveyOrResearch` (read-only), `ImplementChange` (write-capable), `IndependentVerification` (read-only independent slot), `TechnicalReview` (Codex `DA2`), `ReviseImplementation` (write-capable).
   - Operation states (`X.6 §7.3`): `Created`, `Queued`, `Blocked`, `Ready`, `Dispatching`, `Running`, `Waiting` (`WaitingApproval` / `WaitingQuota`), `Verifying`, `Interrupting`, `Interrupted`, `Recovering`, `Completed`, `Failed`, `Cancelled`, `Unknown`.
   - Retrying a failed transport on the same logical operation keeps the `operation_id` and creates a new `ExecutionAttempt` (`attempt_index`), preserving per-operation transport retry accounting.
4. **Separate State Dimensions (`X.6 §7.4`):** Keep `ConnectionState`, `SlotOperationState`, `OrchestrationControlState`, `ActiveExecutionOwner`, and `WriteOwnershipState` distinct. Native disconnection or text output alone never proves source-writing stopped or auto-releases write ownership.

#### 5.2 Sequential Execution Coordinator, Central Queue & Handover Gates (`X.6 §§8–10`)
1. **Single Logical Dependency-Aware Queue:** Maintain one deterministic operation queue in Rust (not pure blind FIFO: blocked operations do not hide eligible independent read-only checks when authorized, while never violating task dependencies).
2. **Sequential Execution Baseline (`AEA-R15`, `X.6 §9.2`):** Enforce at most **one** actively executing orchestrated operation across all 5 slots at any instant (`ActiveExecutionOwner`), distinct from `ExclusiveWriter` source write ownership (`SurveyOrResearch` / `IndependentVerification` / `TechnicalReview` hold execution ownership **without** acquiring write ownership).
3. **7 Deterministic Handover Gates (`HG-01`..`HG-07`):** Before handing over from Operation A to Operation B (e.g., `Codex Frame` -> `Executor Implement` -> `Independent Reviewer Verify` -> `Codex Technical Review` -> `Revise` if rejected):
   - Verify prior operation reached a terminal or safe-transfer state;
   - Verify no unresolved/uncontrolled writer or `Unknown`/`Suspended` hold remains on the workspace;
   - Release prior `Active` execution/write ownership safely (preserving persistent native sessions open for reuse);
   - Persist prior operation result, structured evidence summary, and workspace observation snapshot;
   - Enforce **Conflict-Aware Separation of Duties (`II.10`, `DEC-024`, `CSR-R59`)**: deterministically block assigning any slot or native session that participated as `Author`/`Modifier` on `task_id` (including `Codex` under `CSG10` or `Flexible` prior to clearing) as the `IndependentVerification` / `Reviewer` for that task.

#### 5.3 Mandatory Phase 4 Safety Carryovers (`KL-P4-04`, `KL-P4-05`, `KL-P4-06`)
You **must** close all three Phase 5 architectural carryovers identified during Phase 4 acceptance:
1. **Atomic Dispatch Critical Section & Durable Pre-Dispatch Intent (`KL-P4-04`):**
   - Combine `governance.evaluate` + `consume_if_once` + `ActiveExecutionOwner` claim + `acquire_ownership` (when write-capable) + budget reservation inside **one** atomic `RuntimeInner` lock acquisition, and write the durable `RuntimeOperation` (`Dispatching` intent, `operation_id`, `attempt_id`, `slot_id`, `session_id`, `session_generation`, pre-dispatch workspace baseline) to SQLite **before** invoking the native adapter.
   - If durable intent persistence fails, abort dispatch immediately and roll back the in-memory reservation/ownership.
   - Block `AssignSlotRole` (`GovernanceAction::AssignSlotRole` and `set_slot_assigned_role`) whenever a slot holds an active/`InProgress`/`Dispatching`/`Running`/`Waiting` orchestrated assignment or operation, even between native turns.
2. **OS Filesystem Canonicalization Against NTFS Junctions, Symlinks & 8.3 Aliases (`KL-P4-05`):**
   - Harden workspace path containment (`paths_within_workspace` and orchestration workspace locking) by resolving existing workspace roots and existing target paths—or the nearest existing parent directory plus remaining lexical relative segments when a target file does not yet exist—via `std::fs::canonicalize` (normalizing Windows verbatim `\\?\` / `\\?\UNC\` prefixes consistently), while preserving all existing lexical guards (`..`, drive-relative, root-relative, empty `target_paths`). An in-workspace NTFS directory junction (`mklink /J`) or symlink pointing outside the workspace root must deterministically fail closed (`Denied`).
3. **Confirmed Stop & Machine-Observed Workspace Snapshot (`KL-P4-06`, `REV-R141–152`):**
   - Never treat a cancel/suspend request as confirmed termination until the adapter/child-process turn end is observed (or mark `Unknown` + retain ownership hold if unconfirmed).
   - Capture a lightweight read-only **Workspace Observation Snapshot** (`git rev-parse HEAD` if Git repo, `git status --porcelain=v1 -uall` dirty file list, and SHA-256 hashes of declared `target_paths` inside workspace) before write dispatch, after write completion/interruption, and attach machine-observed workspace status when reconciling `Suspended` / `Uncertain` holds.

#### 5.4 Execution Modes (`APM01–APM04`), Shared Budgets (`5/5/3/3/2`), Per-Handoff Retry & Quota Wait
1. **Execution Modes (`VIII.2`):** Support `ReviewOnly` (`APM01` — blocks write dispatch), `ManualTaskExecution` (`APM02` — dispatches one operation at a time on explicit user step), `SelectedTaskExecution` (`APM03` — runs the active selected orchestrated task through its role chain), and `BoundedAutonomousExecution` (`APM04` — progresses eligible queued operations sequentially within delegated scope until a human gate, quota wait, pause, failure, or completion). Persist mode across restarts without auto-escalating autonomy.
2. **Shared Budget Accounting (`5 / 5 / 3 / 3 / 2`):**
   - Enforce deterministic `reserve -> consume -> release (only if confirmed never executed)` semantics persisted in `shared_budgets`:
     - `Planning Revision (5)`, `Implementation Revision (5)`, `Dynamic Replanning (3)`, `Transport Retry (3)`, `Reassessment (2)`.
   - **Per-Logical-Operation Transport Retry (`3`):** Each distinct logical operation handoff gets up to `3` transport retries after an initial transport failure (do not accumulate transport retries across distinct operations to starve downstream handoffs, and do not allow infinite reset loops).
   - **Mandatory Reassessment Trigger:** After `2` consecutive failed implementation revisions on the same task, deterministically block blind revision `#3` and require reassessment (`Reassessment` budget `2`) or user/Codex escalation.
   - **Quota-Wait Suspension (`DEC-023`, `IV.10`):** When an operation encounters `QuotaExhausted` (including Codex quota exhaustion), transition the operation to `Waiting` (`WaitingQuota`) with the observed reset timestamp: **never** consume `Implementation Revision` budget, **never** auto-switch model/effort/provider, and allow clean `Resume` once quota is available.

#### 5.5 Flexible Slot Mandatory Post-Assignment Clearing (`X.5`, `II.8`, `C05`)
- Track `FlexibleSlotContextState` (`Clean` / `DirtyAssigned` / `PendingClearAfterCompletion`).
- After `Flexible` (`Slot 5`) completes an assignment and its result/evidence is durably persisted, mark `Flexible` as requiring context clear (`reset_flexible_context` / fresh unbound or reset native session state) before `Flexible` can be dispatched to any **new** task/assignment—while retaining `ParticipationRecord`s so `Flexible` still cannot verify its own prior edits.

#### 5.6 Durable User Controls & Minimal Light-Theme Slint UI Integration (`X.13`)
Preserve the approved Phase 1–4 Light Theme design without visual clutter or unnecessary redesign:
1. **App Header (`v2/ui/components/header.slint`):**
   - Activate the existing **`Pause` / `Resume`** button and **`Cancel`** button against real `OrchestrationControlState` and active operations.
   - Persist manual `Paused` state in SQLite (`X.13 §§12–13`): restarting the app, reconnecting a slot, or switching projects must **never** auto-resume a manually paused orchestration. Show truthful intermediate states (e.g., `Pause Requested (finishing active turn)` vs `Paused`).
2. **Inspector & Status Bar (`inspector.slint`, `statusbar.slint`):**
   - Display real orchestration control state, execution mode (`APM01–04`), active execution owner, active write owner, current operation & attempt status, handover/blocker reason, and live `5/5/3/3/2` budget usage.
3. **Minimal Orchestration Control Panel (inside `Workflows` page header/toolbar & `Inspector` — no drag-and-drop graph editor):**
   - Provide clean Light-Theme controls to create/select a bounded orchestrated task (title, target workspace paths, execution mode `APM01–04`, role chain slots: `Codex` supervisor + executor slot + independent verifier slot), **`Start` / `Step Next` / `Pause` / `Resume` / `Cancel`**, and inspect the live operation queue, handover gate status, participation conflict checks, and machine-observed workspace diff summary.
   - Keep `Interaction` as the sole chat surface; orchestrated turns dispatched to a slot must record their prompts/responses cleanly into that slot's durable conversation history without cross-slot contamination.

---

### 6. Explicit Out-of-Scope Boundaries (Do Not Implement Yet)

- **No Phase 6 Context Compression Engine:** Keep operation dispatch prompts concise, structured, and bounded (`DispatchRuleDigest` + task objective + target scope + prior operation evidence summary), without building multi-tier summarization/token-compaction subsystems yet.
- **No Phase 7 Multi-Task DAG Planner or VCP Git Commits:** Do not build automated multi-task DAG decomposition/rewriting or `git add`/`git commit` execution yet.

---

### 7. Required Verification & Deliverables

1. **Automated Unit & Integration Tests (`cargo test` — zero warnings):**
   - Operation lifecycle transitions, durable pre-dispatch intent recovery on simulated crash (`Dispatching`/`Running` -> `Unknown` retaining ownership, zero blind replay).
   - Sequential execution invariant (second operation queued/blocked while first slot executes) & 7 handover gates (`HG-01`..`HG-07`).
   - Conflict-aware separation of duties (`Author` slot/session—including `Flexible` after context clear and `Codex` under `CSG10`—rejected as `IndependentVerification` reviewer).
   - All 3 Phase 4 safety carryovers:
     - Atomic 12-thread race on `evaluate + consume_if_once + acquire_ownership + intent_persist`, plus `AssignSlotRole` blocked while assignment is `InProgress`/`Waiting`;
     - Live NTFS directory junction (`mklink /J`) pointing outside workspace deterministically `Denied`;
     - Confirmed stop vs unconfirmed stop + machine-observed workspace snapshot capture.
   - Per-logical-operation transport retry budget (`3` retries on Operation 1 do not deplete Operation 2's `3` retries), `2`-failure mandatory reassessment gate, and `QuotaExhausted -> WaitingQuota` preserving `Implementation Revision` budget.
   - `Manual Pause` surviving restart without auto-resume, and SQLite `v4 -> v5` migration preserving existing data.
2. **Release Build & Desktop Verification (`cargo build --release` — zero warnings):**
   - Verify the compiled `v2/target/release/bridge-v2.exe` on Windows 11 desktop (using isolated `%LOCALAPPDATA%` for destructive/mutation tests so the user's real DB is never polluted, plus a read-only smoke verification on `v4 -> v5` migration copy).
   - Capture clear desktop screenshots showing Header `Pause`/`Resume`/`Cancel`, orchestration queue & handover progression, conflict-of-interest block, `WaitingQuota` / `Paused` persistence across restart, and Inspector status.
   - Measure startup time, idle RAM/CPU, and confirm `0` leftover `bridge-v2.exe` or orphaned child CLI processes.
3. **Evidence Package under `docs/v2/verification/phase-05-implementation/`:**
   - `IMPLEMENTATION_REPORT.md`
   - `ORCHESTRATION_STATE_AND_GATE_MAPPING.md`
   - `VERIFICATION_RESULTS.md`
   - `KNOWN_LIMITATIONS.md`
   - `screenshots/` & `test-evidence/` (including pre/post operational rule-file SHA-256 verification proving `0` modifications to all 50 operational rule files and `docs/v2/rules/` uncreated).

Stop upon completing Phase 5 implementation and verification, and present your handover report for Carbon's independent Phase 5 review and acceptance testing.
