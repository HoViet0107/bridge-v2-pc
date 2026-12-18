# BRIDGE V2 — BATCH A IMPLEMENTATION ASSIGNMENT
## Original UI Alignment (`01..13`), Real Project Registry (`X.7`), Durable Settings (`X.14`), and Slint Popup/Modal Fixes

**Assigned Executor:** Neon (`self` subagent)  
**Coordinator & Reviewer:** Carbon  
**Target Directory:** `C:\Users\ADMIN\Videos\window-app\auto-vidisub\.future\codex-agy-bridge\v2`  
**Implementation Evidence Directory:** `C:\Users\ADMIN\Videos\window-app\auto-vidisub\.future\codex-agy-bridge\docs\v2\verification\batch-a-original-ui-alignment\`

---

### 1. Hard Boundaries & Invariants
1. **Technology Stack:** Rust + Slint `1.19.1` + Tokio + SQLite (`rusqlite`, WAL) in consistent **Light Theme**. Do **NOT** modify `Cargo.toml` or `Cargo.lock`, and do **NOT** add any external dependencies.
2. **Operational Rule Isolation (`DEC-144`):** Do **NOT** touch V1 (`crates/`), `AGENTS.md`, `ANTIGRAVITY.md`, `CLAUDE.md`, `.antigravity/`, or any operational/global skill/rule files. Do **NOT** run `git add`, `git commit`, `git reset`, or mutate Git state.
3. **Preserve All Accepted Phase 1–5 Capabilities:**
   - Native Codex App Server & AGY ACP adapters, session enumeration, Session Picker, Favorites, native history pagination, scroll anchoring + `Jump to Latest`, inline/block Markdown rendering, multiline auto-growing composer + `ExpandedEditorDialog`, per-slot isolated drafts.
   - Five persistent Agent Slots (`Codex`, `Hydrogen`, `Neon`, `Carbon`, `Flexible`), Single-Writer workspace lock, NTFS canonical path containment, participation-aware independence, durable external dispatch intent, crash reconciliation (`OUTCOME_UNKNOWN`), and shared `5/5/3/3/2` budgets.
   - Non-destructive SQLite schema migration (`v5` -> `v6`) preserving 100% of existing rows in `%LOCALAPPDATA%\BridgeV2\state\bridge-v2.sqlite`.

---

### 2. Root-Cause Slint Bug Fixes (Mandatory P0)

#### 2.1. `SelectDropdown` Popup Callback Loss (`v2/ui/components/common.slint`)
- **Defect:** In `SelectDropdown`, `opt-ta.clicked` called `dd-popup.close();` **before** `root.selected(idx, opt.id);`, tearing down the popup item tree in Slint `1.19.1` before firing `selected` (or passing empty `opt.id`), so selections failed to persist or reverted on page switches.
- **Required Fix:**
  - Always invoke `root.selected(idx, opt.id);` **FIRST**, and call `dd-popup.close();` **AFTER** `root.selected(...)`.
  - Ensure every `SelectDropdown` across `AppHeader`, `Interaction`, `Workflows`, `Agents`, `Artifacts`, and `Settings` updates authoritative Rust state and re-projects immediately via `sync_window_projection` so switching pages and returning **always** retains the exact selected value.

#### 2.2. Modal Vertical Layout Stretching & Bottom Clipping
- **Defect:** Unconstrained `Rectangle` modals without bounded height / `alignment: start` caused Slint `VerticalLayout` to stretch huge blank gaps between form labels and inputs, pushing footer buttons off-screen below the Windows taskbar.
- **Required Fix:**
  - Any modal dialog (`AddProjectDialog`, `SessionPickerDialog`, `ExpandedEditorDialog`) must compute an explicit bounded card height (`height: Math.min(preferred_or_fixed_px, root.height - 56px)`), wrap body content in `VerticalLayout { alignment: start; ... }` (with `ScrollView` if needed), and keep footer actions visible inside the viewport even at `900x580` minimum window size.
  - **Remove the manual `+ New Task` ticket form (`NewTaskDialog`) from the primary UX** per `X.11` (`UIF-R001`, `UIF-P02`) and `X.12` (`UIL-R004`). Workflows are created by chatting with Codex in `Interaction` (`"Workflow created by chat with Codex"` — `02 - workflows.png`). When no workflow/task exists yet on `Workflows`, the empty state card CTA button (`"Chat with Codex to Plan Workflow ->"`) navigates directly to `Interaction` with `Slot 1 · Codex` selected! (Keep Rust `RuntimeManager::create_orchestrated_task` intact in backend for programmatic/plan-driven creation in Batch B and existing unit tests).

---

### 3. Real Persistent Project Registry (`X.7`) — Replace Hardcoded `DEMO_PROJECTS`

1. **SQLite Schema `v6` (`registered_projects` + `app_settings`):**
   - Bump `CURRENT_SCHEMA_VERSION` from `5` to `6` non-destructively in `v2/src/storage/mod.rs`.
   - Create table `registered_projects`:
     - `project_id TEXT PRIMARY KEY`
     - `name TEXT NOT NULL`
     - `workspace_path TEXT NOT NULL UNIQUE`
     - `is_selected INTEGER NOT NULL DEFAULT 0`
     - `created_at TEXT NOT NULL`
     - `updated_at TEXT NOT NULL`
   - **Initial Seeding (Real Paths Only — NO fake `D:\Bridge\Workspaces\AI-Trader`!):**
     - When `registered_projects` is empty on first migration/open, seed **only real existing local directories** on this machine:
       1. `VidiSub` -> `C:\Users\ADMIN\Videos\window-app\auto-vidisub` (if directory exists, mark `is_selected = 1`)
       2. `Bridge V2` -> `C:\Users\ADMIN\Videos\window-app\auto-vidisub\.future\codex-agy-bridge` (if directory exists)
     - Never seed non-existent `D:\Bridge\Workspaces\AI-Trader`.
   - **Add / Remove Project Support (`X.7`):**
     - Provide a clean, compact centered **`AddProjectDialog`** (`v2/ui/components/add_project_dialog.slint`, strictly height-bounded `height: 310px` with `alignment: start` — zero vertical stretching!) triggered from Sidebar `+` / `+ Add Project...` or `Settings -> Workspace -> + Register Project...`:
       - Fields: `Project Name` (optional — auto-derived from folder basename if left blank) and `Folder Path` (`LineEdit` + optional `"Browse..."` button invoking a lightweight background `powershell -NoProfile -Sta` `FolderBrowserDialog` helper **only when clicked**, without blocking the Slint UI thread, plus direct paste/type path support!).
       - Deterministic validation (`X.7`): verify path exists, is a directory, canonicalizes cleanly, and is not already registered; inspect read-only whether `.git` exists to show workspace status (`Available` / `Git Repo` / `Local Folder`).
     - Persist `selected_project_id` in SQLite so restarting Bridge V2 restores the user's selected project.
     - Enforce `X.7 §16` (`UIL-AD06`, `UIF-R012`): changing `Selected Project` in UI updates UI views (`Interaction`, `Workflows`, `Artifacts`, `Settings`) without mutating `workspace_path` of any in-flight `RuntimeOperation`.

---

### 4. Durable Application Settings (`X.14`) — Zero Fake/Transient Controls

1. **SQLite `app_settings` Table (`key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at TEXT NOT NULL`):**
   - Persist and load all user-configurable settings across page switches and app restarts:
     - `language` (`"en"` | `"vi"`)
     - `startup_behavior` (`"restore"` | `"interaction"` | `"workflows"`) and `last_active_page`
     - `auto_save_layout` (`"true"` | `"false"`) + persisted `inspector_collapsed`
     - `notifications_enabled` (`"true"` | `"false"`)
     - `default_workspace_path` (string)
     - `keep_logs_days` (`"7d"` | `"30d"` | `"90d"`)
     - `workflow_layout_style` (`"horizontal"` | `"compact"`)
     - `auto_sequence_highlight` (`"true"` | `"false"`)
     - `notify_on_handoff` (`"true"` | `"false"`)
     - `confirm_external_commands` (`"true"` | `"false"`)
     - `confirm_dependency_changes` (`"true"` | `"false"`)
     - `vcp_local_commit_enabled` (`"true"` | `"false"` — default `"false"` until user enables VCP boundary commits)
     - `diagnostics_level` (`"minimal"` | `"standard"` | `"verbose"`)
   - Note: `Default Execution Mode` continues to sync 2-way with `orchestration_control.execution_mode` (`ReviewOnly`, `ManualTaskExecution`, `SelectedTaskExecution`, `BoundedAutonomousExecution`) so changing it in `Settings -> Execution` or `Workflows` updates SQLite immediately and stays 100% identical across both pages!
   - Support both immediate persistence on dropdown/switch change **and** explicit `Reset to Default` / `Save Changes` buttons on `Settings` (matching `05-settings-general.png`..`09-settings-execution.png`) with clear confirmation feedback.

---

### 5. Original UI Alignment (`01..13` Reference Fidelity in Light Theme)

Inspect and align every shell region and page to the approved original designs (`docs/v2/design/ui/01 - interaction.png` .. `13-interaction-dashboard.png`, all rendered in **Light Theme**):

1. **`AppHeader` (`01 - interaction.png`, `02 - workflows.png`, `05-settings-general.png`, `X.12 §8.1`):**
   - Left: `Bridge V2` logo & title → `Project: <Name> ▾` (`SelectDropdown` synced 2-way with Sidebar `Projects`) → Breadcrumb / Active Workflow selector (`Workflow / <Active Workflow or Page Context>`).
   - Right: Workflow/Orchestration status pill (`● RUNNING` / `● PAUSED` / `● READY`) + **Global `Pause` (or `Resume` when paused) and `Cancel` buttons** directly in the top header bar (enabled appropriately by live orchestration state) + Inspector collapse toggle + standard Windows `Minimize / Maximize / Close` controls.

2. **`NavSidebar` (`01 - interaction.png`, `02 - workflows.png`, `05-settings-general.png`, `X.12 §8.2`):**
   - Top primary nav: `Interaction`, `Workflows`, `Agents` (with pending-approval badge when `> 0`), `Artifacts`.
   - Middle **`Projects` section** (restored from original design `01..10`!): header `Projects` with `+` add-project button, listing actual SQLite-registered projects with folder icon and active blue highlight; clicking a project selects it globally (synced 2-way with `AppHeader` `Project ▾`).
   - Bottom: `Settings` nav item (aligned cleanly at bottom of sidebar, just like `01..10`!).

3. **`StatusBar` (`01 - interaction.png`, `02 - workflows.png`, `05-settings-general.png`, `X.12 §8.6`):**
   - Left: `● Codex: <Connected / Quota Exhausted / Disconnected>` | `● AGY: <Connected / N Slots / Disconnected>` | `● Workspace: <Available / Locked by Slot>`.
   - Right: `Active Operations: <count>` | `✓ Recovery: <Clear / Reconciliation Required>` | compact Diagnostics (`Auxiliary Panel`) toggle icon/button.

4. **Page 0 — `Interaction` (`01 - interaction.png` + `13-interaction-dashboard.png`):**
   - Preserve all accepted `13-interaction-dashboard.png` conversation capabilities (top context bar with `Target/Slot ▾`, `Project ▾`, `Workflow ▾`, `Session` pill; full-height scrollable Markdown message viewport with `Load Older Messages` & `Jump to Latest`; bottom auto-growing multiline composer + `ExpandedEditorDialog`).
   - Right `InspectorPanel` on `Interaction` (matching `01 - interaction.png`, collapsible):
     1. **Workflow Progress** (active workflow/task title, status pill, `X / Y steps` progress bar).
     2. **Agents (5 Slots)** (compact 5-slot cards showing live online/working/idle status + `Write Ownership: Held` badge on the active writer!).
     3. **Shared Budgets** (`5 / 5 / 3 / 3 / 2` progress rows).
     4. **Pending Actions** (count badge + actionable pending approval cards with quick `Approve` / `Review` action right from `Interaction`!).

5. **Page 1 — `Workflows` (`02 - workflows.png`):**
   - Clean Workflow Header strip matching `02 - workflows.png`: workflow icon + Active Workflow/Task selector (`WF-...`) + subtitle `"Workflow created by chat with Codex"` + status pill + progress bar (`X / Y steps`) + `Mode ▾` dropdown (`Read & Plan Only`, `Step-by-Step (Manual)`, `Auto: Current Task`, `Auto: All Queued Tasks`) + `Run Step` / `Start` button when an active workflow/task exists.
   - Contextual governance/recovery banner appears cleanly when waiting on write approval, slot connection, unknown reconciliation, or acceptance.
   - Read-only dot-grid Canvas with floating top-left toolbar (`Pointer`, `Hand`, `Fit`, `- 100% +`) and clean rounded step nodes with corner status badges (`✓` green, spinner/blue active, amber lock, gray pending).
   - Honest empty state when the selected project has no workflow yet, with primary button `"Chat with Codex to Plan Workflow ->"` (switches to `Interaction` targeting `Codex`).
   - Right `InspectorPanel` on `Workflows` (matching `02 - workflows.png`):
     - When **no node is selected** (`selected_node_index < 0`): show the clean centered `"Select a node — Click on a node in the workflow to view its details, progress, and execution logs"` prompt from `02 - workflows.png` (plus compact Shared Budgets summary below).
     - When **a node is selected**: show full step details (`Assigned Agent`, `Target Files`, `Readiness`, `Evidence / Logs`, `Task Acceptance` 2-step checklist, and `Shared Budgets`).

6. **Page 2 — `Agents` (`12-agents-configuration.png` & `11-agents-session-picker.png`):**
   - Preserve the accepted `12-agents-configuration.png` Light-Theme master-detail layout:
     - Top info banner: `"Agent management only — conversations are handled exclusively in the Interaction page. [Interaction page ->]"`.
     - Left column: `Agent Slots (5)` cards + bottom `"Need to chat? -> Go to Interaction"` card.
     - Right column: Slot header + sub-tabs (`Configuration` | `Permissions & Governance`) with working `SelectDropdown`s (`Provider`, `Model`, `Reasoning Effort`, `Assigned Project`), `Session Binding` card (`Change Session...`, `+ New Session...`, `Connect/Reconnect`, `Disconnect`), `Slot Information` 3-column summary footer (`Slot ID`, `Provider`, `Session Age`), and clean Permissions/Ownership tab.

7. **Page 3 — `Artifacts` (`04-artifacts.png` & `X.12 §11`):**
   - Top toolbar matching `04-artifacts.png`: Filter dropdowns (`Task ▾`, `Type ▾`) + Breadcrumb/Location bar + Search input + **Grid / List view toggle** (both Grid cards like `04-artifacts.png` and compact List rows!).
   - Clicking an artifact displays its metadata (`Author`, `Task`, `Validity`, `Location`), actions (`Open in Interaction`, `Copy Content`), and scrollable preview in the **Right Inspector pane** (matching `04-artifacts.png`!), keeping the layout 100% consistent with the shell.

8. **Page 4 — `Settings` (`05-settings-general.png` .. `10-settings-security.png` in **consistent Light Theme**):**
   - **Exact 9-category order from `05..10`:**
     `0: General`, `1: Connections`, `2: Agents`, `3: Workflow`, `4: Artifacts`, `5: Workspace`, `6: Execution`, `7: Security`, `8: Advanced`.
   - **3-Column Original Layout (`05-settings-general.png`):**
     1. Left category rail (`General` .. `Advanced`).
     2. Center scrollable settings cards (`padding-bottom: 36px` so nothing is ever clipped!) + bottom action bar (`Reset to Default` and `Save Changes`). Only expose truthful, architecture-compliant settings (e.g. Sequential Execution / Single-Writer enforced, VCP local commit toggle, real `Workspace` registered projects list + `+ Register Project...` button, `Execution` Run Mode synced 2-way with `Workflows`).
     3. Right **`Current Configuration` / Context Summary Panel** (matching `05..10` in Light Theme!): category description + live effective configuration summary (`Theme: Light`, `Language`, `Startup`, `Default Project`, `Run Mode`, `Codex / AGY Status`, `Security Status: Protected`, `Budgets: 5/5/3/3/2`).

---

### 6. Verification & Visual Smoke Check Requirements

1. **Automated Unit & Integration Tests (`cargo test` + `cargo build --release`):**
   - Must compile with **zero warnings** (`0` compiler warnings).
   - Add unit/integration tests verifying:
     - Non-destructive SQLite migration `v5 -> v6` (`registered_projects` + `app_settings` preserving all existing tables).
     - Real project registration, selection persistence across reopen, rejection of non-existent paths, and zero `D:\Bridge\Workspaces\AI-Trader` seeding.
     - `app_settings` persistence, `Reset to Default`, and 2-way `ExecutionMode` sync between `Settings` and `Workflows`.
     - Exact 9-category order matching `05..10` (`General, Connections, Agents, Workflow, Artifacts, Workspace, Execution, Security, Advanced`).
2. **Authorized Live UI Visual Smoke Check (Explicitly Permitted by Product Authority for UI Tasks):**
   - Launch `v2/target/release/bridge-v2.exe` briefly, verify the window renders cleanly without clipping/stretching across pages/modals, and terminate the process cleanly afterwards (do **not** leave stray `bridge-v2.exe` processes running, and verify `%LOCALAPPDATA%\BridgeV2\state\bridge-v2.sqlite` + `50/50` operational rule files remain intact).
3. **Deliverable Report:**
   - Write concise implementation & test evidence to `docs/v2/verification/batch-a-original-ui-alignment/IMPLEMENTATION_REPORT.md` and report back to Carbon.
