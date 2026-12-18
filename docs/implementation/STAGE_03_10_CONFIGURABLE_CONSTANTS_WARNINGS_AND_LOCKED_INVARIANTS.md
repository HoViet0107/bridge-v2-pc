# Bridge V2 — Stage 3.10: Durable User-Configurable Runtime Constants, Dynamic Risk Warnings & Strictly Locked Safety Invariants

## 1. Objective & Product Authority Directive

The Product Authority approved the `3,600`-byte evidence handover default and authorized a comprehensive Settings upgrade across Bridge V2:
1. **Expose `evidence_handover_max_bytes` (default `3600`) in `Cài đặt` (`Settings`) as a user-editable numeric input**, persisted durably in SQLite (`%LOCALAPPDATA%\BridgeV2\state\bridge-v2.sqlite`) so closing and reopening the app **never** resets user customizations.
2. **Audit and expose all genuinely tunable operational constants across Bridge V2** (handoff byte limit, reassessment consecutive-failure threshold, shared `5 / 5 / 3 / 3 / 2` execution budget limits + 1-click consumed-counter reset, AGY sidecar translator idle timeout, corner toast display duration, and operational `slot_journal` retention row cap) with durable SQLite persistence and `Khôi phục mặc định` (`Reset to Default`) restoration.
3. **Display clear, contextual Vietnamese/English risk warnings whenever a tunable constant is changed from its safe default** (explaining token burn, truncation blindness, loop risk, or DB size trade-offs) and clamp out-of-range/invalid inputs safely.
4. **Strictly block and lock all mandatory architectural & security invariants** (5 Persistent Agent Slots, `Codex` Chief Technical Authority & mandatory final review, Single-Writer sequential workspace lock, Separation of Duties / Blind-First Independent Verification, NTFS canonical workspace containment, `DA4` secret/git/rule-file isolation `DEC-144`, `allow_once` non-unlimited scope, and `OUTCOME_UNKNOWN` zero-blind-replay crash recovery).

---

## 2. Complete Classification of Bridge V2 Constants

### A. User-Configurable Operational Constants (Persisted in SQLite `app_settings` & `shared_budgets`)

| Key / Constant | Default | Safe Clamped Range | Settings Location | Warning Shown When Modified From Default |
|---|---|---|---|---|
| **`evidence_handover_max_bytes`** *(Ngưỡng bàn giao bằng chứng giữa các bước)* | **`3600`** bytes | `600 ..= 24000` bytes | `3: Quy trình` (`Workflow`) & `8: Nâng cao` (`Advanced`) | **If `< 1800` B:** *"⚠️ Cảnh báo: Đặt dưới 1.800 bytes có thể làm cắt bớt chi tiết báo cáo kiểm chứng/thực thi, dễ khiến Codex hoặc bước sau thiếu dữ liệu và yêu cầu sửa đổi (REVISE) thừa."*<br>**If `> 6000` B:** *"⚠️ Cảnh báo: Đặt trên 6.000 bytes giúp giữ trọn báo cáo rất dài nhưng sẽ làm tăng lượng token tiêu thụ ở mọi bước bàn giao tiếp theo trong quy trình."*<br>**If changed within `1800..=6000` (e.g. `4500`):** *"ℹ️ Đã đổi khỏi mặc định (3.600 bytes): Giá trị cao hơn giữ nhiều chi tiết hơn nhưng tốn thêm token; giá trị thấp hơn tiết kiệm token hơn."* *(Proportional scaling: `head_cap = (max * 62 / 100)`, `tail_cap = (max * 31 / 100)` when `normalized.len() > max`)*. |
| **`reassessment_failure_threshold`** *(Số lần sửa đổi thất bại liên tiếp trước khi tạm dừng Tái đánh giá)* | **`2`** lần | `1 ..= 6` lần | `3: Quy trình` (`Workflow`) & `6: Thực thi` (`Execution`) | **If `> 2`:** *"⚠️ Cảnh báo: Tăng ngưỡng trên 2 lần liên tiếp có thể khiến Agent tự chạy lặp lại hướng sửa sai nhiều vòng, gây tốn quota token trước khi tạm dừng báo cho bạn."*<br>**If `== 1`:** *"ℹ️ Cảnh báo: Đặt bằng 1 sẽ bắt buộc dừng chờ bạn xác nhận Tái đánh giá ngay sau lần yêu cầu sửa đầu tiên (an toàn tối đa nhưng giảm tính tự động)."* |
| **5 Shared Execution Budget Limits (`shared_budgets.max_limit`)**:<br>1. `planning_revision` (`Sửa kế hoạch`)<br>2. `implementation_revision` (`Sửa thực thi`)<br>3. `dynamic_replanning` (`Lập lại kế hoạch`)<br>4. `transport_retry` (`Thử lại kết nối`)<br>5. `reassessment` (`Tái đánh giá`) | **`5 / 5 / 3 / 3 / 2`** | `1 ..= 50` per counter *(never `0` or unlimited!)* | `6: Thực thi` (`Execution`) + `Đặt lại bộ đếm đã dùng về 0` (`Reset Used Counters`) when Idle | **If any limit `> default`:** *"⚠️ Cảnh báo: Nâng trần ngân sách cao hơn mặc định (5/5/3/3/2) cho phép chạy nhiều quy trình dài hơi hơn nhưng giảm rào chắn chống đốt cạn quota 5h/tuần nếu quy trình gặp vòng lặp lỗi."*<br>**If any limit `< default`:** *"ℹ️ Cảnh báo: Hạ trần ngân sách thấp hơn mặc định (5/5/3/3/2) có thể khiến quy trình dừng sớm do chạm trần trước khi hoàn tất sửa đổi."* |
| **`translator_idle_timeout_secs`** *(Thời gian tự tắt phiên dịch Tiếng Việt ngầm khi rảnh)* | **`180`** giây | `30 ..= 1800` giây | `0: Tổng quan` (`General`) & `8: Nâng cao` (`Advanced`) | **If `> 300` s:** *"⚠️ Cảnh báo: Giữ tiến trình dịch ngầm sống lâu hơn 300 giây giúp bấm Dịch TV tức thì nhưng sẽ chiếm RAM nền lâu hơn khi không sử dụng."*<br>**If `< 60` s:** *"ℹ️ Cảnh báo: Đặt dưới 60 giây tiết kiệm RAM tối đa nhưng mỗi lần bấm Dịch TV cách quãng sẽ mất thêm vài giây khởi động lại tiến trình ngầm."* |
| **`toast_duration_secs`** *(Thời gian hiển thị thẻ thông báo góc phải màn hình)* | **`6`** giây | `2 ..= 30` giây | `0: Tổng quan` (`General`) | **If `> 12` s:** *"ℹ️ Lưu ý: Thẻ thông báo góc màn hình sẽ hiển thị lâu hơn mặc định (6 giây) trước khi tự đóng."*<br>**If `< 4` s:** *"⚠️ Cảnh báo: Thời gian hiện dưới 4 giây khá nhanh, bạn có thể bỏ lỡ thông báo khi quy trình dừng chờ duyệt."* |
| **`max_retained_journal_rows`** *(Giới hạn số dòng nhật ký vận hành `slot_journal` giữ lại trong SQLite)* | **`2000`** dòng | `200 ..= 20000` dòng | `8: Nâng cao` (`Advanced`) | **If `> 5000`:** *"⚠️ Cảnh báo: Giữ trên 5.000 dòng nhật ký giúp tra cứu lịch sử vận hành rất sâu nhưng sẽ làm tệp SQLite lớn hơn và tăng nhẹ thời gian dọn dẹp."*<br>**If `< 500`:** *"⚠️ Cảnh báo: Giữ dưới 500 dòng nhật ký sẽ xóa nhanh các log vận hành cũ khi chạy chuỗi nhiều tác vụ."* |

---

### B. Strictly Non-Overridable Mandatory Safety Invariants (Blocked & Marked Locked in UI & Rust)

These invariants **cannot** be weakened or overridden via `update_app_setting` or UI controls (`update_app_setting` explicitly rejects any attempt to set locked invariant keys with a clear governance block error, and `SettingsPage` displays them in a dedicated locked transparency card / `GovernanceLockTag`):
1. **5 Fixed Persistent Agent Slots (`PAS01–PAS05`):** `Codex`, `Hydrogen` (`gemini-4-hydrogen`), `Neon` (`gemini-4-neon`), `Carbon` (`gemini-4-carbon`), `Flexible` (mandatory context clear).
2. **`Slot 1 · Codex` Chief Technical Authority (`DDS-P25`):** Mandatory final technical review & planning authority; no automatic model fallback (`DEC-023`).
3. **Single-Writer & Global Sequential Execution (`GOV-G05`, `RT-R31`):** At most `1` active `ExclusiveWriter` and `1` active turn at a time.
4. **Separation of Duties & Blind-First Independent Verification (`HG-04`, `CAP-P15`):** Author slot/session can never self-verify its own edits; Executor self-report prose is withheld during Blind-First verification.
5. **Bounded Approvals Only (`GOV-G02`):** `Once / Assignment / Task / Workflow` only — unlimited `"allow_always"` is permanently prohibited (`1..=50` finite budget cap enforced).
6. **Workspace Containment & `DA4` Hard Prohibitions (`GOV-G04`, `GOV-G06`, `DEC-144`):** Canonical NTFS containment, `.env`/secret/`.git` protection, no AI `git commit/push/reset`, and 100% operational `AGENTS.md`/rule isolation.
7. **Deterministic Crash Recovery (`OUTCOME_UNKNOWN`):** Zero blind auto-replay of interrupted turns on startup, and manual `Pause` always stays paused across restarts.

---

## 3. Exact Implementation Requirements

### 3.1 Storage & Persistence (`v2/src/storage/mod.rs`)
1. Extend `AppSettingsRecord` (`v2/src/storage/mod.rs:61–107`) with the 5 new numeric tunable fields (all backward-compatible via `app_settings` key-value rows — **no destructive schema reset, works seamlessly on existing `schema v9` user databases!**):
   - `pub evidence_handover_max_bytes: usize` (default `3_600`, clamped `600..=24_000`)
   - `pub reassessment_failure_threshold: u32` (default `2`, clamped `1..=6`)
   - `pub translator_idle_timeout_secs: u64` (default `180`, clamped `30..=1_800`)
   - `pub toast_duration_secs: u64` (default `6`, clamped `2..=30`)
   - `pub max_retained_journal_rows: usize` (default `2_000`, clamped `200..=20_000`)
2. Add clamping helpers (`clamp_evidence_handover_bytes`, `clamp_reassessment_threshold`, `clamp_translator_timeout_secs`, `clamp_toast_duration_secs`, `clamp_max_journal_rows`, `clamp_shared_budget_limit(limit: i32) -> i32` in `1..=50`).
3. Update `ensure_schema` (`default_kv`), `load_app_settings`, `set_app_setting` (normalizing/clamping numeric values before SQLite `INSERT ... ON CONFLICT(key) DO UPDATE` so partial typing or out-of-bounds numbers never corrupt SQLite!), `save_app_settings`, and `reset_app_settings_to_default`.
4. Use `rec.max_retained_journal_rows` in `prune_slot_journal` / `cleanup_finished_and_draft_tasks` / `append_journal` (via loaded setting or `prune_slot_journal(limit)`), while keeping `pub const DEFAULT_MAX_RETAINED_JOURNAL_ROWS: usize = 2000`.
5. Add SQLite budget-limit persistence methods on `StateStore`:
   - `pub fn update_budget_limit(&self, budget_key: &str, max_limit: i32) -> Result<(), String>` (clamped `1..=50`, updates `shared_budgets.max_limit` durably so restarting Bridge V2 preserves custom budget limits — note `ensure_schema` already uses `INSERT OR IGNORE INTO shared_budgets`, so custom `max_limit` values survive every restart!).
   - `pub fn reset_shared_budget_limits_to_default(&self) -> Result<Vec<PersistedBudgetRecord>, String>` (restores `max_limit` to `5, 5, 3, 3, 2` while preserving `used` unless explicitly reset).
   - `pub fn reset_shared_budgets_used_counters(&self) -> Result<Vec<PersistedBudgetRecord>, String>` (resets `used = 0` across the 5 shared budgets when `Idle` with zero active reservations).

### 3.2 Runtime Enforcement & Non-Overridable Invariant Guard (`v2/src/runtime/mod.rs`, `v2/src/runtime/translator.rs`, `v2/src/orchestration/mod.rs`)
1. **Dynamic Evidence Handover Cap (`v2/src/runtime/mod.rs`):**
   - Add `pub fn build_structured_operation_evidence_summary_with_cap(final_body: &str, op_id: &str, end_kind: TurnEndKind, max_bytes: usize) -> String`:
     - Clamp `max_bytes` to `600..=24_000`.
     - Dynamically scale `head_cap = (cap * 62) / 100` and `tail_cap = (cap * 31) / 100` (leaving ~7% + heading index budget) so any user-chosen cap (`1200`, `3600`, `8000`, `16000`, etc.) preserves Head + Middle Section Headings + Tail + `VERDICT:` cleanly!
     - Keep `build_structured_operation_evidence_summary(final_body, op_id, end_kind)` calling `build_structured_operation_evidence_summary_with_cap(..., MAX_EVIDENCE_SUMMARY_BYTES)` (`3_600`) for backward compatibility.
     - In `spawn_live_orchestrated_turn` (`v2/src/runtime/mod.rs:8948`), read `let max_ev_bytes = ctx.inner.lock().unwrap().snapshot.app_settings.evidence_handover_max_bytes;` and call `build_structured_operation_evidence_summary_with_cap(&final_body, &op_id, outcome.end_kind, max_ev_bytes)`!
2. **Dynamic Reassessment Failure Threshold (`v2/src/orchestration/mod.rs`, `v2/src/runtime/mod.rs`):**
   - Add `pub fn record_revision_failure_with_threshold(&mut self, task_id: &str, reason: &str, threshold: u32) -> Option<OrchestratedTask>` (clamped `1..=6`), and have `record_revision_failure` call it with default `2`.
   - In `finalize_orchestrated_operation` (`v2/src/runtime/mod.rs:7426` & `7463`), pass `g.snapshot.app_settings.reassessment_failure_threshold` into `record_revision_failure_with_threshold`!
   - Also update the `reassessment` banner text in `v2/src/main.rs` to show the actual `task.consecutive_revision_failures` count (`"{} lần yêu cầu sửa liên tiếp"` instead of hardcoded `"2"`).
3. **Dynamic Translator Sidecar Idle Timeout (`v2/src/runtime/translator.rs`, `v2/src/runtime/mod.rs`):**
   - Allow `SidecarTranslator` to update or read `idle_timeout_secs` via an `AtomicU64` (initialized to `180`, updated whenever `app_settings.translator_idle_timeout_secs` loads or changes!).
4. **Dynamic Shared Budget Limit Update & Counter Reset (`v2/src/runtime/mod.rs`):**
   - `pub fn update_shared_budget_limit(&self, budget_key: &str, raw_limit: i32) -> Result<PersistedBudgetRecord, String>` (validates known key among the 5 budgets, clamps `1..=50`, persists to SQLite `shared_budgets`, updates `g.snapshot.budgets`, records event `"CFG-BUDGET-LIMIT"`, emits snapshot).
   - `pub fn reset_shared_budgets_used(&self) -> Result<(), String>` (only allowed when `Idle` with `active_operations() == 0` and no `Reserved` budget reservations; resets `used = 0` in SQLite and memory, records `"CFG-BUDGET-RESET"`, emits snapshot).
   - In `RuntimeManager::reset_app_settings_to_default`, also restore the 5 `shared_budgets` `max_limit` values back to `5 / 5 / 3 / 3 / 2`!
5. **Hard Guard Blocking Locked Safety Invariant Keys (`v2/src/runtime/mod.rs`):**
   - Add `pub fn is_locked_invariant_setting_key(key: &str) -> bool` matching keys like `"single_writer_concurrency"`, `"independent_verifier_sod"`, `"codex_final_review_mandatory"`, `"workspace_path_containment"`, `"operational_rule_file_isolation"`, `"allow_always_permissions"`, `"blind_crash_auto_replay"`, `"fixed_five_agent_roster"`.
   - If `RuntimeManager::update_app_setting` is called with a locked invariant key, immediately return `Err` (`"Hằng số an toàn bắt buộc '...' đã bị khóa bởi kiến trúc Quản trị Bridge V2 và không thể thay đổi."`) without writing to SQLite!

### 3.3 Settings UI Inputs, Live Risk Warning Banner & Toast Duration (`v2/ui/pages/settings.slint`, `v2/ui/app.slint`, `v2/src/main.rs`)
1. **Dynamic Toast Duration (`v2/src/main.rs`):**
   - Replace hardcoded `Duration::from_secs(6)` in `trigger_app_notification` with `Duration::from_secs(settings.toast_duration_secs.clamp(2, 30))`.
2. **Contextual Risk Warning Banner on `SettingsPage` (`v2/ui/pages/settings.slint`, `v2/src/main.rs`):**
   - Add `in property <string> warning-text: "";` on `SettingsPage` (`settings-warning-text` on `MainWindow`).
   - Compute `build_tunable_constants_warning(snap: &RuntimeSnapshot, vi: bool) -> String`:
     - Inspects all tunable constants (`evidence_handover_max_bytes`, `reassessment_failure_threshold`, `shared_budgets` limits vs `5/5/3/3/2`, `translator_idle_timeout_secs`, `toast_duration_secs`, `max_retained_journal_rows`) plus any immediate edit warning.
     - Whenever **any** tunable constant differs from its approved safe default (or when the user just edited one, or typed an out-of-range value that got clamped to `[min..max]`), renders a prominent **Amber Warning Card** (`Theme.status-amber-bg` / `Theme.status-amber-border` with `alert` icon) at the top of `SettingsPage` (and inline hint under the edited card) clearly explaining **what changed from default and what potential trade-off / risk can occur**!
3. **Clean Numeric Inputs + `Áp dụng` / Commit Handling (`v2/ui/pages/settings.slint`):**
   - Important UX detail: Do **NOT** clamp mid-keystroke while the user is typing `"3600"` (e.g. typing `"3"` must not immediately jump to `"600"` on `edited`!).
   - Bind `LineEdit` text properties cleanly and apply/save on `accepted` (pressing Enter), on clicking the adjacent compact **`Áp dụng`** (`Apply`) button on that row, AND when clicking **`✓ Lưu thay đổi`** (`Save Changes`) at the bottom bar! Also sync the text fields cleanly from `snap.app_settings` when switching categories, resetting defaults, or opening the app.
   - Where each tunable constant appears in `SettingsPage`:
     - **`0: Tổng quan` (`General`):**
       - `Thời gian hiện thông báo góc phải (giây)` (`toast_duration_secs`, default `6`, range `2–30s`).
       - `Thời gian tự tắt phiên dịch Tiếng Việt ngầm (giây)` (`translator_idle_timeout_secs`, default `180`, range `30–1800s`).
     - **`3: Quy trình` (`Workflow`):**
       - New card **`Ngưỡng Bàn giao Bằng chứng & Tái đánh giá (Tùy chỉnh bền vững)`**:
         - `Ngưỡng bàn giao bằng chứng giữa các bước (bytes)` (`evidence_handover_max_bytes`, default `3600`, range `600–24000`, kèm gợi ý rõ: *"Mặc định 3600 bytes (~850 token). Báo cáo gốc trong khung chat luôn lưu đủ 100%; ngưỡng này chỉ áp dụng cho phần tóm tắt đính kèm tự động sang bước kế tiếp."*).
         - `Số lần sửa đổi liên tiếp trước khi tạm dừng Tái đánh giá` (`reassessment_failure_threshold`, default `2`, range `1–6`).
     - **`6: Thực thi` (`Execution`):**
       - Upgrade **`Ngân sách thực thi dùng chung`** (`Shared Execution Budgets`):
         - Allow editing `max_limit` (`1..=50`, default `5 / 5 / 3 / 3 / 2`) for each of the 5 shared budget counters (`Sửa kế hoạch`, `Sửa thực thi`, `Lập lại kế hoạch`, `Thử lại kết nối`, `Tái đánh giá`) with compact numeric `LineEdit` + `Áp dụng`, plus a **`↺ Đặt lại số lần đã dùng về 0`** (`Reset Used to 0`, enabled when Idle) button and **`Khôi phục trần 5/5/3/3/2`**!
     - **`8: Nâng cao` (`Advanced`):**
       - **`Bảng tổng hợp Hằng số Vận hành & Hằng số Bắt buộc Khóa cứng`**:
         - Shows quick numeric inputs for `evidence_handover_max_bytes` (`3600`), `max_retained_journal_rows` (`2000`, range `200–20000`), and `translator_idle_timeout_secs` (`180`), AND lists the **Locked Mandatory Safety Constants** (`Khóa cứng · Không thể thay đổi`: Single-Writer `= 1`, 5 Persistent Slots, Mandatory SoD & Codex Review, Canonical NTFS Containment, `DEC-144` Rule Isolation, Finite `allow_once` Scope, `OUTCOME_UNKNOWN` Crash Recovery) with disabled/locked badges so the user clearly sees which constants are customizable vs permanently locked!
4. **Update Right-Column `Cấu hình hiện tại` (`build_settings_summary_lines` in `v2/src/main.rs`):**
   - Display live `Bàn giao bằng chứng: {evidence_handover_max_bytes} B`, `Ngưỡng tái đánh giá: {reassessment_failure_threshold} lần`, live dynamic budget limits `{b0}/{b1}/{b2}/{b3}/{b4}` (instead of hardcoded `"5 / 5 / 3 / 3 / 2"` string!), `Thông báo góc: {toast_duration_secs}s`, `Tự tắt dịch ngầm: {translator_idle_timeout_secs}s`, and `Giới hạn nhật ký: {max_retained_journal_rows} dòng`.

---

## 4. Required Automated Tests

1. **`stage310_tunable_constants_persist_across_restart_clamp_bounds_and_emit_risk_warnings`:**
   - Open a temp `StateStore`, customize `evidence_handover_max_bytes = 7200`, `reassessment_failure_threshold = 3`, `translator_idle_timeout_secs = 420`, `toast_duration_secs = 10`, `max_retained_journal_rows = 6000`, and `shared_budgets` (`implementation_revision` limit `= 12`).
   - Close and reopen `StateStore` + `RuntimeManager` from disk (simulating full app close & restart): verify **100% of customized constants and custom budget limits survive restart without reverting to defaults**!
   - Verify out-of-bounds values (e.g. `evidence_handover_max_bytes = 50` -> `600`, `999999` -> `24000`, budget limit `0` -> `1`, `999` -> `50`) clamp deterministically, and `build_tunable_constants_warning` returns explicit Vietnamese risk warnings explaining token/loop/truncation trade-offs (and returns empty `""` after `reset_app_settings_to_default` restores `3600`, `2`, `180`, `6`, `2000`, and `5/5/3/3/2`).
2. **`stage310_dynamic_handover_cap_reassessment_threshold_and_locked_invariants_enforced`:**
   - Verify `build_structured_operation_evidence_summary_with_cap` respects a custom user setting of `6,000` bytes (preserving a `5,200`-byte `Carbon` report 100% intact without middle condensation!) while condensing at `1,200` bytes with Head + Headings + Tail + `VERDICT:`.
   - Verify `reassessment_failure_threshold = 3` allows 2 consecutive revision requests without triggering `reassessment_required` and triggers `reassessment_required = true` on the 3rd consecutive failure.
   - Verify `RuntimeManager::update_app_setting` strictly rejects locked safety invariant keys (`"single_writer_concurrency"`, `"independent_verifier_sod"`, `"allow_always_permissions"`, `"operational_rule_file_isolation"`) with an explicit error.

---

## 5. Guardrails
- Zero modifications to `v2/Cargo.toml`, `v2/Cargo.lock`, V1 `crates/`, operational `AGENTS.md` / `.antigravity` / skill files, or `%LOCALAPPDATA%\BridgeV2\state\bridge-v2.sqlite`.
- No mutating Git commands, no GUI window launches/screenshots, no `Stop-Process` on `bridge-v2.exe`.
- Preserve the Stage 3.7 embedded `square.jpg` PE `.exe` & window icon.
- Run `cargo test` (`0` warnings, all `116+` tests passing) and `powershell -ExecutionPolicy Bypass -File scripts/build-portable-release.ps1` inside `v2/`.
