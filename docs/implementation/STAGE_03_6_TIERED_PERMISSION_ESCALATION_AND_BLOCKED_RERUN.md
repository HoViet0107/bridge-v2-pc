# BRIDGE V2 — STAGE 3.6 IMPLEMENTATION SPECIFICATION
## 3-Tier Autonomous Permission Escalation (`Bridge DA0 -> Codex DA2 -> User DA3`), Live ACP Mediation & Smart Post-Block Auto-Rerun

**Status:** Authorized by Product Authority (`2026-12-13`)
**Authoritative Research Baseline:**
- `docs/v2/research/07-decision-escalation.md` (`DA0–DA4` Authority Hierarchy, `DEC-140`)
- `docs/v2/research/08-autonomous-execution.md` (`APM01–04`, `OPT17`, Bounded Agent Autonomy)
- `docs/v2/research/more-sources/08.08-autonomous-permission-operation-handling.md` (`APO-R01–R60`, `OPT17` Read-Only Git Fast-Path, `PDR01–08` Permission Decision Reuse, `BSD01–12` Bounded Shell Discipline, `WAITING_PERMISSION` in-place pause without releasing `ExclusiveWriter`, zero `Implementation Revision` budget consumption)
- `docs/v2/research/more-sources/07.11-supervisor-decision-coordination.md` (`SDC-R24–33`, `SDC-R45–50`, `SDO17` `NO_CHANGE_ALREADY_SATISFIED` acceptance, schema-validated Codex `DA2` arbitration)
- `docs/v2/research/10-sources/X.4/10.04-native-runtime-integration-architecture.md` (`ACP` `session/request_permission` live callback mediation, never `allow_always`)
- `docs/v2/research/10-sources/X.20/10.20-selective-v1-native-integration-reuse-strategy.md` (`RG03/RC03` V1 tool permission classification & structured Codex escalation knowledge reuse)

**Approved Visual & Workflow Design References:**
- `21_workflow_tiered_permission_architecture_1797162159014.jpg`
- `22_workflows_ui_codex_permission_mediation_live_1797162122624.jpg`
- `23_workflows_ui_blocked_resolution_and_auto_rerun_1797162137144.jpg`

---

## 1. Root Causes Diagnosed & Addressed

1. **AGY ACP `1.5.30` `Step_Generic` Tool Classification & `optionId` Mismatch (`v2/src/adapters/agy.rs`):**
   - In AGY ACP (`gemini_coder_go_proto.Step_Generic`), `session/request_permission` frequently emits `toolCall.kind = "other"`, empty `toolCall.name`, and puts the tool identifier directly in `toolCall.title` (e.g. `"edit_file"`, `"write_file"`, `"replace_file_content"`, `"multi_replace_file_content"`, `"create_file"`, `"run_command"`). Previously, `classify_acp_tool_call` only checked `title_low.starts_with("edit ")` (with a trailing space), causing `"edit_file"` to fall through to `ProhibitedOrShell` and get rejected!
   - Furthermore, replying `{ "outcome": { "outcome": "cancelled" } }` when declining a single tool call triggers `CancelCascadeInvocation` inside AGY ACP `1.5.30`. Selecting the single-use `reject_once` option (`{ "outcome": { "outcome": "selected", "optionId": <reject_once_id> } }`) declines only that tool call cleanly while keeping the turn alive so the agent can adapt or report cleanly!
   - `find_allow_once_option_id` also needed fallback matching when `kind` is omitted or camelCase (`allowOnce`), matching `"allow_once" | "allow-once" | "allow" | "accept"` while **strictly excluding** any `always` option (`allow_always`, `allowAlways`, `*always*`).
2. **Missing Tier 1 `OPT17` Read-Only Git / Workspace Inspection Fast-Path (`VIII.8 L18`):**
   - Harmless read-only verification commands inside `workspace_path` (`git status`, `git status --short`, `git diff`, `git diff --check`, `git diff --stat`, `git log -n ...`, `git show ...`) were unconditionally blocked as `ProhibitedOrShell`.
3. **Missing Tier 2 Live In-Turn `Codex (DA2)` Permission Review (`VIII.8 APO-R15`, `APO-R49–54`, `VII.11 SDC-R47–48`):**
   - When an orchestrated AGY step needs a bounded technical command (e.g., `python ...`, `cargo check`, `cargo test`, `node ...`) or auxiliary in-workspace file write not covered by Tier 1 static rules, Bridge previously declined immediately instead of pausing `session/request_permission` in-place (`WAITING_PERMISSION`) and asking connected **`Slot 1 · Codex` (`DA2`)** to evaluate and grant a scoped task/once permission!
4. **Post-Block Deadlock on Already-Blocked Steps & `Zero-Change Gate` (`OP-AFBFB8-02` / `VII.11 SDO17`):**
   - When an implementation step is already in `OperationState::Blocked` / `Failed` (either from a prior blocked tool call or because the target file on disk already satisfies 100% of requirements so `0` bytes changed on disk), clicking plain `Retry` simply re-hits the same block unless **`Codex (DA2)`** or **`Product Authority (DA3)`** can:
     1. Evaluate the blocked step report + grant scoped write/command permission + **auto-rerun the step** (auto-continuing to `Carbon` -> `Codex` on `PASS`), OR
     2. Confirm **`NO_CHANGE_ALREADY_SATISFIED`** (`SDO17`: target files verified to exist on disk inside `workspace_path` and satisfy the objective), bind their SHA-256 candidate digest, mark Step 2 `Completed`, and **auto-advance straight to Step 3 (`Carbon · IndependentVerification`)**!

---

## 2. Architecture & Component Changes

### 2.1. Tier 1 (`Bridge DA0` · `0` Tokens) Hardening in `v2/src/adapters/agy.rs`

1. **Robust Single-Use `allow_once` & `reject_once` Option Selection (`X.4 §8`):**
   - Update `find_allow_once_option_id(params: &Value) -> Option<String>`:
     - Inspect `params.options` array.
     - Reject any option where `kind` or `optionId`/`id` (case-insensitive) contains `"always"`.
     - Prefer exact `kind` in `["allow_once", "allowOnce", "allow-once"]`.
     - Fallback to `optionId`/`id` (lowercased) in `["allow_once", "allow-once", "allowonce", "allow", "accept", "approve_once"]`.
   - Add `find_reject_once_option_id(params: &Value) -> Option<String>`:
     - Reject any option where `kind` or `optionId`/`id` (case-insensitive) contains `"always"`.
     - Prefer `kind` in `["reject_once", "rejectOnce", "reject-once", "deny_once"]` or `optionId`/`id` in `["reject_once", "reject-once", "rejectonce", "reject", "deny", "decline"]`.
   - Add helper `build_acp_decline_response(reject_option_id: Option<&str>) -> Value`:
     - If `Some(opt_id)` is available, return `json!({ "outcome": { "outcome": "selected", "optionId": opt_id } })` (declines single tool call without triggering `CancelCascadeInvocation`!).
     - Otherwise fallback to `json!({ "outcome": { "outcome": "cancelled" } })`.

2. **Accurate `Step_Generic` Tool & Path Extraction:**
   - Update `classify_acp_tool_call(params: &Value) -> AcpClassifiedToolCall`:
     - Extract `tool_call = params.get("toolCall").unwrap_or(params)`.
     - Normalize `tool_token` from `name` (if non-empty) OR leading identifier token of `title` (splitting on whitespace, `:`, `(`, `` ` ``).
     - Recognize **Write / Edit File** when:
       - `kind` is `"edit" | "write" | "create"` (and NOT `"delete" | "move"`), OR
       - `tool_token` (or `name`) matches `"write_file" | "edit_file" | "create_file" | "replace_file_content" | "multi_replace_file_content" | "apply_patch" | "patch_file" | "insert_edit" | "str_replace_editor"`, OR
       - `title_low` starts with `"write "` / `"edit "` / `"create "` / `"patch "` / `"update "` / `"modify "`, OR
       - `kind == "other"` and `rawInput`/`input`/`args` contains edit payload keys (`"Replacement"`, `"ReplacementContent"`, `"ReplacementChunks"`, `"Edits"`, `"CodeContent"`, `"Patch"`) alongside a target file key (`"TargetFile"`, `"Path"`, `"path"`, `"file_path"`).
     - Recognize **Read / Search** when:
       - `kind` is `"read" | "search" | "think"`, OR
       - `tool_token` matches `"read_file" | "view_file" | "view_file_outline" | "view_code_item" | "grep_search" | "find_by_name" | "list_dir" | "glob" | "search_files" | "read_notebook"`.
     - Recognize **Shell / Command Execution** (`ExecuteCommand { command_line, cwd }`) instead of lumping all shell calls into untyped `ProhibitedOrShell`:
       - When `kind == "execute"` OR `tool_token` matches `"run_command" | "execute_command" | "bash" | "powershell" | "cmd" | "shell" | "terminal"` OR `rawInput` contains `"CommandLine" | "command" | "cmd"`:
       - Extract `command_line` from `rawInput` / `input` / `args` (`CommandLine`, `commandLine`, `command`, `cmd`, or string `rawInput`) and optional `cwd` (`Cwd`, `cwd`, `WorkingDirectory`, `workingDirectory`, `DirectoryPath`).
     - Recognize **Destructive / Delete / Move / Fetch** explicitly so destructive deletes/outside fetches can be classified deterministically.
   - Harden `push_unique_clean_path` & `extract_acp_tool_target_paths`:
     - Handle `file:///C:/...`, `file://localhost/C:/...`, leading `/C:/...` (`/[A-Za-z]:/...`), and percent-encoded `%20` (and standard UTF-8 `%XX` hex sequences) in file URIs!
     - Extract path fields across `"path" | "Path" | "file_path" | "filePath" | "filepath" | "target_file" | "targetFile" | "TargetFile" | "AbsolutePath" | "absolutePath" | "DirectoryPath" | "directoryPath" | "SearchDirectory" | "searchDirectory" | "SearchPath" | "uri" | "url"`.

3. **Hard `DA4` Prohibited Boundary Check (`check_hard_da4_prohibition` — Non-Overridable by Codex!):**
   - Immediately classify as **`HardDenyDa4`** (never escalated to Codex!) if ANY of the following holds:
     1. **Sensitive / Protected Paths (`DA4`):** Any extracted path or command argument touches `.env`, `.env.*` (except `.env.example`/`.env.sample`/`.env.template`), `*.pem`, `*.key`, `*.pfx`, `*.p12`, `*credentials*`, `*secret*`, `auth.json`, `session.enc`, `_kenh.json`, `*.token`, `*.sbs`, or `.git/` internal files (`.git/config`, `.git/hooks`, `.git/index`, etc.).
     2. **Workspace Escape (`GOV-G04`):** Any extracted path or `cwd` fails `paths_within_workspace(&policy.workspace_path, ...)` (including `..` parent traversal and NTFS junction/symlink escape).
     3. **Prohibited Git / Destructive Shell Operations (`GOV-G06`, `DA4`):**
        - Git write/history/remote subcommands: `git push`, `git pull`, `git fetch`, `git commit`, `git add`, `git stage`, `git reset`, `git clean`, `git checkout`, `git switch`, `git restore`, `git rebase`, `git merge`, `git cherry-pick`, `git stash`, `git tag`, `git branch -d/-D/-m/-M`, `git remote`.
        - Destructive OS/shell commands: `rm -rf`, `Remove-Item -Recurse`, `del /s`, `rmdir /s`, `rd /s`, `format `, `diskpart`, `reg delete`, `Stop-Process`, `taskkill`, `shutdown`, `Restart-Computer`, network upload/exfiltration (`Invoke-WebRequest -Method Post`, `curl -X POST`, ` curl -d `, `scp `, `ssh `).

4. **Deterministic `OPT17` Read-Only Git / Workspace Inspection Fast-Path (`is_safe_opt17_readonly_command`):**
   - Returns `true` (`0` tokens, instant `allow_once`) ONLY when:
     - `policy.workspace_path` is non-empty, and optional `cwd` (if present) is inside `policy.workspace_path`.
     - `command_line` is non-empty, single-line (no `\n` or `\r`), and contains **ZERO** shell chaining, redirection, pipe, or subshell operators: `;`, `&&`, `||`, `|`, `>`, `<`, `` ` ``, `$(`, `%`, `&`.
     - Tokenized argv matches read-only `git` inspection only:
       - `git status` (with safe read-only flags only, e.g. `--short`, `-s`, `--porcelain`, `--branch`, `-b`, `-u`, `--untracked-files=...`, `--`, and optional in-workspace relative paths)
       - `git diff` (with safe read-only flags only, e.g. `--check`, `--stat`, `--numstat`, `--name-only`, `--name-status`, `--cached`, `--staged`, `-U...`, `HEAD`, `--`, and optional in-workspace paths; **reject** `--output` or `--ext-diff`)
       - `git log` (with safe read-only flags `-n`, `--max-count=...`, `--oneline`, `--stat`, `-p`, `--grep=...`, `--`, etc.; **reject** `--output`)
       - `git show` (read-only commit/object display; **reject** `--output`)
       - `git rev-parse` (`--short`, `HEAD`, `--show-toplevel`, `--abbrev-ref`, `--verify`).

5. **Dynamic Task-Scoped Grants on `NativeTurnPermissionPolicy` (`PDR01–08` Permission Decision Reuse):**
   - Extend `NativeTurnPermissionPolicy`:
     - `pub task_id: String`
     - `pub operation_id: String`
     - `pub allow_codex_da2_escalation: bool` (`true` ONLY for orchestrated turns when `Slot 1 · Codex` mediation is permitted; `false` for Direct Manual Chat and Sidecar Translator!)
     - `pub extra_approved_write_paths: Vec<String>` (in-workspace paths granted for this `task_id` by `Codex DA2` or `User DA3`)
     - `pub approved_command_patterns: Vec<ApprovedCommandGrant>` (exact normalized command fingerprint + SHA-256 hashes of referenced workspace scripts, valid only while script SHA-256 is unchanged per `BSD07` / `PDR05`!).
   - Wrap dynamic grants inside `Arc<Mutex<DynamicTurnGrants>>` on `NativeTurnPermissionPolicy` so when Tier 2 `Codex (DA2)` approves a grant mid-turn (`scope: "task"` or `"once"`), subsequent tool calls in the **same turn** reuse that grant at `0` tokens (`Tier 1`) without calling Codex a second time!

---

### 2.2. Tier 2 (`Codex DA2`) Live In-Turn Permission Mediation (`v2/src/adapters/agy.rs` & `v2/src/runtime/mod.rs`)

1. **Evaluator Outcome Enum (`AcpTier1PermissionDecision`):**
   - `AllowOnce { option_id: String, summary: String }`
   - `Decline { reject_option_id: Option<String>, summary: String }` (used for `HardDenyDa4`, non-escalatable manual chat, or missing `allow_once` option)
   - `EscalateToCodexDa2 { allow_option_id: String, reject_option_id: Option<String>, candidate: LivePermissionEscalationCandidate }`

2. **`LivePermissionEscalationCandidate` & Async Mediation Channel:**
   - Fields:
     - `request_id: String` (`perm-<8char>`)
     - `method: String`
     - `tool_label: String`
     - `action_class: String` (`"execute_command"` | `"write_auxiliary_workspace_path"`)
     - `command_line: String`
     - `cwd: String`
     - `extracted_paths: Vec<String>`
     - `referenced_file_sha256: BTreeMap<String, String>` (for any existing workspace files/scripts referenced by `extracted_paths` or command tokens inside `workspace_path`)
     - `fingerprint: String` (SHA-256 over `action_class + normalized_command + normalized_paths + referenced_file_sha256`)
   - Pass `escalation_tx: Option<mpsc::Sender<LivePermissionEscalationMsg>>` into `AgyConnection::send_message` (where `Direct Manual Chat` and `Sidecar Translator` pass `None`, and `spawn_live_orchestrated_turn` passes `Some(esc_tx)`).
   - Inside `AgyConnection::send_message` when `EscalateToCodexDa2` is returned and `escalation_tx` is `Some(tx)`:
     - Emit `TurnEvent::Status(if vi { "⏳ Codex (DA2) đang thẩm định quyền kỹ thuật..." } else { "⏳ Codex (DA2) evaluating technical permission..." })`.
     - Send `LivePermissionEscalationMsg { candidate, reply_tx }` and `tokio::select!` between `reply_rx` (with a bounded 75-second timeout) and `cancel_rx` (if user clicks `Pause`/`Cancel`, decline safely via `build_acp_decline_response(reject_option_id)` and exit cleanly without deadlock!).
     - If `reply_rx` returns `LiveEscalationResolution::AllowOnce { summary }`:
       - Emit `TurnEvent::Status(summary)` and reply `{ "outcome": { "outcome": "selected", "optionId": allow_option_id } }` to AGY ACP!
     - If `reply_rx` returns `LiveEscalationResolution::RejectOrEscalateUser { reason, park_for_user }`:
       - Emit `TurnEvent::ApprovalDeclinedSafely { method, detail: reason }` and reply `build_acp_decline_response(reject_option_id)` to AGY ACP (and if `park_for_user == true`, `OrchestrationRuntimeCtx` marks `pending_permission_escalation` on the task/operation so when the turn finishes, `finalize_orchestrated_operation` parks it cleanly in `OperationState::Blocked` with the 3-button resolution banner!).

3. **`OrchestrationRuntimeCtx::mediate_live_permission_with_codex` (`VII.11 SDC-R27–29`, `VIII.8 APO-R49–54`):**
   - **Pre-check (`0` tokens):**
     - Re-verify `check_hard_da4_prohibition` in Rust.
     - Check if `Slot 1 · Codex` is `Connected` and its `operation_state == SlotOperationState::Idle`, and acquire `try_lock()` on `handles.get(&SlotId::Codex)` (never queue behind an active user chat turn on Codex; if Codex is busy, disconnected, or quota-exhausted, immediately fall back to Tier 3 `ASK_USER` cleanly!).
   - **Operation & UI Live Status (`Image 22`):**
     - Temporarily set operation `waiting_reason = Some(WaitingReason::WaitingApproval)` (or live feedback `"⏳ Codex (DA2) đang thẩm định quyền kỹ thuật cho <Slot>..."`) while **retaining `ExclusiveWriter` ownership** on the paused AGY slot (`APO-R17`).
     - Do **NOT** touch or decrement `Implementation Revision (5)` or any shared budget (`VIII.8 L30`, `VII.11 L38`)!
   - **Compact Schema-Bound Prompt to `Slot 1 · Codex` (`PAM02` Minimal Decision Packet):**
     - Send a concise, deterministic read-only prompt to Codex containing:
       - `request_id`, `task_id`, `operation_id`, `acting_slot`, `workspace_path`, `approved_target_paths`, `task_objective`
       - `requested_action_class`, `tool_label`, `command_line`, `cwd`, `extracted_paths`, `referenced_file_sha256`, `fingerprint`
       - Strict `DA2` authority rules: may approve (`"approve_scoped"`) ONLY bounded technical read/build/test/verification commands or directly required in-workspace technical file writes for this task; MUST `"reject"` unsafe/unrelated actions; MUST return `"ask_user"` if scope expands beyond task objective, installs external packages (`DP2+`), modifies protected/verified scope outside task, or has material risk.
       - Required single fenced `json` block response:
         ```json
         {
           "bridge_permission_verdict_v1": true,
           "request_id": "<exact request_id>",
           "task_id": "<exact task_id>",
           "decision": "approve_scoped | reject | ask_user",
           "scope": "once | task",
           "reason_vi": "<1-2 câu giải thích ngắn gọn bằng Tiếng Việt>"
         }
         ```
   - **Deterministic Rust Post-Validation (`SDC-R27–29`):**
     - Parse JSON block, verify `bridge_permission_verdict_v1 == true`, `request_id == candidate.request_id`, `task_id == expected_task_id`, `scope` in `["once", "task"]`, and re-verify `check_hard_da4_prohibition` + live SHA-256 match on `referenced_file_sha256` (`BSD07` — if any referenced script changed on disk during review, fail closed!).
     - Record audit trail in `governance_approvals` + `governance_decisions` (`ApprovalActor::CodexBoundedMediation`) and post a compact audit card in `Codex` / `Kênh Chung` (`"[DA2 Permission Review · <task_id>] ..."`).
     - If `"approve_scoped"`:
       - Insert into `DynamicTurnGrants` (and runtime task permission cache keyed by `task_id`) so this tool call (and matching calls in this task if `scope == "task"`) succeeds immediately!
     - If `"ask_user"`:
       - Create a `Pending` `ApprovalRecord` in `governance_approvals` with Codex's `reason_vi` and store `BlockedEscalationContext` on the task so `Workflows` & `Inspector` display the exact blocked request + Codex's note + 1-click buttons!

---

### 2.3. Flow B — Smart Post-Block Resolution & Auto-Rerun for Already-`Blocked`/`Failed` Steps (`Image 23` & `OP-AFBFB8-02`)

1. **Fix `session_generation` Interaction on `+ Tạo phiên mới` for Dedicated Executor Slots (`v2/src/governance/mod.rs` & `v2/src/runtime/mod.rs`):**
   - Confirm `find_matching_approval` only enforces strict `session_generation` invalidation on `SlotId::Flexible` (`DEC-016` role-switching isolation), AND when `create_new_session_for_slot` or `approve_or_grant_active_task_write` runs for an active task's `executor_slot`, ensure an active `Task`-scoped `write_workspace_source` approval is always valid for that slot's current `session_generation`!

2. **Record `last_blocked_tool_requests` per Operation:**
   - Whenever an orchestrated turn hits `ApprovalDeclinedSafely` (or `NeedsCodexReviewDa2 -> Reject/AskUser`) or finishes in `OperationState::Blocked` (including the `Zero-Change Gate`), capture the structured blocked summary (`tool_label`, `command_line`, `extracted_paths`, `reason`) in memory (and inside `blocker_reason` / runtime map keyed by `operation_id`) so post-block resolution knows **what** was blocked!

3. **Three Smart Post-Block Resolution Actions on `RuntimeManager` (`v2/src/runtime/mod.rs`):**
   - **Action 1 — `resolve_blocked_step_via_codex_and_rerun(workspace: &str) -> Result<String, String>` (`🤖 Nhờ Codex Đánh giá & Cấp quyền + Chạy lại`):**
     - Locates the active task's recoverable halted head operation (`Blocked` or `Failed` where predecessors are `Completed`, e.g., `OP-AFBFB8-02`).
     - Inspects `task.target_paths` on disk inside `task.workspace_path` (checking existence, line count, byte size, SHA-256 digest, and bounded preview up to `4 KB`), plus the halted step's `blocker_reason`, `evidence_summary`, and last assistant message body on `op.slot_id` (such as Neon's full report on `OP-AFBFB8-02`!).
     - Dispatches a compact read-only **Post-Block Arbitration** request to connected **`Slot 1 · Codex` (`DA2`)** (zero `Implementation Revision` budget burn!), allowing Codex to return one of three schema-validated JSON decisions:
       1. **`"approve_and_rerun"`** (`extra_write_paths: [...]`, `allow_commands: [...]`, `reason_vi`):
          - Rust validates every path/command against `check_hard_da4_prohibition` + `paths_within_workspace`.
          - Persists `Task`-scoped `write_workspace_source` approval (`ApprovalActor::CodexBoundedMediation` if not already granted by `DA3`) + registers `DynamicTurnGrants` (`extra_approved_write_paths` & `approved_command_patterns`) for `task.task_id`.
          - Calls `retry_and_dispatch_recoverable_operation(Some(&op.operation_id), workspace)` so the blocked step **immediately re-runs**, and when it completes (`PASS`), `APM03`/`APM04` auto-continues straight to **`Carbon` (`IndependentVerification`) -> `Codex` (`TechnicalReview`)**!
       2. **`"no_change_already_satisfied"`** (`VII.11 SDO17` — valid ONLY when `op.kind` is `ImplementChange | ReviseImplementation` AND Rust independently verifies that **every** path in `task.target_paths` exists on disk inside `task.workspace_path` and is non-empty!):
          - Rust computes `compute_target_files_digest_manifest(&task.workspace_path, &task.target_paths)` to bind the exact on-disk SHA-256 candidate fingerprint!
          - Marks `op` as `OperationState::Completed` (`stop_confirmed = true`, `blocker_reason.clear()`, `evidence_summary = format!("[DA2 SDO17 · Giữ tệp hiện có đã đạt yêu cầu] {}", reason_vi)`), updates `task.state = TaskState::WaitingVerification`, records a `governance_decisions` audit entry + `Implementation` artifact record, and if `execution_mode.auto_continues_after_operation()` (`APM03`/`APM04`) or `Step-by-Step`, automatically dispatches/unlocks **Step 3 (`Carbon · IndependentVerification`)**!
       3. **`"ask_user"` / `"reject"`** (`reason_vi`):
          - Updates `op.blocker_reason` and `ctrl.last_feedback` with Codex's clear Vietnamese analysis so the Product Authority (`DA3`) can decide with 1 click.
   - **Action 2 — `user_grant_scope_and_rerun_blocked_step(workspace: &str) -> Result<String, String>` (`✓ Tôi Cấp quyền & Chạy lại Bước` — `DA3` Direct Override):**
     - Product Authority (`DA3`) directly grants `Task`-scoped `write_workspace_source` approval (`ApprovalActor::ProductAuthorityUi`) for `task.executor_slot` on `task.target_paths` + any recorded blocked in-workspace non-`DA4` paths/commands from the halted attempt (still enforcing hard `DA4` secret/escape/git-push guards!), then immediately calls `retry_and_dispatch_recoverable_operation`!
   - **Action 3 — `accept_existing_target_files_and_proceed(workspace: &str) -> Result<String, String>` (`↷ Giữ tệp hiện có & Chuyển sang Kiểm chứng` — `DA3` `NO_CHANGE` Acceptance):**
     - Available when the halted head operation is `ImplementChange | ReviseImplementation` and **all** `task.target_paths` exist on disk inside `task.workspace_path` and are non-empty.
     - Computes `compute_target_files_digest_manifest`, marks the halted `ImplementChange` operation `Completed` with explicit `DA3 Product Authority` provenance (`"[DA3 · Giữ nguyên tệp hiện có trên đĩa & chuyển sang Kiểm chứng]"`), transitions `task.state = TaskState::WaitingVerification`, records the `Implementation` artifact + governance decision, and dispatches Step 3 (`Carbon · IndependentVerification`) when in `APM03`/`APM04` (or unlocks `▶ Chạy Bước` for Step 3 in `APM02` Step-by-Step mode)!

---

### 2.4. Native Light-Theme UI Wiring (`v2/ui/app.slint`, `v2/ui/pages/workflows.slint`, `v2/ui/components/inspector.slint`, `v2/src/main.rs`)

1. **`WorkflowsPage` Contextual Banner (`banner-kind == "blocked-permission"` and `"codex-mediating"` — `Image 22` & `Image 23`):**
   - When `Codex (DA2)` is actively mediating a live in-turn or post-block permission review (`codex_mediating_permission == true`), show an amber/blue status banner (`banner-kind = "codex-mediating"`):
     - `"⏳ Codex (DA2) đang thẩm định quyền kỹ thuật trong phạm vi dự án (không tốn ngân sách Sửa đổi 5/5)..."`
   - When the recoverable head operation is halted (`Blocked` or permission/zero-change `Failed`), set `banner-kind = "blocked-step"` (distinct from generic transport error) and expose clean action buttons on the banner:
     - **`🤖 Nhờ Codex Đánh giá & Chạy lại`** (`wf-resolve-via-codex` — primary blue/indigo action, enabled when `Slot 1 · Codex` is `Connected` and no turn is running)
     - **`✓ Cấp quyền & Chạy lại`** (`wf-user-grant-and-rerun` — amber/green `DA3` override)
     - **`↷ Giữ tệp hiện có -> Kiểm chứng`** (`wf-accept-existing-and-verify` — shown when `can_accept_existing_target_files == true`, e.g., `docs/agents/research-shotbuilder-gpu-export-trace.md` already exists on disk!)
2. **`InspectorPanel` (`Bảng thông tin` — Selected Halted Step Card, `Image 23`):**
   - When the selected step is the recoverable halted head step (`can-retry-selected-step == true`), show a clean, well-spaced **Khắc phục Bước bị chặn (`Blocked Step Resolution`)** action group right below the red blocker box:
     1. **`🤖 Nhờ Codex Đánh giá & Cấp quyền + Chạy lại`** (`resolve-selected-via-codex`)
     2. **`✓ Tôi Cấp quyền & Chạy lại Bước`** (`user-grant-and-rerun-selected`)
     3. **`↷ Giữ tệp hiện có & Chuyển sang Kiểm chứng`** (`accept-existing-and-verify-selected`, visible when `can-accept-existing-targets == true`)
     - Keep `↻ Chạy lại bước này` available for ordinary non-permission retries.

---

## 3. Mandatory Guardrails & Verification Checklist

- **Hard Guardrails (`DEC-144`, `DEC-149`):**
  - Do **NOT** modify `v2/Cargo.toml`, `v2/Cargo.lock`, V1 `crates/`, operational `AGENTS.md` / `.antigravity` files, or `%LOCALAPPDATA%\BridgeV2\state\bridge-v2.sqlite`.
  - Do **NOT** run mutating Git commands (`git add`, `git commit`, `git push`, `git reset`, `git checkout`).
  - Do **NOT** launch live GUI windows, take screenshots, or kill running `bridge-v2.exe` processes.
- **Required Automated Tests (`cargo test` — `0` warnings):**
  1. `stage36_agy_step_generic_edit_file_and_windows_uri_allow_once_and_reject_once`:
     - Verifies AGY ACP `Step_Generic` (`kind: "other"`, `name: ""`, `title: "edit_file"`, `file:///C:/...` with `%20` and `TargetFile`) on approved `target_paths` returns `AllowOnce`, and declining an unapproved tool selects `reject_once` instead of cascade-cancelling `"cancelled"`.
  2. `stage36_tier1_opt17_safe_readonly_git_commands_vs_da4_hard_deny`:
     - Verifies `git status --short`, `git diff --check`, `git log -n 5 --oneline` inside `workspace_path` get instant `AllowOnce` (`0` tokens), while `git status && git push`, `git commit -m x`, `git reset --hard`, `.env` edits, and `../outside.md` get `HardDenyDa4` (never escalated to Codex!).
  3. `stage36_tier2_live_codex_da2_permission_mediation_and_sha256_reuse`:
     - Simulates an orchestrated AGY turn emitting `EscalateToCodexDa2` for an in-workspace verification command (`python scripts/verify_trace.py`), exercises `Codex (DA2)` JSON validation (`approve_scoped` -> `AllowOnce` + dynamic task grant reuse on 2nd call + `0` `Implementation Revision` budget consumed; tampered script SHA-256 or `DA4` path rejected by Rust; `ask_user` parks operation in `Blocked`).
  4. `stage36_post_block_codex_and_user_resolution_rerun_and_sdo17_no_change_advance`:
     - Verifies both post-block paths on a `Blocked` Step 2 (`ImplementChange`, reproducing `OP-AFBFB8-02`):
       - Path A: `approve_and_rerun` / `user_grant_scope_and_rerun_blocked_step` grants scoped permission, re-dispatches Step 2 -> `Completed`, and unblocks Step 3 (`Carbon · IndependentVerification`).
       - Path B: `no_change_already_satisfied` / `accept_existing_target_files_and_proceed` verifies on-disk target file existence, records SHA-256 candidate digest, marks Step 2 `Completed`, transitions task to `WaitingVerification`, and makes Step 3 (`Carbon`) immediately dispatchable!
- **Portable Packaging:**
  - Run `cargo build --release` (`0` warnings) and `powershell -ExecutionPolicy Bypass -File scripts/build-portable-release.ps1` inside `v2/` to refresh `v2/dist/Bridge-V2-0.2.0-windows-x64/` and `.zip` + `SHA256SUMS.txt`.
