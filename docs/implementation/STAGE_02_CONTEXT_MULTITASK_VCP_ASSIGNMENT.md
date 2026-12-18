# BRIDGE V2 — STAGE 2 IMPLEMENTATION ASSIGNMENT
## Full/Delta Context Assembly, Blind-First Independent Review, Step Prompt Inspector, Multi-Task Plan DAG, Durable Artifacts & SHA-256-Bound VCP (`Phase 6–8 Completion` + Stage 1 Polish Points 1 & 2)

### 1. Context & Authoritative Reference

You are **Neon**, the implementation Agent for **Bridge V2**.
Read `docs/v2/implementation/V2_MASTER_ALIGNMENT_PLAN.md` **first** as the authoritative anchor, and consult only the indexed `docs/v2` source files in Section 5 (`03.05-task-decomposition.md`, `05.08-context-assembly-prompt-injection.md`, `06.08-independent-verification-cross-validation.md`, `06.09-verification-evidence-traceability.md`, `bridge-v2-verified-code-preservation-addendum.md`, `10.08-state-persistence-metadata-design.md`, `10.09-workflow-coordination-contracts.md`) as needed.

**UI Freeze & Guardrails:**
- Preserve the approved 5-page Light-Theme layout, modal sizing, `I18n.vi` bilingual localization (`Tiếng Việt` default, live-switchable to `English`), and all 84 passing automated tests.
- Zero modifications to `v2/Cargo.toml`, `v2/Cargo.lock`, V1 `crates/`, live Git state, or any of the 46 protected operational rule/skill files (`MISMATCHES=0`).

---

### 2. Stage 1 Carryover Fixes (Points 1 & 2 Approved by Product Authority under Option B)

1. **Fix Point 1 — Preserve `InteractionPage` Scroll Position Across Page Switches & Default Initial Load to Latest (`v2/ui/app.slint`, `v2/ui/pages/interaction.slint`):**
   - In `v2/ui/app.slint`: Currently `if root.active-page == 0: InteractionPage { ... }` destroys and recreates `InteractionPage` every time the user switches to `Workflows` / `Agents` / `Artifacts` / `Settings` and comes back, resetting `chat-sv.content-y` to `0px` (the oldest message at the top!).
   - Fix cleanly in `v2/ui/app.slint` by keeping `InteractionPage` alive inside the center workspace container with `visible: root.active-page == 0;` (stacked cleanly via `x: 0px; y: 0px; width: 100%; height: 100%;` alongside the conditional active page when `active-page != 0`), so switching away and returning to `Interaction` **preserves the user's exact scroll offset to the pixel**!
   - Also in `v2/ui/pages/interaction.slint`: When opening or switching to a conversation (`changed scroll-conversation-gen`), set `root.follow-latest = true; root.pending-follow-bottom = true;` (instead of forcing `chat-sv.content-y = 0px; root.follow-latest = false;`) so opening a conversation naturally lands at the **latest message at the bottom** like a normal chat app, while manual upward scrolling or `Load Older Messages` cleanly disengages `follow-latest` and preserves the scroll anchor!

2. **Fix Point 2 — Scope `find_scope_violated_approval` Correctly & Localize Governance Denial/Blocker Strings (`v2/src/governance/mod.rs`, `v2/src/main.rs`):**
   - **Root cause observed in user DB:** `apr-d8595a78` was a `Task`-scoped `write_workspace_source` approval for completed `TASK-BC0C55` on `Neon`. When the user clicked `Chỉ tạo Kế hoạch (Xem sơ đồ DAG)` for new `TASK-1E279E` (also assigned to `Neon`), `GovernanceEngine::find_scope_violated_approval` (`v2/src/governance/mod.rs:2938`) blindly matched **any** active approval on `target_slot_id == "neon"` regardless of `task_id` or `workspace_path`, turning a normal `ApprovalRequired` into a red `Denied ("Approval 'apr-d8595a78' does not authorize...")` and hiding the yellow `Approve Write Access` banner on `WorkflowsPage`!
   - **Required fix in `GovernanceEngine::find_scope_violated_approval`:**
     - Only treat an existing active approval as a *scope-violated candidate* for `req` when it actually targets the **same context** — specifically:
       - If `ap.scope == ApprovalScope::Task` or `!ap.task_id.trim().is_empty()`, it applies **only** when `!req.task_id.trim().is_empty() && ap.task_id == req.task_id`! An approval belonging to a *different* `task_id` (`TASK-BC0C55` vs `TASK-1E279E`) or a *different* `workspace_path` (`normalize_workspace_path_canonical(&ap.workspace_path) != norm_ws` when `!ap.workspace_path.is_empty()`) is simply an approval for another task/project and must **never** cause `req` to return `Denied` — `req` must cleanly return `PermissionOutcome::ApprovalRequired` so `WorkflowsPage` shows the friendly yellow `Duyệt quyền ghi` / `Approve Write Access` banner!
       - Still return `Denied` when an approval *for the same task/workspace* violates path conditions (e.g., conditional approval restricted to `src/` when `req` asks for `docs/`), authority tier, or session generation!
     - Localize user-visible `readiness_blocker` / `HG-01..HG-07` gate explanations in `main.rs` into clear Vietnamese when `I18n.vi` is active so no raw English `"HG-07: Governance Denied..."` string leaks onto `InspectorPanel` or `WorkflowsPage`.

---

### 3. Core Stage 2 Deliverables (`Phase 6–8 Completion`)

#### Deliverable 1 — Full vs. Delta Context Assembly (`PAM01` / `PAM02`), Blind-First Independent Review (`CAP-P15`, `CAP-R37`, `VI.8`), & Step Prompt Inspector (`V.8`, Point 3)

1. **Full vs. Delta Context Assembly (`V.8 §4`, `v2/src/orchestration/mod.rs`, `v2/src/runtime/mod.rs`):**
   - Add `PromptAssemblyMode` (`Full` = `PAM01`, `Delta` = `PAM02`) and persist on `RuntimeOperation` (SQLite **`CURRENT_SCHEMA_VERSION = 8`** non-destructive `ALTER TABLE orchestration_operations ADD COLUMN`):
     - `assembly_mode: String` (`"full"` | `"delta"` | `""` before dispatch),
     - `dispatched_prompt: String` (exact prompt text persisted when the operation is dispatched; **`""` empty string while the step has not been dispatched yet!**),
     - `candidate_fingerprint_json: String` (deterministic SHA-256 manifest of `task.target_paths` captured at implementation completion / verification).
   - **When to select `Delta` (`PAM02`) vs `Full` (`PAM01`):**
     - Determine `eligible_session_continuity`: `true` when the target `slot_id` already completed a prior operation **on the exact same `task_id`, same `native_session_id`, and same `session_generation`** (for example: `ReviseImplementation` sent to the same `Neon` session that ran `ImplementChange`, or `ImplementChange` sent to the same `Hydrogen` session that just ran `SurveyOrResearch`, or re-verification on `Carbon` after revision in the same session).
     - **`Full Assembly (PAM01)`** (first time this slot/session/gen touches `task_id`): includes concise `DispatchRuleDigest` + Task identity, Workspace, Target Scope, full Objective, relevant prior evidence, role contract, and language directive.
     - **`Delta Assembly (PAM02)`** (eligible same-session continuity on `task_id`): omits repeating the full unchanged rule digest & long task boilerplate; instead sends a compact `[Bridge V2 Delta Continuation — PAM02]` header referencing the active `task_id` & `target_paths`, any **changed rules/effort escalation**, the **new delta findings / workspace diff since this slot's last turn**, and the concise action/verdict contract — genuinely cutting repeated prompt tokens by 50–70% on revisions and follow-up steps while preserving mandatory safety constraints (`No git add/commit/push`, `Stay inside Target Scope`)!

2. **Blind-First Independent Verification (`VI.8 §Blind-first verification`, `V.8 CAP-P15 / CAP-R37`, `VIII.6 AAH-P14 / AAH-R38`):**
   - When building the prompt for `OperationKind::IndependentVerification`:
     - **Withhold Executor self-assessment prose!** Do **NOT** forward `ImplementChange` / `ReviseImplementation`'s self-reported `evidence_summary` claims/conclusions into the `IndependentVerification` prompt (except on targeted re-verification where prior *reviewer* findings from an earlier `IndependentVerification` or `TechnicalReview` are included so the verifier checks whether its own/Codex's prior defect finding was resolved).
     - Instead, supply the Independent Verifier with:
       1. Original approved Task Objective & Target Scope (`IVCF02–05`, `IVCF12`),
       2. Applicable Governance Rules & Read-only/Independence restrictions (`VAR01–12`),
       3. **Machine-observed workspace evidence only** (`IVCF09–11`): exact changed/added/deleted files from `compare_workspace_snapshots(pre, post)` + Candidate SHA-256 File Fingerprints of `task.target_paths` on disk!
     - Meanwhile, `OperationKind::TechnicalReview` (`Codex DA2` final review) receives **both** the machine-observed workspace diff/fingerprints **and** the Independent Verifier's findings + Executor's factual summary so Codex can arbitrate and issue final `VERDICT: APPROVE` or `VERDICT: REVISE`.

3. **Step Prompt View on `Workflows` Right `InspectorPanel` (Point 3 Approved by Product Authority):**
   - On `WorkflowsPage` -> `InspectorPanel` (when a node is selected):
     - Add a clean **`Prompt giao bước này` / `Step Prompt`** section (collapsible or compact scrollable card with a `Sao chép` / `Copy` button):
       - **If the step has NOT run yet (`op.dispatched_prompt.is_empty()`):** Keep the prompt content box **empty / clean** with a subtle muted placeholder line (`"Chưa có prompt (sẽ được lắp ghép khi bước này bắt đầu chạy)"` / `"No prompt yet (assembled at step dispatch)"`) — matching the user's exact instruction (*"nếu chưa có thì để trống, còn có thì xem ở đâu"*).
       - **Once the step is Running or Completed (`!op.dispatched_prompt.is_empty()`):** Display the exact `dispatched_prompt` right inside that `InspectorPanel` box along with an assembly badge (`PAM01 · Đầy đủ` or `PAM02 · Tinh gọn Delta`, plus `Blind-First` badge on `IndependentVerification`) and a 1-click `Chép Prompt` button!

---

#### Deliverable 2 — Multi-Task Sequential Plan Decomposition (`1..N` Dependent Tasks in Codex Plan Card, `III.5`, `III.7`, `X.9`)

1. **Extend `WorkflowPlanProposal` (`v2/src/orchestration/plan.rs`) to Support Both Single-Task and Multi-Task Plans Seamlessly:**
   - Keep full backward compatibility with the existing single-task `bridge-plan` JSON format (`title`, `objective`, `target_paths`, ...).
   - Also support an optional `"tasks": [ ... ]` array in `bridge-plan` JSON when Codex decomposes a larger request into `2..=5` ordered/dependent bounded tasks (`III.5 Minimum Sufficient Decomposition`, e.g. `T01 -> T02 -> T03`):
     ```json
     {
       "title": "Tên quy trình tổng",
       "objective": "Mục tiêu tổng thể",
       "complexity": "CX3",
       "tasks": [
         {
           "id": "T01",
           "title": "Bước nhiệm vụ 1",
           "objective": "Mục tiêu cụ thể T01",
           "target_paths": ["src/module_a.rs"],
           "depends_on": [],
           "include_survey": false,
           "complexity": "CX2",
           "executor_slot": "hydrogen",
           "verifier_slot": "carbon"
         },
         {
           "id": "T02",
           "title": "Bước nhiệm vụ 2",
           "objective": "Mục tiêu cụ thể T02",
           "target_paths": ["src/module_b.rs"],
           "depends_on": ["T01"],
           "complexity": "CX3",
           "executor_slot": "neon",
           "verifier_slot": "carbon"
         }
       ]
     }
     ```
   - Validate cycle-free dependencies (`III.7` DAG cycle detection!), workspace path containment (`paths_within_workspace`) for every sub-task, and separation of duties (`verifier_slot != executor_slot && verifier_slot != Codex`) on every sub-task.
   - Update `append_plan_mode_instruction_localized` concisely so Codex knows: for simple/moderate single-unit work, emit a single-task `bridge-plan` (`Minimum Sufficient Decomposition` — do not over-split!); for genuinely multi-stage work (`CX3/CX4` with distinct scopes), emit `"tasks": [...]` (`2–4` dependent tasks).
2. **Multi-Task Creation & Sequential Progression (`runtime/mod.rs`, `orchestration/mod.rs`):**
   - When the user clicks **`✓ Duyệt & Bắt đầu Quy trình`** on a multi-task Plan Card:
     - Create each planned `OrchestratedTask` in order, translating symbolic dependencies (`"T01"` -> actual generated `TASK-XXXXXX` ID in `task.depends_on`) and wiring cross-task operation dependencies (or `HG-01` task-dependency gate: a dependent task's first operation waits until all tasks in `task.depends_on` have reached at least `TechnicalReview Completed` / `Accepted`!).
     - Record Task-scoped `WriteWorkspaceSource` DA3 preauthorization for each approved sub-task in the plan so sequential progression under `BoundedAutonomousExecution` (`APM04`) or `SelectedTaskExecution` (`APM03` / multi-task chain) flows smoothly from `T01` -> `T02` without false permission blocks!
     - On the Plan Card in `InteractionPage`, display the sub-task count & chain summary cleanly when `tasks.len() > 1`.

---

#### Deliverable 3 — Durable SQLite `artifacts` Registry & Candidate File-Digest (`SHA-256`) Binding for VCP Local Commit (`VI.9`, `VET-P01–26`, `VCP Addendum`, `X.8`)

1. **Candidate `SHA-256` File-Digest Binding for VCP (`VI.9 EIC03/EIC07/EIC12`, `VCP Addendum Gate 6 & Gate 10`):**
   - Add a deterministic helper `compute_target_files_digest_manifest(workspace_path: &str, target_paths: &[String]) -> Result<BTreeMap<String, String>, String>` that walks all existing files inside `target_paths` (expanding directories deterministically, skipping `.git/` and `target/`) and records `relative_normalized_path -> sha256_hex` (and records `"__ABSENT__"` for target file paths that do not exist).
   - **Capture at Verification / Technical Review:**
     - When `IndependentVerification` completes with `PASS` (and re-confirmed when `Codex TechnicalReview` completes with `APPROVE`), compute `compute_target_files_digest_manifest` on `task.workspace_path` + `task.target_paths` and store the JSON map in `task_candidate_digests` (e.g. on `OrchestratedTask.verified_digest_json` or `VerificationReferenceRecord.candidate_digests_json` in SQLite `schema v8`).
   - **Enforce at `preserve_verified_code_vcp_commit` (`VCP Addendum Gate 6 & 10`):**
     - Immediately before running `git add -- <target_paths>`, recompute `compute_target_files_digest_manifest(&task.workspace_path, &task.target_paths)` and compare it byte-for-byte against the verified candidate digest manifest captured at `IndependentVerification` / `TechnicalReview`!
     - If **any** file inside `target_paths` was modified, added, or deleted on disk *after* verification/review completed (`EIT01: Relevant Source Change` / `EIC12: Unauthorized Modification Detection`), **FAIL CLOSED** before staging or committing, returning a clear localized error explaining exactly which file drifted after review and requiring re-verification!

2. **Durable SQLite `artifacts_registry` (`X.8`, `X.12`, `schema v8`):**
   - Create `CREATE TABLE IF NOT EXISTS artifacts_registry (...)` in SQLite `schema v8` (`artifact_id PRIMARY KEY`, `project_id`, `workspace_path`, `task_id`, `operation_id`, `category`, `artifact_type`, `title`, `producer_slot`, `validity_status`, `location_ref`, `content_hash`, `summary_md`, `created_at`, `updated_at`).
   - Automatically upsert durable records into `artifacts_registry` whenever:
     1. A Codex Plan Proposal is approved into a Workflow (`category = "plan"`),
     2. An `ImplementChange` / `ReviseImplementation` / `SurveyOrResearch` step completes (`category = "implementation"` / `"research"`),
     3. An `IndependentVerification` or `Codex TechnicalReview` completes (`category = "verification"` / `"review"`),
     4. A `VCP Local Commit` succeeds (`category = "vcp_commit"`, recording the commit hash & verified file digests).
   - If a certified task's target files are later revised in a new revision cycle, mark older candidate verification artifacts `"Superseded"` (`TRT13`) truthfully.
   - Hydrate `ArtifactsPage` from `artifacts_registry` (merged cleanly with any legacy rows so existing tasks still show up) so all work products survive app restarts durably!

---

### 4. Verification & Reporting Requirements

1. **Automated Tests (`cargo test` in `v2/` with `0` compiler warnings):**
   - Preserve all 84 existing tests green and add comprehensive Stage 2 unit/integration tests covering:
     - `stage2_point2_task_scoped_approval_on_old_task_never_causes_denied_on_new_task` (reproducing exact `TASK-BC0C55` `apr-d8595a78` -> `TASK-1E279E` scenario: proves `EvaluationOutcome == ApprovalRequired`, while path-violated approval on the *same* task still returns `Denied`).
     - `stage2_full_vs_delta_prompt_assembly_and_empty_until_dispatched` (proves `dispatched_prompt` is `""` while `Queued`, `PAM01 Full` on initial dispatch, and `PAM02 Delta` on same-session/same-generation revision saving prompt payload size).
     - `stage2_blind_first_independent_verification_withholds_executor_self_assessment` (proves `IndependentVerification` prompt excludes Executor's self-reported prose claim while including machine diff & file digests, whereas `Codex TechnicalReview` receives both).
     - `stage2_multi_task_plan_decomposition_cycle_detection_and_sequential_dependency_gate` (proves `T01 -> T02` plan creation, dependency cycle rejection, and `T02` waiting until `T01` reaches `Accepted`/`Completed`).
     - `stage2_vcp_sha256_candidate_digest_blocks_post_review_tampering_and_durable_artifacts_persist` (proves in an isolated temp git repo that modifying a file in `target_paths` *after* `IndependentVerification` + `TechnicalReview` deterministically blocks `preserve_verified_code_vcp_commit` without staging/committing, while untouched verified files commit cleanly and persist in `artifacts_registry` across store reload).
2. **Release Build (`cargo build --release` with `0` warnings):**
   - Use safe rename rotation if `v2/target/release/bridge-v2.exe` is currently open by the user; never kill the user's window, never spawn test GUI windows, and never capture screenshots.
3. **Guardrails Check:** Verify `46/46` SHA-256 hashes in `pre-batch-a-rule-baseline.json` (`MISMATCHES=0`), `Cargo.toml`/`Cargo.lock` untouched, and V1 `crates/` untouched.
4. Write concise report to:
   `docs/v2/verification/stage-02-context-multitask-vcp/IMPLEMENTATION_REPORT.md`
