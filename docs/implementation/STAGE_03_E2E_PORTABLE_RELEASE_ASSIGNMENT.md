# BRIDGE V2 — STAGE 3 FINAL RELEASE ASSIGNMENT
## Scoped Native AGY ACP Permission Mediation (`VIII.8`, `X.4`), Concise Flow-Card Task & Result Polish, Safe Workspace/Task Cleanup Utility, End-to-End Verification (`Phase 9 / X.21`) & Portable Windows 11 x64 Release Package (`Phase 10 / X.19`)

### 1. Context & Authoritative Reference

You are **Neon**, the implementation Agent for **Bridge V2**.
Read `docs/v2/implementation/V2_MASTER_ALIGNMENT_PLAN.md` **first** as the authoritative anchor, and consult only the specific `docs/v2` source files indexed in Section 5 (`08.08-autonomous-permission-operation-handling.md`, `10.04-native-runtime-integration-architecture.md`, `10.16-resource-optimization-thresholds.md`, `10.18-recovery-mechanisms.md`, `10.19-packaging-distribution.md`, `10.21-application-verification-strategy.md`, `10.22-final-unified-architecture.md`) as needed.

**Core Principles:**
- Preserve the approved 5-page Light-Theme layout, `I18n.vi` bilingual localization (`Tiếng Việt` default, live-switchable to `English`), and all 89 passing tests.
- Zero modifications to `v2/Cargo.toml`, `v2/Cargo.lock`, V1 `crates/`, live Git state, or any of the 46 protected operational rule/skill files (`MISMATCHES=0`).

---

### 2. Critical Discovery & Deliverables for Stage 3

#### Deliverable 1 — Scoped Policy-Driven Native ACP Permission Mediation (`VIII.8`, `X.4 NRE12/NRE13`, `X.20 NAC13`)
- **Critical Live Discovery from User's `TASK-DB87D8` Run:**
  - When `Neon` executed `OP-DB87D8-01` (*"Tạo tệp `vi-du/danh-sach-di-cho.md`"*), `v2/src/adapters/agy.rs:889-901` still had an old Phase 2 placeholder that **unconditionally cancelled (`{ "outcome": { "outcome": "cancelled" } }`) EVERY `session/request_permission` JSON-RPC request from `agy acp`**!
  - Because `agy acp` asks `session/request_permission` before creating/editing a file or reading outside defaults, cancelling every native permission request prevented `Neon` from writing `vi-du/danh-sach-di-cho.md` (`changed_targets=0`) even though the user had **already approved Task-scoped `WriteWorkspaceSource` (`apr-44aa`) on `vi-du/danh-sach-di-cho.md`**!
- **Required V2-Native Scoped Mediation (`v2/src/adapters/agy.rs` + `v2/src/runtime/mod.rs`):**
  - Never pass `--dangerously-skip-permissions` and never grant `"allow_always"`!
  - Pass an authorized **`NativeTurnPermissionPolicy`** into `AgyConnection::send_message` (for Direct Free Chat: read-only inside `workspace_path` only, **zero** file writes or shell mutations; for Orchestrated Operations: read inside `workspace_path`, and **write/edit allowed ONLY when `op.kind.is_write_capable()` AND `GovernanceEngine` has active `Allowed` `WriteWorkspaceSource` authorization AND every target path in the ACP `toolCall` (`locations` / `rawInput` `path` / `file_path` / `TargetFile` / `AbsolutePath`) resolves canonically via `paths_within_workspace` inside the operation's approved `task.target_paths` within `task.workspace_path`!**).
  - Inspect `params` of `session/request_permission`:
    1. Parse `options` (`optionId` / `id`, `kind`) to locate the **single-use `"allow_once"`** option (never `"allow_always"`!).
    2. Classify the `toolCall` (`kind` / `name` / `title` / `rawInput` / `locations`):
       - **Safe Workspace Read/Search (`OPT01–02`):** `kind` or `name` is read/search/view/list (`read`, `search`, `view_file`, `grep_search`, `find_by_name`, `list_dir`) AND all referenced paths (if any) stay inside `workspace_path` (no `..` escape, no sensitive `.env`/credentials outside workspace) -> respond `{ "outcome": { "outcome": "selected", "optionId": allow_once_id } }`.
       - **Authorized Scoped File Create/Edit (`OPT04–06`):** `policy.allow_scoped_write == true` AND `kind`/`name` is file edit/write (`edit`, `write`, `write_to_file`, `replace_file_content`, `multi_replace_file_content`, `create_file`) AND extracted target file path(s) are **non-empty** and every path matches the task's approved `target_paths` inside `workspace_path` (using canonical path containment `paths_within_workspace` + `git_rel_path_matches_targets` / normalized prefix containment!) -> respond `{ "outcome": { "outcome": "selected", "optionId": allow_once_id } }` and emit `TurnEvent::ToolActivity` recording the authorized scoped file write!
       - **Everything Else (any shell/terminal command `run_command`/`bash`/`powershell` containing `git push`/`reset`/`clean`/`commit` or arbitrary unscoped side effects, any file deletion outside scope, any path outside `target_paths` or `workspace_path`, or any write during `DirectManualChat` / `IndependentVerification` / `SurveyOrResearch`):** Fail closed with `{ "outcome": { "outcome": "cancelled" } }` and emit `TurnEvent::ApprovalDeclinedSafely` with a clear localized reason!
  - Similarly in `v2/src/adapters/codex.rs`: keep `Codex` strictly read-only (`CSG10` — decline any write/exec approval requests safely).

---

#### Deliverable 2 — Concise Flow-Card Task Description, Clean Localized Result Summary & Collapsible Technical Prompt (`Workflows` & `Inspector` Polish Approved by Product Authority)
1. **`Nhiệm vụ bước này:` (1–2 Concise Sentences at Top of Selected Step in `InspectorPanel` + Concise Card Hint):**
   - Add `step_objective: String` on `RuntimeOperation` (persisted non-destructively in SQLite **`CURRENT_SCHEMA_VERSION = 9`** or derived/stored cleanly from `WorkflowPlanProposal.steps_summary` + task objective):
     - Step 1 (`ImplementChange` / `SurveyOrResearch`): concise concrete human task sentence (e.g. from `steps_summary[0]` or `"Thực hiện mục tiêu trong phạm vi tệp được giao: <task.objective>"`).
     - Step 2 (`IndependentVerification`): concise verification task sentence (e.g. `"Kiểm chứng độc lập trên đĩa các tệp mục tiêu theo yêu cầu gốc (Blind-First, không sửa tệp)."` or matching `steps_summary` item).
     - Step 3 (`TechnicalReview`): concise Codex final review sentence (e.g. `"Codex đánh giá kỹ thuật cuối cùng đối với diff thực tế và báo cáo kiểm chứng độc lập."`).
   - In `v2/ui/components/inspector.slint` (`Workflows` Selected Step):
     - Place **`Nhiệm vụ bước này:` / `Step Task:`** **right at the very top** under the step title (`1–2` clear sentences in bold/readable primary text inside a subtle blue-tinted callout card) so the user immediately knows what that flow card does!
2. **Human-Readable Localized `Kết quả thực hiện:` & Zero Leftover English Log Strings:**
   - Replace raw debug strings like `"OP-DB87D8-01 ended with Completed. [head_changed=false | changed_targets=0 | new_dirty_entries=0]"` and `"Completed OP-DB87D8-01 (Implement) on Neon."` and `"Minimum Sufficient Effort (CX1/RK1): implementation on Neon -> tier 'fast', effort 'low' (AAH-C04)."` with **clean, concise human Vietnamese** when `I18n.vi == true` (and clean English when `I18n.vi == false`):
     - `routing_rationale` localized cleanly (e.g. `"Mức tối thiểu đủ dùng (CX1/RK1): giao Neon mức suy luận Thấp"`).
     - `last_feedback` banner localized cleanly (e.g. `"Đã hoàn tất bước Thực thi (OP-DB87D8-01) trên Neon."`).
     - `Kết quả thực hiện:` (`evidence_summary` display):
       - Show the agent's concise response summary if non-empty; if the agent completed via tool calls with empty prose, summarize clearly from the workspace diff observation: e.g. `"Đã thực thi xong — ghi nhận X tệp mục tiêu thay đổi trên đĩa (<file list>)."` or, if `changed_targets == 0` on an `ImplementChange` step, state honestly `"Agent đã kết thúc lượt nhưng chưa ghi thay đổi nào lên tệp mục tiêu (0 tệp thay đổi)."`!
3. **Collapsible Technical Prompt (`▸ Xem Prompt kỹ thuật đã gửi` / `▾ Ẩn Prompt kỹ thuật`):**
   - In `v2/ui/components/inspector.slint`: make the **`Prompt kỹ thuật đã gửi`** section **collapsed by default** (`property <bool> show-step-prompt: false;`), with a neat toggle header (`▸ Xem Prompt kỹ thuật đã gửi` + `PAM01/PAM02` badge + `Chép Prompt` button right on the header!). Clicking expands the scrollable full prompt box when the user wants to inspect it, keeping `Bảng thông tin` super clean and uncluttered by default!

---

#### Deliverable 3 — Safe Terminal Task/Draft Cleanup Utility & Bounded Resource Hygiene (`Settings -> Advanced`, `X.16`, `X.18`)
1. **1-Click Safe Cleanup of Finished / Cancelled / Test Draft Workflows (`Settings -> Nâng cao / Advanced`):**
   - Add a `Dọn dẹp Quy trình & Tác vụ nháp đã kết thúc` (`Clean Up Finished & Cancelled Tasks`) action row in `SettingsPage` (`Category 8: Advanced`) + `RuntimeManager::cleanup_finished_and_draft_tasks(&self, include_unstarted_drafts: bool) -> Result<usize, String>`:
     - Safely removes terminal (`Completed`, `Cancelled`, `Failed`) and unstarted idle test tasks (`Ready` with `0` completed/running operations when requested via a clean button `"Dọn các tác vụ cũ / nháp không chạy"`) along with their closed operations/attempts/superseded task-scoped approvals, **ONLY when orchestration is `Idle` (`active_execution_op_id.is_none()` and zero `Running`/`Unknown` operations or `Uncertain`/`Suspended` holds!)**.
     - **Strictly preserves (`X.5`, `X.16`, `X.18`):** All 5 Agent Slot session bindings, native conversations, `favorite_sessions`, `registered_projects`, `app_settings`, `message_translations`, and **NEVER resets consumed `5/5/3/3/2` shared budgets** (`UNI-R042`, `REC-POL18`)!
2. **Bounded Log / Journal Retention Hygiene (`X.16 §28`):**
   - Bound `slot_journal` table growth cleanly on startup / cleanup (retaining the latest `2,000` operational journal rows while preserving all active evidence, `artifacts_registry`, and governance decisions) and enforce single-instance SQLite WAL busy_timeout safety (`X.19 PKG-R057`).

---

#### Deliverable 4 — Comprehensive End-to-End Verification Suite (`Phase 9 / X.21`) & Standalone Windows 11 x64 Portable Release Package (`Phase 10 / X.19`)
1. **End-to-End Automated Verification Suite (`Phase 9 / X.21 E2E01–E2E16`):**
   - Add comprehensive Stage 3 E2E tests in `v2/` verifying:
     1. `stage3_acp_scoped_permission_mediation_allows_authorized_target_write_and_blocks_out_of_scope_or_shell` (proves `session/request_permission` selects `allow_once` for authorized `vi-du/danh-sach-di-cho.md` write during `ImplementChange`, blocks `../escape.md` or `src/other.rs`, blocks shell/git commands, and blocks writes during `IndependentVerification` or `DirectManualChat`!).
     2. `stage3_flow_card_concise_step_objective_localized_outcome_and_cleanup_preserves_budgets_and_sessions` (proves concise Vietnamese `step_objective`, clean localized outcome summary, and `cleanup_finished_and_draft_tasks` removing finished/draft test tasks while preserving active/unknown blockers, slot sessions, favorites, and consumed `5/5/3/3/2` shared budgets!).
     3. `stage3_end_to_end_v2_lifecycle_plan_to_delta_revision_blind_verify_codex_review_vcp_and_restart_recovery` (full multi-stage V2 E2E test exercising: Codex Plan Card -> `Approve & Start` -> Adaptive Effort dispatch -> Verifier `VERDICT: FAIL` -> `PAM02 Delta` revision + progressive effort escalation -> Blind-First Verifier `VERDICT: PASS` -> Codex `VERDICT: APPROVE` -> User Acceptance -> SHA-256-verified VCP Local Commit in isolated temp Git repo -> cold restart state & artifact rehydration + manual pause durability!).
2. **Portable Windows 11 x64 Release Package Assembly (`Phase 10 / X.19 PKG-AD01..AD52`, `PKG-R011..R096`):**
   - Create a repeatable, deterministic PowerShell packaging script at:
     `v2/scripts/build-portable-release.ps1`
   - Assemble the clean standalone Portable Release directory (and `.zip` archive) under:
     `v2/dist/Bridge-V2-0.2.0-windows-x64/` and `v2/dist/Bridge-V2-0.2.0-windows-x64.zip`
   - **Exact Package Contents (`X.19 §§9, 19, 23, 24, 33` — excluding dev cache, source code, research docs, user DB, credentials, and V1):**
     1. `bridge-v2.exe` (optimized Windows 11 x64 production executable — Slint UI compiled natively into binary, zero WebView2/Node/V1 runtime dependency!).
     2. `release-manifest.json` (`X.19 §23`: application name, version `0.2.0`, target `windows-x86_64`, `sqlite_schema_version: 9`, data directory `%LOCALAPPDATA%\BridgeV2`, external native prerequisites `codex app-server` & `agy acp`, V1 runtime dependency `none`, build timestamp, and exact `bridge-v2.exe` SHA-256).
     3. `SHA256SUMS.txt` (`X.19 §24`: standard SHA-256 integrity checksums for every file in the portable package).
     4. `HUONG_DAN_SU_DUNG.md` (concise, crystal-clear Vietnamese Personal User Guide covering: launching the portable app, data storage location `%LOCALAPPDATA%\BridgeV2`, connecting the 5 Slots once, daily workflow *Chat với Codex -> Duyệt & Bắt đầu -> Nghiệm thu & VCP Commit*, using `🌐 Dịch sang Tiếng Việt`, and manual update safety).
     5. `THIRD_PARTY_NOTICES.txt` (`X.19 §33`: concise open-source license notices for Rust/Slint/Tokio/Rusqlite/Pulldown-Cmark/Serde/Sha2).
   - Also keep `v2/target/release/bridge-v2.exe` updated safely (via non-destructive rename rotation if the user's window is open, never killing the user's running app!).

---

### 3. Hard Guardrails & Deliverables Checklist

1. **Zero changes** to `v2/Cargo.toml`, `v2/Cargo.lock`, V1 `crates/`, live Git commits/index, or any of the 46 protected rule/skill files (`MISMATCHES=0`).
2. `cargo test` in `v2/` passes 100% (`0` warnings) including all 89 existing tests + the 3 new Stage 3 E2E/contract suites (`92+` passing tests).
3. `cargo build --release` in `v2/` passes with `0` warnings and `v2/scripts/build-portable-release.ps1` produces & validates `v2/dist/Bridge-V2-0.2.0-windows-x64/` + `v2/dist/Bridge-V2-0.2.0-windows-x64.zip` with verified `SHA256SUMS.txt`.
4. Write final implementation & packaging report to:
   `docs/v2/verification/stage-03-e2e-and-portable-release/IMPLEMENTATION_REPORT.md`
