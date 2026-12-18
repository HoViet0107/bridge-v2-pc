# BRIDGE V2 — PHASE 5.5 IMPLEMENTATION ASSIGNMENT
## Unified UI Redesign, Real Single-Choice Dropdowns & Cross-Page Data Synchronization

### 1. Assignment & Scope Authorization

- **Assigned Agent:** **Neon** (Implementation Agent)
- **Coordinator & Independent Reviewer:** **Carbon**
- **Scope:** Bounded **UI Layer Refactor & Cross-Page Data Synchronization (`Phase 5.5`)** across all 5 pages of Bridge V2 (`Workflows`, `Interaction`, `Agents`, `Artifacts`, `Settings`) and the shared App Shell (`Header`, `Sidebar`, `Inspector`, `StatusBar`).
- **Objective:** Replace all confusing/cluttered UI controls, fake cycle-buttons, duplicate headers, debug-style raw code pills, and hardcoded demo placeholders with the **approved 7-image Master Light-Theme UI Redesign (`docs/v2/design/ui/14..20`)**, while **preserving 100% of verified Phase 1–5 backend logic, SQLite schema `v5`, native Markdown rendering, scroll anchoring, and all 65 passing automated tests**.
- **Phase 6 (`Token & Context Optimization`) remains unauthorized until Phase 5 + Phase 5.5 are accepted by the Product Authority.**

---

### 2. Authoritative Visual References (Inspect Before Editing Any `.slint` File)

Read all seven approved Master UI Redesign mockups in `docs/v2/design/ui/`:

1. `docs/v2/design/ui/14-workflows-redesign-main.png` — Main `Workflows` page (unified shell, single concise toolbar, open `Mode` dropdown, human-readable contextual action banner with inline `Approve Write Access`, spacious 4-step dot-grid canvas, right `Inspector`).
2. `docs/v2/design/ui/15-workflows-redesign-new-task-modal.png` — `+ New Task` modal dialog (`Create Orchestrated Task` with `Task Title`, `Target Files / Scope`, side-by-side `Executor Agent` & `Independent Verifier` real dropdowns disabling self-verification, and 4-step `Visual Pipeline Preview`).
3. `docs/v2/design/ui/16-interaction-redesign-unified.png` — `Interaction` page (unified top shell with **no** duplicate page sub-header, single slim context bar with real `Slot` dropdown + `Linked Task` dropdown, preserved full-height native Markdown chat & composer).
4. `docs/v2/design/ui/17-agents-redesign-configuration.png` — `Agents` page, Tab 1 (`Configuration`) (unified shell with **no** duplicate sub-header, `Role & Permissions` tab showing live `N Pending` badge, 2x2 grid of real dropdowns for `Model`, `Reasoning Effort`, `Assigned Project`, and `Session Binding` card).
5. `docs/v2/design/ui/18-agents-redesign-permissions.png` — `Agents` page, Tab 2 (`Role & Permissions`) (clean human-readable layout replacing debug buttons: real `Assigned Role` dropdown, `Write Permissions & Requests` synchronized 2-way with `Workflows`, conditional `Ownership Reconciliation` card only when reconciliation is needed, and compact 5-pill `Persisted Shared Budgets`).
6. `docs/v2/design/ui/19-artifacts-redesign-unified.png` — `Artifacts` page (unified shell, **no** `DemoNoticeBanner` or fake `Sample` badges, real `Task` filter dropdown + `Type` filter dropdown + search, master-detail view backed by real runtime work products).
7. `docs/v2/design/ui/20-settings-redesign-unified.png` — `Settings` page (unified shell, 9 categories with generous scroll padding and zero bottom clipping, real dropdowns replacing `CycleChip`, and 2-way synchronization between `Settings -> Execution -> Default Execution Mode` and `Workflows -> Mode`).

---

### 3. Strict Preservation & Prohibited Changes (Do Not Break Verified Phase 1–5 Behavior!)

1. **Preserve Verified Rust Backend & SQLite `v5` Intact:**
   - Do **NOT** break or rewrite verified core logic in `v2/src/adapters/`, `v2/src/governance/`, `v2/src/orchestration/`, `v2/src/markdown/`, or `v2/src/storage/` (keep `schema_version = 5` backward-compatible with `%LOCALAPPDATA%\BridgeV2\state\bridge-v2.sqlite`; zero data reset).
   - You MAY add clean index/ID-based selection methods on `RuntimeManager` / `UiShellState` and real artifact projection helpers in `v2/src/main.rs` / `v2/src/runtime/mod.rs` to replace old `cycle_*` callbacks, provided all **65 existing unit/integration tests continue to pass untouched**.
2. **Preserve Verified UI Subsystems:**
   - Keep `v2/ui/components/markdown_view.slint` (inline bold/italic/code `FlexboxLayout`, Windows backslash preservation, code copy), `InteractionPage` scroll-anchor & `↓ Jump to Latest` (`DEF-01`..`DEF-04`), `v2/ui/components/session_picker.slint`, and `v2/ui/components/expanded_editor.slint` fully functional.
3. **Mandatory Workflow & Safety Constraints:**
   - **Technology Stack:** Pure Rust + Slint `1.19.1` + Tokio + SQLite (`rusqlite`). Zero new Cargo dependencies (`Cargo.toml` and `Cargo.lock` must remain unchanged).
   - **Rule File Isolation:** Do **NOT** touch any of the 50 operational/global native rule or skill files (`AGENTS.md`, `ANTIGRAVITY.md`, `CLAUDE.md`, `.antigravity/*`, `.agents/**`, `~/.codex/AGENTS.md`) and do **NOT** create `docs/v2/rules/`.
   - **No Live GUI Launch or Screenshots by Agent:** Per Product Authority directive (`docs/v2/DEVELOPMENT_HANDOVER.md`), do **NOT** launch `bridge-v2.exe` desktop windows or run Win32 UI screenshot scripts. Verify strictly via `slint-build` compilation, `cargo test`, `cargo build --release`, and deterministic Rust UI-projection/sync tests.
   - **No Git Mutations & No Real DB Pollution:** Do not run `git add/commit/reset/clean` and do not open or mutate `%LOCALAPPDATA%\BridgeV2\state\bridge-v2.sqlite`.

---

### 4. Reusable Single-Choice Dropdown Component (`SelectDropdown`)

Eliminate **every** fake cycle button (`cycle-workflow`, `cycle-mode`, `cycle-executor`, `cycle-verifier`, `cycle-project`, `cycle-slot-model`, `cycle-slot-effort`, `gov-cycle-slot-role`, and `SettingsPage` `CycleChip`) across the entire app.

Create a clean, reusable native Slint component `SelectDropdown` in `v2/ui/components/common.slint` (using `PopupWindow` anchored cleanly below the trigger box, with `DropdownOptionModel { id: string, label: string, subtitle: string, disabled: bool }`):
- Displays current selected label + crisp `chevron-down` icon (or `lock` icon when `locked: true`).
- Clicking opens a crisp Light-Theme `PopupWindow` menu showing all choices at once:
  - Selected row highlighted in `#EFF6FF` with a blue checkmark `✓` and bold `#2563EB` text.
  - Optional secondary `subtitle` line below each option label (for `Mode` descriptions or `Disabled — cannot verify own code` hints).
  - Disabled rows (`disabled: true`) rendered muted (`Theme.text-muted`), non-clickable, never selectable.
- Clicking an enabled row invokes `selected(index, id)` directly and closes the popup.

---

### 5. Unified App Shell & Removal of Redundant Chrome

1. **Single Unified `AppHeader` (`v2/ui/components/header.slint`):**
   - Left: Bridge V2 logo + `"Bridge V2"` + global **Project `SelectDropdown`** (`Project: VidiSub ▾` — remove the fake `"Sample"` amber pill inside the project dropdown!).
   - Right: Live provider status pills **`● Codex: <status>`** and **`● AGY: <status>`** + subtle `Inspector` toggle button (when on pages using Inspector) + Windows `— □ ×` controls.
   - **REMOVE** the duplicate global `Pause` and `Cancel` buttons from `AppHeader` (execution controls live cleanly in one place on the `Workflows` toolbar, while `StatusBar` shows live orchestration progress everywhere).
2. **Clean `NavSidebar` (`v2/ui/components/sidebar.slint`):**
   - **REMOVE** the duplicate `Projects (Sample)` list from the middle of the left sidebar (project selection belongs exclusively to the top-bar `Project ▾` dropdown and syncs globally).
   - Keep the 5 clean navigation items (`Interaction`, `Workflows`, `Agents`, `Artifacts`, `Settings`) + add the compact bottom-left **`Runtime`** summary card (`● AGY: <status>`, `● Codex: <status>`, `Slots 5 / 5`) above `Settings` or at the bottom of the sidebar matching mockups `14..20`.
3. **Remove Duplicate Page Sub-Headers:**
   - Remove the redundant `60px`/`62px` top title sub-headers (`PageHeaderBar` / duplicate `Codex`/`AGY` badge bars) inside `InteractionPage`, `AgentsPage`, `ArtifactsPage`, and `SettingsPage` so every page sits directly and cleanly inside the unified App Shell as shown in mockups `14..20`.
4. **Synchronized `StatusBar` (`v2/ui/components/statusbar.slint`):**
   - Display concise, truthful live status across all pages:
     `● <Ready / Running / Paused / Waiting Approval>  |  Project: <Project>  |  Active Task: <TASK-ID (done/total) or None>  |  Recovery: <Clear / Reconciliation Required>` + right-side `Auxiliary Panel` toggle.

---

### 6. Page-by-Page Redesign & Cross-Page Data Synchronization Requirements

#### A. Unified Friendly Execution Mode Naming (2-Way Synced Across `Workflows` & `Settings`)
Map the 4 existing `ExecutionMode` variants (`APM01`..`APM04`) to consistent human-friendly labels + subtitles everywhere in UI projections (keeping underlying Rust enum/SQLite serialization `review_only`, `manual_task_execution`, `selected_task_execution`, `bounded_autonomous_execution` 100% compatible):
0. **`Read & Plan Only`** — *"Safe — read & frame prompts only, no file edits"* (`ExecutionMode::ReviewOnly`)
1. **`Step-by-Step (Manual)`** — *"Run 1 step per click"* (`ExecutionMode::ManualTaskExecution`)
2. **`Auto: Current Task`** — *"Run all 4 steps of the selected task"* (`ExecutionMode::SelectedTaskExecution`)
3. **`Auto: All Queued Tasks`** — *"Run task queue until a human approval gate"* (`ExecutionMode::BoundedAutonomousExecution`)

- Changing **`Mode ▾`** on `Workflows` immediately updates `RuntimeManager::set_execution_mode(...)` (persisted in SQLite) **AND** updates `Settings -> Execution -> Default Execution Mode`!
- Changing **`Default Execution Mode ▾`** in `Settings -> Execution` immediately calls `RuntimeManager::set_execution_mode(...)` **AND** updates `Workflows -> Mode ▾`!

#### B. `Workflows` Page + `+ New Task` Modal (`14-workflows-redesign-main.png` & `15-workflows-redesign-new-task-modal.png`)
1. **Single Clean Top Workflow Toolbar Card:**
   - Left: Workflow icon + **Active Task `SelectDropdown`** (lists all real `OrchestratedTask`s for the active project — e.g., `TASK-A660F0: Bilingual Subtitle Export (1/4)`, or `"No tasks yet — click + New Task"` empty state — selecting any task calls `select_orchestrated_task(&task_id)` directly!) + human-readable task status badge (`Ready`, `Running`, `Waiting Approval`, `Paused`, `Needs Review`, `Accepted`, `Completed`, `Blocked`, `Cancelled`) + step progress (`1 / 4 steps` with slim progress bar).
   - Right: `Mode:` **`SelectDropdown`** (4 friendly modes above) + **`▶ Run`** / **`▶ Run Step`** primary button (calls `start_orchestration` in Auto modes `APM03`/`APM04`, or `step_next_orchestration` in `Read & Plan Only` / `Step-by-Step`, with clear dynamic label `"Run Step"` in manual modes and `"Start Auto"` in auto modes) + **`⏸ Pause` / `▶ Resume`** + **`✕ Cancel`** + **`+ New Task`** button.
2. **Remove Inline Task Form & Raw `HG-01..HG-07` Pill Clutter:**
   - Move task creation into a crisp centered modal **`Create Orchestrated Task`** (`new_task_dialog.slint` or overlay in `app.slint`, opened by `+ New Task`):
     - `Task Title` input + `Target Files / Scope` input (comma-separated relative paths, default `src/main.rs`).
     - **`Executor Agent` `SelectDropdown`** (`Hydrogen`, `Neon`, `Carbon`, `Flexible`, plus `Codex` only if eligible, showing live slot connection state e.g. `Hydrogen (Slot 2 · Connected)`).
     - **`Independent Verifier` `SelectDropdown`** listing verifier candidates and **automatically marking the currently selected Executor slot as `disabled: true`** with subtitle `"Disabled — cannot verify own code"` (and auto-switching Verifier to an eligible distinct slot if the user picks the same Executor, making accidental `HG-05` self-review impossible in the UI while keeping backend `HG-05` enforcement intact!).
     - **`Visual Pipeline Preview`** strip: `1. Codex (Frame) → 2. <Executor> (Implement) → 3. <Verifier> (Verify) → 4. Codex (Tech Review)`.
     - `[ Cancel ]` and `[ Create Task ]` buttons.
3. **Human-Readable Contextual Action Banner (Below Toolbar — Shown Only When Action/Feedback Exists):**
   - Replace cryptic raw `HG-01..HG-07` pills with **one** clear contextual banner driven by live runtime state:
     - **Case 1 — Write Permission Needed (`HG-07` waiting/denied on `Implement` or `Revise`):** Amber banner `"Step <N> (<Step Name>) needs permission for <Executor> to edit files in <scope>"` with **one-click inline `[ Approve Write Access ]`** button (which creates the task-scoped `write_workspace_source` request if not yet pending AND approves it as `ProductAuthorityUi` in one click — immediately unblocking `HG-07` without forcing navigation away!) plus `[ View Policy ]` (navigates to `Agents -> Role & Permissions` for that slot if the user wants folder conditions or rejection).
     - **Case 2 — Disconnected Slot (`HG-03`):** Amber banner `"<Slot> is not connected yet. Connect a session before running this step."` with `[ Configure Slot → ]` button jumping to `Agents` for that slot.
     - **Case 3 — Interrupted / Unknown Operation (`DEF-P5-04`):** Amber/blue banner showing either `[ Reconcile & Unlock ]` (when `Unknown`/`Uncertain`) or `[ Re-queue Interrupted Step ]` (when reconciled `Interrupted`).
     - **Case 4 — Mandatory Reassessment (`2` consecutive failures):** Amber banner `"2 consecutive revision failures — reassess root cause before retrying"` with `[ Record Reassessment (Budget 2) ]`.
     - **Case 5 — Ready for Acceptance:** Blue/green banner with `[ Codex Tech Accept ]` (when `WaitingReview` after step 4) or **`[ Approve & Complete Task ]`** (`User Accept -> Complete` when `Accepted`).
4. **Wider, Non-Truncated 4-Step Canvas Cards & Clean Right `Inspector`:**
   - Widen canvas cards (e.g. `184px × 78px`) so `1. Frame Task` / `2. Implement` / `3. Verify` / `4. Tech Review`, agent name (`Codex` / `Hydrogen` / `Carbon`), and status pill (`Completed`, `Needs Write Approval`, `Running`, `Queued`, `Failed`) never truncate into `"Qu..."`.
   - When **no real orchestrated task** exists yet for the selected project, show a clean, honest empty-state card on the canvas (`"No orchestrated tasks in <Project> yet"` + `[ + Create First Task ]` button) instead of misleading hardcoded `WF-012 Sample` nodes!
   - Clean up the `Workflows` right `Inspector` panel to match `14-workflows-redesign-main.png`:
     1. **Selected Step** (`Assigned Agent`, `Target Files`, `Readiness: X / 7 Checks Passed` with human-readable blocker summary).
     2. **Task Acceptance** (2-step checklist: `1. Codex Technical Review` -> `2. Your Final Acceptance`).
     3. **Shared Budgets** (`Planning 0/5`, `Revision 0/5`, `Replan 0/3`, `Retry 0/3`, `Reassess 0/2`).

#### C. `Interaction` Page (`16-interaction-redesign-unified.png`)
- Remove the duplicate top `Interaction` title header bar; keep only the slim **Context Toolbar** at the top of the chat workspace:
  1. **Agent Slot `SelectDropdown`** (`Codex (Slot 1 · ...)`, `Hydrogen (Slot 2 · ...)`, `Neon (Slot 3 · ...)`, `Carbon (Slot 4 · ...)`, `Flexible (Slot 5 · ...)`).
  2. Model & Effort pill (`Gemini 4 Hydrogen · High`).
  3. **Linked Task `SelectDropdown`** synchronized live with `RuntimeSnapshot.orchestration.tasks` for the active project (`TASK-XXXXXX: <Title> (<done>/<total> · <State>)`, plus `None (Direct Free Chat)` — selecting a task selects it as the active task across `Workflows` & `Artifacts`!).
  4. Right side: `Session: <short_id>` pill (clicking opens `Agents` session config or copies ID) + collapse chevron.
- Preserve the entire verified `MarkdownMessageView`, pagination (`Load Older Messages`), scroll anchoring, `↓ Jump to Latest`, and multi-line/expanded composer untouched!

#### D. `Agents` Page — Tab 1 `Configuration` & Tab 2 `Role & Permissions` (`17` & `18`)
1. **Unified Header & Live Pending Badge:**
   - Remove the duplicate top `Agents` page header bar and redundant info banner.
   - Show the 2 detail tabs for the selected slot: **`Configuration`** and **`Role & Permissions`** — with an amber pill badge **`N Pending`** on the `Role & Permissions` tab (and a subtle amber dot on the slot card in the left list) whenever that slot has pending `GovernanceApprovalRequest`s!
2. **Tab 1 (`Configuration`) — Real Single-Choice Dropdowns:**
   - `Provider`: Locked box for fixed slots `1..4`; real `SelectDropdown` (`Antigravity (AGY)` / `OpenAI Codex`) for `Slot 5 · Flexible`.
   - `Model`: Real `SelectDropdown` populated from the slot's live available models (`set_slot_model_by_index` / `set_slot_model`), never blind cycling.
   - `Reasoning Effort`: Real `SelectDropdown` (`Low`, `Medium`, `High`, plus `XHigh` on Codex when supported).
   - `Assigned Project`: Real `SelectDropdown` synchronized 2-way with the global `Project ▾` selector!
   - Keep `Session Binding` (`Change Session...`, `+ New Session`, `Connect`, `Reconnect`, `Disconnect`, `Unbind`, `Clear Context`) intact.
3. **Tab 2 (`Role & Permissions`) — Clean Human-Readable Management (Remove Debug Clutter):**
   - **Section 1 — Role & Write Ownership:**
     - Real **`Assigned Role` `SelectDropdown`** listing valid roles for that slot (`Chief Supervisor (Locked)` on `Codex` unless CSG10; `Junior Executor (Write-Capable)`, `Senior Executor (Write-Capable)`, `Researcher (Read-Only)`, `Tester / QA (Read-Only)`, `Debugger (Read-Only)`, `Reviewer (Read-Only)` on AGY slots) — calling `set_slot_assigned_role` directly.
     - Concise `Authority` and `Workspace Lock` readouts alongside it.
     - Show the amber **`Workspace Ownership Reconciliation Required`** input + `[ Reconcile Ownership ]` button **ONLY** when `gov-slot-needs-ownership-reconcile || selected-agent.is-unknown` is actually true.
   - **Section 2 — Write Permissions & Requests (2-Way Synced with `Workflows`):**
     - **REMOVE** the debug-only `"Deterministic Permission & VCP Check"` card (`Check Write Access` / `Check VCP Commit Gate` raw engine test buttons) and **REMOVE** the verbose raw `L1->L5` rule dump list (or collapse rules behind a clean optional `"View Active Safety Rules (N)"` disclosure toggle defaulted to closed).
     - Show clean, human-readable cards for live `GovernanceApprovalModel` records (highlighting `Pending` requests in soft amber at the top with `[ Approve ]`, `[ Restrict to src/... ]`, `[ Reject ]`, and active grants with `[ Revoke ]`, plus `[ + Request Task Write Access ]` if an active task assigned to this slot needs permission). Approving/revoking here updates `Workflows` readiness immediately!
   - **Section 3 — Persisted Shared Budgets:** Compact 5-pill horizontal strip (`Planning X/5`, `Revision X/5`, `Replan X/3`, `Retry X/3`, `Reassess X/2`).

#### E. `Artifacts` Page — Real Synchronized Work Products (`19-artifacts-redesign-unified.png`)
- **Remove `PageHeaderBar` and `DemoNoticeBanner`**, and **stop showing hardcoded fake `DEMO_ARTIFACTS` (`WF-012-export-plan.json`, `sample://...`)** as active data!
- Build the live `Artifacts` list dynamically in Rust from real persisted/runtime state for the selected project:
  1. Completed/in-progress orchestrated operation outputs (`Step 1: Task Frame & Prompt Plan`, `Step 2: Implementation Report`, `Step 3: Independent Verification Evidence`, `Step 4: Codex Technical Review` — pulling the real captured assistant turn output / summary for each operation in `RuntimeSnapshot.orchestration.operations` & `conversation_messages`!).
  2. Real `GovernanceApprovalRequest` / reconciliation records for tasks in the selected project (`Write Permission Request / Grant`).
  3. Clean empty state when no tasks/artifacts exist yet (`"No work products recorded for <Project> yet. Run an orchestrated task in Workflows to generate plans, reports, and verification records."`).
- Top filter bar uses **2 real `SelectDropdown`s**:
  1. **`Task ▾`**: `All Tasks (<N>)`, plus each real `TASK-XXXXXX: <Title> (<count>)` (synced with active task when jumping from `Workflows`).
  2. **`Type ▾`**: `All Work Products`, `Plans & Frames`, `Implementation Reports`, `Verification & Review`, `Permissions & Governance`.
  3. Search box + Grid/List toggle.
- Right preview pane renders the selected artifact's content cleanly (using `MarkdownMessageView` or crisp structured preview) with working **`[ Open in Interaction ]`** (switches to `Interaction` on that artifact's `SlotId`) and **`[ Copy Content / ID ]`** buttons.

#### F. `Settings` Page — Real Dropdowns, Zero Clipping & 2-Way Sync (`20-settings-redesign-unified.png`)
- Remove the duplicate top `Settings` `PageHeaderBar`; place the 9-category left rail + right `ScrollView` (with `padding-bottom: 28px` so bottom cards never clip at any window size!) directly inside the workspace.
- Replace **all** `CycleChip` controls across all 9 categories with `SelectDropdown` (`Language ▾`, `Startup behavior ▾`, `Default Execution Mode ▾`, `Workflow layout style ▾`, `Keep logs ▾`, `Diagnostics level ▾`).
- Wire **`Execution -> Default Execution Mode ▾`** directly to `RuntimeManager::set_execution_mode(...)` so changing it in `Settings` or in `Workflows` stays 100% synchronized in real time and persists in SQLite!

---

### 7. Verification & Deliverables Required from Neon

1. **Automated Test Verification (No GUI Launch / No Screenshots):**
   - All **65 existing unit & integration tests** must pass without regression.
   - Add targeted Rust integration/projection tests verifying:
     - 2-way `ExecutionMode` synchronization and friendly label mapping (`Read & Plan Only`, `Step-by-Step (Manual)`, `Auto: Current Task`, `Auto: All Queued Tasks`).
     - Direct index/ID selection helpers (model selection, effort selection, role selection, task selection, verifier self-conflict disable list).
     - Live `Artifacts` projection from real orchestrated task operations & governance approvals (zero fake `sample://` rows).
     - One-click inline task write approval helper (`approve_or_grant_active_task_write`) unlocking `HG-07` immediately in both `Workflows` and `Agents`.
   - `cargo test` and `cargo build --release` in `v2/` must succeed with **`0` compiler warnings**.
2. **Integrity Checks:**
   - Verify `Cargo.toml` & `Cargo.lock` unchanged, `50/50` operational rule files unchanged (`docs/v2/rules/` not created), and `%LOCALAPPDATA%\BridgeV2\state\bridge-v2.sqlite` untouched.
3. **Handover Report:**
   - Write concise implementation & test evidence to `docs/v2/verification/phase-05-5-ui-sync/IMPLEMENTATION_REPORT.md` and report back to Carbon.
