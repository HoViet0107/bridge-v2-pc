# STAGE 3.4 — STRICT GEMINI 4 MODEL LOCK (`HYDROGEN / NEON / CARBON`), ORCHESTRATOR EXCLUSION & NEW-SESSION SLOT/MODEL NAMING

- **Author:** Carbon (External Development Coordinator & Technical Reviewer)
- **Assignee:** Neon (Implementation Executor)
- **Project Root:** `C:\Users\ADMIN\Videos\window-app\auto-vidisub\.future\codex-agy-bridge`
- **Implementation Root:** `v2/`

---

## 0. Verified Native AGY ACP Ground Truth

Live read-only probing of `agy acp` (`v1.5.30`) confirmed:
1. `agy acp` `configOptions -> model` returns 6 models:
   - **Genuine Gemini 4 models (with full `thought_level`: `low`, `medium`, `high`, `xhigh`):**
     - `"gemini-4-hydrogen"` (`Gemini 4 Hydrogen`)
     - `"gemini-4-neon"` (`Gemini 4 Neon`)
     - `"gemini-4-carbon"` (`Gemini 4 Carbon` — `low`, `medium`, `high`)
   - **Internal Orchestrator models (NO `thought_level` option, MUST NEVER BE SELECTED by Bridge V2):**
     - `"gemini-pro-orchestrator-neon"` (`Orchestrator (Neon)`)
     - `"gemini-pro-orchestrator"` (`Orchestrator (Carbon)`)
     - `"gemini-pro-orchestrator-argon"` (`Orchestrator (Argon)`)
2. Previously, `resolve_agy_model_capability` (`v2/src/orchestration/plan.rs:404–418`) searched for `"pro"` on `"strong"` (`CX3`/`CX4`) steps, accidentally matching `"gemini-pro-orchestrator-neon"` and switching `Neon` (and potentially `Carbon`/`Hydrogen`/`Flexible`) onto `Orchestrator (Neon)`!
3. `agy acp` supports live model switching on both existing and newly created sessions via `session/set_config_option` (`configId: "model", value: "gemini-4-neon"`), which immediately restores `thought_level` (`low`/`medium`/`high`/`xhigh`).
4. `agy acp` does **not** expose a native `session/rename` or `session/set_title` RPC (`-32601 Method not found`). Therefore, new-session naming must be persisted durably in Bridge V2's SQLite `session_labels` table (plus best-effort non-fatal `thread/name/set` on Codex if supported) and projected consistently across `AgentsPage`, `InteractionPage`, `FavoriteSessions`, and `SessionPickerDialog`.

---

## 1. Hard Guardrails (Mandatory)

- Do **NOT** modify `v2/Cargo.toml`, `v2/Cargo.lock`, V1 `crates/`, Git history/index, or any `AGENTS.md` / `.antigravity` / skill files.
- Do **NOT** touch the user's live `%LOCALAPPDATA%\BridgeV2\state\bridge-v2.sqlite`!
- Do **NOT** launch any GUI windows, take screenshots, or call `Stop-Process`.

---

## 2. Required Implementation

### 2.1. Absolute Exclusion of `Orchestrator` Models & Strict Fixed-Slot Model Pinning (`v2/src/runtime/mod.rs`, `v2/src/orchestration/plan.rs`, `v2/src/runtime/translator.rs`)

1. **Helper `pub fn is_prohibited_agy_orchestrator_model(id_or_name: &str) -> bool`** (e.g. in `v2/src/adapters/mod.rs` or `v2/src/runtime/mod.rs`):
   - Returns `true` if `id_or_name.to_ascii_lowercase().contains("orchestrator")`.
2. **Strict `SlotId::allows_model(self, model_id: &str) -> bool` (`v2/src/runtime/mod.rs:168–185`):**
   - If `trimmed.is_empty()` -> `true`.
   - If `is_prohibited_agy_orchestrator_model(trimmed)` -> **`false` on ALL slots (including `Flexible`!)**.
   - For fixed AGY slots (`SlotId::Hydrogen`, `SlotId::Neon`, `SlotId::Carbon`):
     - Return `trimmed.eq_ignore_ascii_case(expected_fixed_model)` **strictly**! (`Hydrogen` ONLY allows `"gemini-4-hydrogen"`, `Neon` ONLY allows `"gemini-4-neon"`, `Carbon` ONLY allows `"gemini-4-carbon"`).
   - For `SlotId::Flexible`:
     - Allows non-orchestrator AGY models (`"gemini-4-hydrogen"`, `"gemini-4-neon"`, `"gemini-4-carbon"`, etc.).
3. **Strict Persisted Slot Hydration (`AgentSlotRuntimeView::from_persisted` in `v2/src/runtime/mod.rs:270–285`):**
   - For fixed AGY slots (`Hydrogen`, `Neon`, `Carbon`): **always** force `requested_model = expected_fixed_model.to_string()` (never allow an empty or stale `requested_model` from SQLite to weaken the fixed slot identity!).
   - For `SlotId::Flexible`: if persisted `requested_model` is empty or `is_prohibited_agy_orchestrator_model(&r.requested_model)`, default `requested_model` to `"gemini-4-neon".to_string()` so clicking **`+ Tạo phiên mới`** on `Flexible` also initializes cleanly on `Gemini 4 Neon` (never `Orchestrator`).
4. **Fix `resolve_agy_model_capability` (`v2/src/orchestration/plan.rs:372–424`):**
   - **Never** return any model where `is_prohibited_agy_orchestrator_model(&m.id)` or `is_prohibited_agy_orchestrator_model(&m.display_name)` is `true`!
   - **For fixed AGY slots (`SlotId::Hydrogen`, `SlotId::Neon`, `SlotId::Carbon`):**
     - **Always** return `slot_id.expected_fixed_model().map(ToString::to_string)` (if `available_models` is empty or contains that ID; even if `available_models` hasn't been populated yet, returning `Some(expected.to_string())` guarantees `conn.model_observed() != Some(expected)` triggers `conn.apply_model(expected)`!).
     - Fixed slots NEVER switch models across `CX1..CX4` (`fast`/`standard`/`strong`); they keep their exact model (`gemini-4-hydrogen` / `gemini-4-neon` / `gemini-4-carbon`) and vary only `thought_level` (`low` / `medium` / `high`)!
   - **For `SlotId::Flexible` (`Slot 5`):**
     - Filter `available_models` to `!is_prohibited_agy_orchestrator_model(&m.id) && !is_prohibited_agy_orchestrator_model(&m.display_name)`.
     - Add role/hint awareness:
       - If `hint` matches an allowed non-orchestrator model ID in `available_models`, return it.
       - If `hint` contains `"carbon"` or `"verify"` / `"review"`: prefer `"gemini-4-carbon"`.
       - Else if `tier` is `"fast" | "light" | "low"` (`CX1`): prefer `"gemini-4-hydrogen"` (or fast non-orchestrator model).
       - Else (`"standard" | "strong" | "pro" | "deep" | "high"`, `CX2..CX4`): prefer `"gemini-4-neon"`!
5. **Enforce Correct Model on Connect, `+ Tạo phiên mới`, Direct Chat, AND Orchestrated Turns (`v2/src/runtime/mod.rs` & `v2/src/adapters/agy.rs`):**
   - In `AgyConnection::connect`:
     - Both `existing == None` (`session/new` — **`+ Tạo phiên mới`**) and `existing == Some(sid)` (`session/load`) already run `if conn.model_observed.as_deref() != Some(req_model) { conn.apply_model(req_model).await }`.
     - Verify that `AgyConnection::apply_model` checks `self.available_models` case-insensitively and refreshes `self.model_observed`, `self.effort_observed`, and `self.available_efforts` from the `session/set_config_option` response! (Also note: when switching AWAY from `Orchestrator (Neon)` to `gemini-4-neon`, `session/set_config_option` returns the newly unlocked `thought_level` options `["low", "medium", "high", "xhigh"]` — make sure `self.available_efforts` updates cleanly even when `parsed.available_efforts` transitions from empty to non-empty!).
   - In `RuntimeManager::send_message` (Direct Free Chat on AGY slots):
     - Before `conn.send_message(...)`, check:
       - If `slot_id.expected_fixed_model()` is `Some(expected)` and `conn.model_observed() != Some(expected)`: call `let _ = conn.apply_model(expected).await;` and update `s.observed_model` / `s.available_efforts`!
       - If `slot_id == SlotId::Flexible` and `conn.model_observed().is_some_and(is_prohibited_agy_orchestrator_model)`: call `let _ = conn.apply_model("gemini-4-neon").await;` and update `s.observed_model`!
   - That guarantees **even if an existing bound session was previously stuck on `gemini-pro-orchestrator-neon`, reconnecting OR sending a chat OR retrying Step 2 immediately switches it back to `gemini-4-neon`, AND `+ Tạo phiên mới` creates a clean `gemini-4-*` session every single time!**
6. **Defense-in-depth in `pick_lightest_translator_model` (`v2/src/runtime/translator.rs`):**
   - Explicitly skip any `m` where `is_prohibited_agy_orchestrator_model(&m.id)` or `is_prohibited_agy_orchestrator_model(&m.display_name)`.

---

### 2.2. Clear Automatic Naming / Tagging When Creating a New Session (`+ Tạo phiên mới`) (`v2/src/storage/mod.rs`, `v2/src/runtime/mod.rs`, `v2/src/adapters/codex.rs`, `v2/src/main.rs`)

When the user clicks **`+ Tạo phiên mới`** (`create_new_session_for_slot`), label the new session clearly so the user always knows **which Model / Slot (or Flex)** it was created for:

1. **Additive SQLite Table `session_labels` (`v2/src/storage/mod.rs`, keeping `CURRENT_SCHEMA_VERSION = 9` intact via `CREATE TABLE IF NOT EXISTS`):**
   ```sql
   CREATE TABLE IF NOT EXISTS session_labels (
       provider TEXT NOT NULL,
       session_id TEXT NOT NULL,
       slot_tag TEXT NOT NULL DEFAULT '',
       initial_title TEXT NOT NULL DEFAULT '',
       created_at TEXT NOT NULL,
       PRIMARY KEY (provider, session_id)
   );
   ```
   - Add `SessionLabelRecord { provider, session_id, slot_tag, initial_title, created_at }` and `StateStore::upsert_session_label` / `StateStore::load_session_labels() -> Result<HashMap<(String, String), SessionLabelRecord>, String>`.
   - Store `pub session_labels: HashMap<(String, String), SessionLabelRecord>` on `RuntimeSnapshot` (hydrated at `RuntimeManager::new`).

2. **Fix Old-Title Carryover & Generate Crisp Slot/Model Label on `+ Tạo phiên mới` (`v2/src/runtime/mod.rs`):**
   - In `create_new_session_for_slot`:
     - Clear `s.selected_session_title.clear();` (fixes the bug where the previous session's title lingered during/after new session creation!).
   - When `spawn_slot_connect` finishes with `target_session_id.is_none()` (i.e. brand-new session created via `+ Tạo phiên mới`!):
     - Determine active project short name (from `selected_project` in `g.snapshot.registered_projects`, e.g. `"auto-vidisub"`, fallback workspace folder basename) and local timestamp `chrono::Local::now().format("%d/%m %H:%M")`.
     - Build `slot_tag` and `initial_title`:
       - `SlotId::Codex` -> `slot_tag = "[Codex]"`, `initial_title = format!("[Codex · Sol] {} · {}", proj_name, stamp)`
       - `SlotId::Hydrogen` -> `slot_tag = "[Hydrogen]"`, `initial_title = format!("[Hydrogen · Gemini 4] {} · {}", proj_name, stamp)`
       - `SlotId::Neon` -> `slot_tag = "[Neon]"`, `initial_title = format!("[Neon · Gemini 4] {} · {}", proj_name, stamp)`
       - `SlotId::Carbon` -> `slot_tag = "[Carbon]"`, `initial_title = format!("[Carbon · Gemini 4] {} · {}", proj_name, stamp)`
       - `SlotId::Flexible` -> `slot_tag = "[Flex]"`, `initial_title = format!("[Flex · AGY] {} · {}", proj_name, stamp)`
     - Persist `SessionLabelRecord` into `store.upsert_session_label(...)` and `g.snapshot.session_labels`.
     - Set `s.selected_session_title = initial_title.clone()`.
     - Also insert/update a `SessionSummary` at index `0` of `g.snapshot.agy_env.discovered_sessions` (or `codex_env.discovered_sessions`) with `name: Some(initial_title.clone())`, `cwd: Some(cwd.clone())`, `updated_at: Some("Just now".into())` so opening `Chọn phiên (Session Picker)` immediately shows the newly created session at the top of `Gần đây (Recent)`!
     - On `CodexConnection` (`v2/src/adapters/codex.rs`), when `existing_thread_id.is_none()`, optionally attempt a best-effort 2-second `proc.call("thread/name/set", json!({ "threadId": tid, "name": initial_title }))` (ignoring any error if the CLI version doesn't implement `thread/name/set`) so Codex CLI/Desktop also gets the clean name when supported!

3. **Smart Display Formatting Helper `format_labeled_session_title` (`v2/src/runtime/mod.rs` & `v2/src/main.rs`):**
   - Write a pure helper `pub fn format_session_title_with_label(raw_native_title: Option<&str>, session_id: &str, label: Option<&SessionLabelRecord>) -> String`:
     - Let `native_clean = raw_native_title.map(str::trim).filter(|t| !t.is_empty() && !is_placeholder_session_title(t))`.
     - Match `(native_clean, label)`:
       - `(None, Some(lbl))` -> `lbl.initial_title.clone()` (e.g. `"[Neon · Gemini 4] auto-vidisub · 13/12 17:20"` — crystal clear right after `+ Tạo phiên mới` before any prompt is sent!)
       - `(Some(nt), Some(lbl))` -> if `nt.starts_with('[')` { `nt.to_string()` } else { `format!("{} {}", lbl.slot_tag, nt)` } (e.g. `"[Neon] Xác minh đường xuất ShotBuilder"` or `"[Flex] ..."` — preserves both the Slot/Flex identity AND the real conversation topic!)
       - `(Some(nt), None)` -> `nt.to_string()`
       - `(None, None)` -> `format!("Untitled ({})", short_id(session_id))`
   - Use `format_session_title_with_label` in:
     - `build_picker_projection` (`v2/src/main.rs`) for `SessionPickerDialog` rows!
     - `refresh_sessions` / `detect_runtimes` (`v2/src/runtime/mod.rs:1659, 1911, 1948`) when updating `slot.selected_session_title` from discovered native titles (treat `lbl.initial_title` as upgradeable to `"[Neon] <native_topic>"` once the native session acquires a real topic title after the first message!).

---

## 3. Automated Tests & Portable Rebuild

Add unit/integration tests covering:
1. **`stage3_4_fixed_slots_lock_gemini4_models_and_ban_orchestrator_across_all_cx_tiers`:**
   - Feed the exact 6 live AGY models (`gemini-4-neon`, `gemini-4-carbon`, `gemini-4-hydrogen`, `gemini-pro-orchestrator-neon`, `gemini-pro-orchestrator`, `gemini-pro-orchestrator-argon`) into `SlotId::allows_model` and `resolve_agy_model_capability`:
     - Verify `SlotId::Hydrogen` ALWAYS resolves to `"gemini-4-hydrogen"` across `CX1`, `CX2`, `CX3`, `CX4` and `"strong"` / `"pro"` hints, and rejects `"gemini-pro-orchestrator-neon"` & `"gemini-4-neon"`.
     - Verify `SlotId::Neon` ALWAYS resolves to `"gemini-4-neon"` across `CX1..CX4` and `"strong"` / `"pro"` hints (NEVER `"gemini-pro-orchestrator-neon"`!).
     - Verify `SlotId::Carbon` ALWAYS resolves to `"gemini-4-carbon"` across `CX1..CX4` and `"strong"` / `"pro"` hints (NEVER `"gemini-pro-orchestrator-neon"` or `"gemini-pro-orchestrator"`!).
     - Verify `SlotId::Flexible` resolves `"fast"`/`CX1` -> `"gemini-4-hydrogen"`, `"standard"`/`"strong"`/`CX3` -> `"gemini-4-neon"`, `"verify"`/`"carbon"` -> `"gemini-4-carbon"`, and NEVER selects any `"orchestrator"` model!
2. **`stage3_4_new_session_labels_persist_and_format_slot_and_flex_identities`:**
   - Verify `SessionLabelRecord` round-trips in `StateStore` (`session_labels` table).
   - Verify `format_session_title_with_label` outputs `"[Neon · Gemini 4] auto-vidisub · ..."` before first prompt, upgrades to `"[Neon] Real Native Topic"` after native topic appears, and labels `Flexible` as `"[Flex · AGY] ..."` -> `"[Flex] Real Native Topic"`.

Run `cargo test` (`0` warnings, `0` failures), rebuild `v2/dist/Bridge-V2-0.2.0-windows-x64/` + `.zip` via `v2/scripts/build-portable-release.ps1`, update `IMPLEMENTATION_REPORT.md`, and report all modified files and new SHA-256 checksums.
