# Bridge V2 — Stage 4B: 60fps UI Coalescing, Zero Disk-in-Projection, Lock-Free Disk/SQLite Critical Sections & Persistent `WAL` SQLite Connection

## 1. Authorized Scope (`Stage 4B` — Production Hardening Batch 2)

Authorized by Product Authority to complete the remaining **10/27** performance, frame-rate, lock-contention, SQLite-connection, and transactional-durability items from Hydrogen's Production Audit (`docs/v2/verification/PRODUCTION_CONCURRENCY_AND_UX_AUDIT_REPORT.md`):
- **`AUD-06`:** Eliminate **100%** of synchronous `std::fs::*` filesystem calls (`read_to_string(".gitignore")`, `read_dir(".bridge/plans")`, `.join(".git").exists()`, `verify_all_target_files_exist_non_empty` / `compute_target_files_digest_manifest`) from `sync_runtime_projection` / `sync_orchestration_projection` / `can_fast_accept_verified_task`!
- **`AUD-07`:** Fix $O(N^2)$ `INDEX.md` rewrites in `sync_all_project_bridge_documents`, remove per-keystroke SQLite writes on `SettingsPage` `default-workspace-path` & `bridge-docs-folder` `LineEdit`s (`edited` -> `accepted` / `Áp dụng` / `✓ Lưu thay đổi`), and eliminate redundant double `sync_runtime_projection` + synchronous UI-thread `last_active_page` SQLite writes on tab navigation!
- **`AUD-08` & `AUD-09`:** Eliminate SQLite calls and disk SHA-256 hashing while holding `RuntimeManager.inner` (`std::sync::Mutex`) or nested `inner` + `dyn_grants` locks!
- **`AUD-13`:** Coalesce Slint UI event-loop updates to **at most 1 UI sync per frame** via an `AtomicBool` (`ui_sync_pending`), cache `extract_plan_from_markdown` per `(message_id, body_len, workspace_path)` so completed Codex messages are never re-parsed/canonicalized on every streaming token delta, and skip rebuilding inactive page Slint models during active `TextDelta` streaming!
- **`AUD-14` & `AUD-15`:** Upgrade `StateStore` (`v2/src/storage/mod.rs`) from opening a brand-new `rusqlite::Connection` + `PRAGMA journal_mode = WAL` on every single call to sharing a **single persistent `Arc<Mutex<rusqlite::Connection>>`** (configured once on open with `WAL`, `synchronous = NORMAL`, `foreign_keys = ON`, `busy_timeout = 5000ms`), and optimize `append_journal` pruning from $O(N)$ `NOT IN (SELECT ... ORDER BY id DESC LIMIT N)` to an $O(1)$ primary-key range delete `DELETE FROM slot_journal WHERE id <= ?1` using `last_insert_rowid()`!
- **`AUD-22`:** Persist SQLite writes **before** committing in-memory `RuntimeInner` state mutations (or wrap multi-record state updates in atomic single-connection transactions) on user/task state transitions (`reassess_orchestrated_task`, `accept_task_technically`, `accept_task_as_user`, `requeue_interrupted_operation`, `decide_governance_approval`, `pause_orchestration`, `resume_orchestration`) so RAM and SQLite never diverge on error!

---

## 2. Detailed Technical Deliverables

### Deliverable 1 — Persistent `WAL` SQLite Connection & $O(1)$ Journal Pruning (`AUD-14`, `AUD-15`, `AUD-22`)

1. **Persistent `Arc<Mutex<Connection>>` in `StateStore` (`v2/src/storage/mod.rs`):**
   - Change `StateStore`:
     ```rust
     #[derive(Clone)]
     pub struct StateStore {
         db_path: PathBuf,
         conn: Arc<std::sync::Mutex<Connection>>,
     }
     ```
   - In `StateStore::open_at(db_path: PathBuf)`:
     - Open `Connection::open(&db_path)` **once**, configure `busy_timeout(Duration::from_millis(5000))`, `PRAGMA journal_mode = WAL;`, `PRAGMA synchronous = NORMAL;`, and `PRAGMA foreign_keys = ON;` **once**, wrap in `Arc::new(Mutex::new(conn))`, call `store.init_schema()?`, and return `Ok(store)`!
   - Replace `fn connect(&self) -> Result<Connection, String>` with `fn lock_conn(&self) -> Result<std::sync::MutexGuard<'_, Connection>, String>` (handling poisoned mutex gracefully via `.unwrap_or_else(|e| e.into_inner())` so it never panics!).
   - Important check inside `storage/mod.rs`: make sure **no** `StateStore` method calls *another* `StateStore` method while holding `self.lock_conn()` (re-entrant `std::sync::Mutex` on the same thread would self-deadlock!). Audit every `self.` call inside `storage/mod.rs` (especially `init_schema`, `set_app_setting`, `save_app_settings`, `reset_app_settings_to_default`, `save_plan_task_link`, `update_budget_limit`, `reset_shared_budget_limits_to_default`, `reset_shared_budgets_used_counters`) and pass `&Connection` / `&Transaction` to private inner helpers (`load_app_settings_with_conn(&conn)`, `save_app_settings_with_conn(&mut conn, rec)`, `load_budgets_with_conn(&conn)`, etc.) so `self.conn` is locked **at most once** per public `StateStore` call!
2. **$O(1)$ Indexed `slot_journal` Pruning (`AUD-15`):**
   - In `append_journal` (`v2/src/storage/mod.rs:1347`):
     - Read `let last_id = conn.last_insert_rowid();` right after `INSERT INTO slot_journal` and run:
       `DELETE FROM slot_journal WHERE id <= ?1` with `params![last_id.saturating_sub(max_rows as i64)]` (only when `last_id > max_rows as i64`) — pure $O(1)$ B-tree primary-key range delete with zero full-table scan!
3. **SQLite-First / Rollback-Safe State Transitions (`AUD-22`):**
   - In `reassess_orchestrated_task`, `accept_task_technically`, `accept_task_as_user`, `requeue_interrupted_operation`, `decide_governance_approval`, `pause_orchestration`, and `resume_orchestration` (`v2/src/runtime/mod.rs`):
     - Compute or stage the updated records, write to `self.store` **outside** `self.inner.lock()` (rolling back or only applying in-memory state after `self.store` succeeds!), and wrap multi-row persistence (`finalize_orchestrated_operation`, `accept_verified_work_and_skip_queued_revision`, `complete_halted_implement_step_as_no_change`) in clean single-lock batch helpers on `StateStore` so multi-table updates commit atomically in one `WAL` transaction!

---

### Deliverable 2 — Zero Disk I/O in UI Projection & Cached Plan Parsing (`AUD-06`, `AUD-07`)

1. **Cached Workspace & Task Disk Metadata in `RuntimeSnapshot` (`AUD-06`):**
   - Add a lightweight cached struct on `RuntimeSnapshot` (updated asynchronously/on-mutation by `RuntimeManager`, **never** queried via `std::fs` on the Slint UI thread during `sync_runtime_projection`!):
     ```rust
     #[derive(Debug, Clone, Default)]
     pub struct CachedWorkspaceFsInfo {
         pub project_statuses: HashMap<String, String>, // project_id -> "Git Repo" | "Local Folder" | "Missing"
         pub active_is_git_repo: bool,
         pub gitignore_status: GitignoreBridgeStatus,   // Default NotGitRepo / NotIgnored
         pub exported_plan_folders_count: usize,
         pub ready_target_task_ids: HashSet<String>,    // task_ids whose target_paths currently exist & are non-empty on disk
     }
     ```
   - Implement `RuntimeManager::refresh_cached_workspace_fs_info(&self)` (callable from background workers whenever projects register/select, `.bridge` settings/gitignore/docs sync, tasks are created, or an operation finishes/halts — and once asynchronously on startup!).
   - Update `sync_runtime_projection`, `sync_orchestration_projection`, `project_sidebar_models`, `build_settings_summary_lines` (`v2/src/main.rs`), and `can_fast_accept_verified_task` (`v2/src/runtime/mod.rs`):
     - Read **only** from `snap.cached_fs` (`snap.cached_fs.gitignore_status`, `snap.cached_fs.exported_plan_folders_count`, `snap.cached_fs.active_is_git_repo`, `snap.cached_fs.project_statuses`, `snap.cached_fs.ready_target_task_ids.contains(&task.task_id)`)!
     - Note: keep the actual execution methods (`accept_verified_work_and_skip_queued_revision`, `complete_halted_implement_step_as_no_change`, `preserve_verified_code_vcp_commit`) doing real live disk verification on their background worker thread before committing! And in unit tests where `set_slot_connected_for_test` / direct task setup creates target files on disk, either refresh `cached_fs` inside task creation / operation finalization / test helper or allow `refresh_cached_workspace_fs_info()` so existing tests (`stage39_...`) see accurate `can_fast_accept_verified_task == true`!
2. **$O(N)$ `.bridge/INDEX.md` Sync & Keystroke Hygiene (`AUD-07`):**
   - Add `rebuild_index: bool` parameter to `export_task_bridge_documents` (or separate `rebuild_project_bridge_index`), so `sync_all_project_bridge_documents` (`v2/src/runtime/mod.rs`) and multi-task `create_task_from_plan_proposal` write individual task folders first and rebuild `INDEX.md` **exactly once** at the end!
   - In `v2/ui/pages/settings.slint`: change `default-workspace-path` (`line 617`) and `bridge-docs-folder` (`line 930`) `LineEdit`s from firing `update-setting(...)` on every single `edited` keystroke to committing on `accepted(val)` (Enter) + `✓ Lưu thay đổi` (`Save Changes`)!
   - In `v2/src/main.rs`: on `ui.on_navigate` and `ui.on_toggle_inspector`, persist `last_active_page` / `inspector_collapsed` via a lightweight background async call `rt.save_ui_layout_pref_async(key, value)` that updates `app_settings` in memory & SQLite **without** triggering a redundant second full `self.emit()`!

---

### Deliverable 3 — Lock-Free Disk/SQLite Critical Sections & 60fps Frame Coalescing (`AUD-08`, `AUD-09`, `AUD-13`)

1. **Drop `self.inner.lock()` Before Disk Hashing & SQLite Writes (`AUD-08`, `AUD-09`):**
   - **In-memory `next_seq_order` cache (`AUD-08`):** Track `next_seq_by_session: HashMap<(String, String), i64>` on `RuntimeInner` (seeded lazily once outside `inner.lock()` or from hydrated `s.messages` max `seq_order + 10`, incremented by `+ 10` in memory!) so `try_begin_turn`, `spawn_live_orchestrated_turn`, and `post_codex_da2_audit_card` **never** call `self.store.next_conversation_seq(...)` while holding `self.inner.lock()`!
   - **Drop nested locks before 16 MB file SHA-256 reads (`AUD-09`):** In `user_grant_scope_and_rerun_blocked_step` (`runtime/mod.rs:4109`) and `arbitrate_post_block_step_with_codex` (`11351`), clone `recorded` / `candidate` paths and `workspace_path`, **drop `self.inner.lock()`**, run `check_hard_da4_prohibition` and `compute_referenced_workspace_file_sha256` with **zero locks held**, and then briefly lock `dyn_arc.lock()` to insert the verified grants!
   - **Move SQLite writes outside `self.inner.lock()` (`AUD-08`):** Audit `step_next_orchestration_internal`, `cleanup_finished_and_draft_tasks`, `bind_and_connect_existing_session`, and governance approval methods so `self.store.*` is always called **after** `drop(g)` (outside `self.inner.lock()`)! Also pre-compute `compute_target_files_digest_manifest` before locking `self.inner` in `dispatch_orchestrated_operation_atomic` (`6794`) and run `self.store.persist_dispatch_intent_atomic` outside `self.inner.lock()` (with clean in-memory rollback on `Err`)!

2. **60fps `AtomicBool` UI Event-Loop Coalescing & Plan Cache (`AUD-13`):**
   - **Coalesced UI Sync (`v2/src/main.rs:5980`):**
     - Instead of cloning and queueing 100 full `RuntimeSnapshot` closures into `slint::invoke_from_event_loop` per second during fast token streaming:
       - Share `latest_emitted_snap: Arc<Mutex<Option<RuntimeSnapshot>>>` and `ui_sync_queued: Arc<AtomicBool>`.
       - Inside `RuntimeManager::new`'s `on_update` callback:
         1. Run `nt.lock().unwrap().observe(&snap)` (or store pending notifications in a small `Vec<AppNotificationEvent>` protected by mutex so **zero** milestone toast/chime events are ever missed when coalescing intermediate snapshots!).
         2. Store `*latest_emitted_snap.lock().unwrap() = Some(snap);`.
         3. Only if `ui_sync_queued.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst).is_ok()`, call `slint::invoke_from_event_loop(...)`!
         4. Inside the event-loop closure: set `ui_sync_queued.store(false, Ordering::SeqCst)`, take `latest_emitted_snap.lock().unwrap().take()`, run `sync_runtime_projection`, and drain any queued notification events! (If another snapshot arrived right as `store(false)` ran, re-check once).
       - Result: 150 `TextDelta` tokens/sec coalesce cleanly into **1 UI update per Slint frame (~60fps)** with zero notification loss and zero stale frames!
   - **Cached `extract_plan_from_markdown` (`v2/src/main.rs`):**
     - Add a `plan_cache: HashMap<(u64, usize, String), (String, Option<WorkflowPlanProposal>)>` inside `MarkdownRenderCache` (keyed by `(message_id, raw_body.len(), workspace_path)`) for completed (`!m.streaming`) Codex messages so `extract_plan_from_markdown` (and its `paths_within_workspace` canonicalization!) runs **at most once** per completed Codex message instead of re-running on every token delta of subsequent turns!
   - **Skip Inactive-Page Heavy Projections During Active Streaming (`v2/src/main.rs`):**
     - Inside `sync_runtime_projection`: determine `let any_streaming = SlotId::ALL.iter().any(|&s| snap.slot(s).operation_state == SlotOperationState::Sending);` and `let active_page = ui.get_active_page();`.
     - When `any_streaming` is `true`, always update global shell indicators (Header status/controls, Sidebar quotas & pending counts, StatusBar, Right Inspector active summary) and the currently visible `active_page`, while skipping redundant heavy `VecModel` rebuilds for invisible pages (e.g. skip rebuilding `SettingsPage` summary lines & `AgentsPage` 15-row governance rule/approval tables on every token delta when `active_page == 0`, rebuilding them immediately on turn completion or tab switch)!

---

## 3. Required Stage 4B Automated Regression Tests

Add deterministic unit/integration tests verifying:
1. **`stage4b_persistent_sqlite_connection_handles_concurrent_multithread_writes_and_o1_journal_prune`:**
   - Spawns 8 concurrent OS threads hammering a shared `StateStore` (`append_journal`, `set_app_setting`, `upsert_conversation_message`, `load_app_settings`) simultaneously: verifies **zero deadlocks, zero `SQLITE_BUSY` failures, zero self-reentrant mutex hangs**, and exact $O(1)$ `slot_journal` cap retention (`max_retained_journal_rows`).
2. **`stage4b_plan_extraction_cache_and_zero_disk_ui_projection_preserve_fast_accept_and_coalescing`:**
   - Verifies `MarkdownRenderCache` caches `extract_plan_from_markdown` hits deterministically (invalidating cleanly when `body.len()` or `workspace_path` changes), verifies `refresh_cached_workspace_fs_info` accurately populates `cached_fs` (`gitignore_status`, `exported_plan_folders_count`, `active_is_git_repo`, `ready_target_task_ids`) so `can_fast_accept_verified_task` and `sync_window_projection` require **zero** live `std::fs` syscalls during UI rendering, and verifies `NotificationTracker` + coalesced snapshot delivery never drops a completion notification when rapid streaming snapshots coalesce!

---

## 4. Guardrails
- Zero modifications to `v2/Cargo.toml`, `v2/Cargo.lock`, V1 `crates/`, operational `AGENTS.md` / `.antigravity` / skill files, or `%LOCALAPPDATA%\BridgeV2\state\bridge-v2.sqlite`.
- No mutating Git commands, no GUI window launches/screenshots, no `Stop-Process` on `bridge-v2.exe`.
- Preserve the Stage 3.7 embedded `square.jpg` PE `.exe` & window icon.
- Run `cargo test` (`121+` passed, `0` failed, `0` warnings) and `powershell -ExecutionPolicy Bypass -File scripts/build-portable-release.ps1` inside `v2/`.
