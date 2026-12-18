# BRIDGE V2 — STAGE 3.7 IMPLEMENTATION SPECIFICATION
## Fix `edit_file` `"Target"` Path False-Positive, Automatic Post-Turn `Codex (DA2)` Arbitration on `Zero-Change Gate` & Custom `.exe` / Window Application Icon

**Status:** Authorized by Product Authority (`2026-12-13`)
**Scope:**
1. Fix ACP `collect_paths_from_raw_input` false-positive on `edit_file` `"Target"` / `Edits` / `ReplacementChunks` text keys (`v2/src/adapters/agy.rs`) and fix `write_file(/)` classification in AGY ACP `Step_Generic`.
2. Automate `Codex (DA2)` arbitration when an orchestrated step ends in `OperationState::Blocked` due to `Zero-Change Gate` (or non-`DA4` tool permission block before `Codex` could review) under automatic execution modes (`APM03` `SelectedTaskExecution` / `APM04` `BoundedAutonomousExecution`), with a strict per-operation auto-arbitration guard (`max 1` automatic `approve_and_rerun` per operation so it can never loop infinitely!), plus clean non-duplicated Vietnamese banner text.
3. Convert `"C:\Users\ADMIN\Documents\1 - Basic\square.jpg"` (`1829×1829`) into high-DPI multi-resolution `v2/ui/assets/app-icon.ico` (`16, 24, 32, 48, 64, 128, 256` px) + `v2/ui/assets/app-icon-256.png`, embed it directly as the Windows PE executable icon resource (`IDI_ICON1`) on `bridge-v2.exe` via `v2/build.rs` + `rc.exe` (`zero` `Cargo.toml` changes!), and bind `icon: @image-url("assets/app-icon-256.png");` on `MainWindow` in `v2/ui/app.slint` so Windows File Explorer, Desktop shortcuts, Taskbar, and Alt+Tab all display the exact custom icon.

---

## 1. Fix 1 — `edit_file` `"Target"` & `Edits` False-Positive in `v2/src/adapters/agy.rs`

### 1.1. Exact Root Cause from Live Trajectory (`step 116` of `4f41e5c8.db`)
In AGY CLI `1.5.30`, `edit_file` sends:
```json
{
  "Path": "C:\\Users\\ADMIN\\Videos\\window-app\\auto-vidisub\\docs\\agents\\spec-windows-gpu-ocr-export-lock.md",
  "Edits": [
    {
      "Target": "| `node_modules/ffmpeg-static/ffmpeg.exe` ... |",
      "Replacement": "| `node_modules/ffmpeg-static/ffmpeg.exe` ... |"
    }
  ]
}
```
And in `step 116`, the internal tool display string was `"Editing spec-windows-gpu-ocr-export-lock.md"` / `"write_file(/)"`.
In `collect_paths_from_raw_input` (`v2/src/adapters/agy.rs:792`), `"target"` was included in `is_path_key`!
- Because `"Target".to_ascii_lowercase() == "target"`, `collect_paths_from_raw_input` treated every `"Target"` text block inside `Edits: [{ "Target": "...", "Replacement": "..." }]` (and single-edit `{ "Path": "...", "Target": "old code...", "Replacement": "new code..." }`) as a file path!
- Those Markdown/code paragraphs failed `paths_within_workspace` inside `check_hard_da4_prohibition`, triggering a false `[DA4 · GOV-G04]` hard-deny on legitimate `edit_file` calls!

### 1.2. Required Code Changes in `v2/src/adapters/agy.rs`
1. **Remove `"target"` and `"source"` from `is_path_key` in `collect_paths_from_raw_input`**, and **explicitly skip non-path text/edit content keys** so we never recurse into or extract paths from edit text payloads:
   - Never treat `"target"`, `"target_content"`, `"targetcontent"`, `"replacement"`, `"replacement_content"`, `"replacementcontent"`, `"old_string"`, `"oldstring"`, `"new_string"`, `"newstring"`, `"old_text"`, `"new_text"`, `"content"`, `"code_content"`, `"codecontent"`, `"patch"`, `"diff"`, `"edits"`, `"replacement_chunks"`, `"replacementchunks"`, `"chunks"`, `"prompt"`, `"message"`, `"query"`, `"pattern"` as path keys or path containers!
   - Keep only genuine filesystem path keys in `is_path_key`:
     `"path" | "file_path" | "filepath" | "target_file" | "targetfile" | "absolute_path" | "absolutepath" | "search_path" | "searchpath" | "search_directory" | "searchdirectory" | "directory" | "directorypath" | "directory_path" | "dir" | "uri" | "url" | "file" | "destination" | "dest" | "old_path" | "new_path" | "old_file_path" | "new_file_path"`.
   - Also guard `push_unique_clean_path`: ignore strings containing `\n` or `\r` or length `> 520` chars (real filesystem paths never contain newlines).
2. **Ensure `"Editing ..."` / `"Writing ..."` / `"Creating ..."` titles in `classify_acp_tool_call` are also matched:**
   - Add `title_low.starts_with("editing ") || title_low.starts_with("writing ") || title_low.starts_with("creating ") || title_low.starts_with("patching ") || title_low.starts_with("updating ") || title_low.starts_with("modifying ")` to `is_write` in `classify_acp_tool_call`.

---

## 2. Fix 2 — Automatic Post-Turn `Codex (DA2)` Arbitration on `Zero-Change Gate` (`v2/src/runtime/mod.rs` & `v2/src/main.rs`)

### 2.1. Exact Root Cause
When `ExecutionMode` is automatic (`APM03` `SelectedTaskExecution` or `APM04` `BoundedAutonomousExecution`) and an `ImplementChange` / `ReviseImplementation` step finishes cleanly (`TurnEndKind::Completed`), `finalize_orchestrated_operation` checks `changed_target_files.is_empty()`.
- When the existing target file(s) on disk ALREADY satisfy 100% of the task contract (as in `TASK-16DF18` `design-vidisub-gpu-export-proposal.md`), `0` bytes change on disk, so `finalize_orchestrated_operation` transitions the step to `OperationState::Blocked` (`zero_change_gate`).
- Previously, `spawn_live_orchestrated_turn` stopped auto-progression right there and waited for the user to manually click **`🤖 Nhờ Codex Đánh giá & Chạy lại`**.
- Also, in `v2/src/main.rs:4528`, `zero_change_msg` already ended with `"Có thể nhờ Codex đánh giá/cấp quyền chạy lại hoặc giữ tệp hiện có nếu đã đạt yêu cầu."`, and the `blocked-step` banner appended `".. Có thể nhờ Codex (DA2) đánh giá/cấp quyền & chạy lại, tự cấp quyền (DA3), hoặc giữ tệp hiện có nếu đã đạt yêu cầu."` — creating a duplicate sentence with double period `..`!

### 2.2. Required Code Changes
1. **Clean Non-Duplicated Vietnamese/English `zero_change_msg` & Banner Text:**
   - In `v2/src/runtime/mod.rs` (`finalize_orchestrated_operation`), make `zero_change_msg` concise and factual without the trailing duplicate action hint:
     - Vietnamese: `format!("Chưa ghi nhận thay đổi nào trên tệp mục tiêu ({}) sau lượt Thực thi", t_list)`
     - English: `format!("No modifications detected on target file(s) ({}) after Implement step", t_list)`
   - In `v2/src/main.rs:4528`, trim trailing `.` from `clean_reason` (`let clean_reason = clean_reason.trim_end_matches('.').trim();`) before formatting `"Bước {} ({} · {}) đang tạm dừng: {}. Có thể nhờ Codex (DA2)..."` so `..` and duplicate sentences never appear!
2. **Async Auto-Arbitration via `Codex (DA2)` at End of `spawn_live_orchestrated_turn` (`APM03` / `APM04`):**
   - Extract an async helper on `OrchestrationRuntimeCtx` (`async fn auto_arbitrate_blocked_zero_change_with_codex(&self, task_id: &str, op_id: &str, workspace: &str) -> Result<bool, String>`) or share the core async arbitration logic with `resolve_blocked_step_via_codex_and_rerun` (avoiding `tokio_rt.block_on` inside an already-running Tokio task!).
   - Track `auto_da2_postblock_attempts: HashMap<String, u32>` on `RuntimeInner` (keyed by `operation_id`, cleared on `cleanup_finished_and_draft_tasks` and manual user click):
     - Allow **at most `1` automatic post-turn `Codex (DA2)` post-block arbitration per `operation_id`** so an operation that fails to write twice can **NEVER** enter an infinite rerun loop!
   - In `spawn_live_orchestrated_turn`, right after `finalize_orchestrated_operation` returns `Ok(OperationState::Blocked)`:
     - Check if **ALL** of the following hold:
       1. `confirmed_stop == true` and `outcome.end_kind == TurnEndKind::Completed`
       2. `g.orchestration.control.execution_mode.auto_continues_after_operation()` (`APM03` or `APM04`), `!manual_pause_active`, and `!control_state.blocks_new_dispatch()`
       3. The operation was **NOT** already parked by an explicit in-turn `Codex -> ask_user` verdict (do not re-ask Codex for something Codex just escalated to `DA3` User!) and did **NOT** hit only hard `DA4` violations
       4. `auto_da2_postblock_attempts.get(&op_id).copied().unwrap_or(0) < 1`
       5. `Slot 1 · Codex` is `Connected` & `Idle` (or `test_codex_da2_fn` is set in `#[cfg(test)]`).
     - Increment `auto_da2_postblock_attempts` for `op_id` to `1` and run async `Codex (DA2)` post-block arbitration:
       - If Codex returns **`"no_change_already_satisfied"` (`SDO17`)** (and `verify_all_target_files_exist_non_empty` passes in Rust):
         - Bind SHA-256 candidate digest, mark `op_id` `Completed` with `[DA2 SDO17 · Tự động xác nhận tệp hiện có đạt yêu cầu]`, post the audit card to `Codex` / `Kênh Chung`, and **automatically continue straight to Step 3 (`Carbon · IndependentVerification`)** via `ctx.step_next_orchestration(&workspace)`!
       - If Codex returns **`"approve_and_rerun"`**:
         - Validate against `DA4`/workspace containment, register the scoped grants, post the audit card, and **automatically re-dispatch `op_id` once**!
       - If Codex returns **`"ask_user"` / `"reject"`** (or Codex is unavailable):
         - Leave `op_id` cleanly in `OperationState::Blocked` with Codex's Vietnamese explanation and the 3 manual buttons ready for the Product Authority (`DA3`).

---

## 3. Fix 3 — Embed `"C:\Users\ADMIN\Documents\1 - Basic\square.jpg"` as Native `.exe` & Window Icon (`Zero` `Cargo.toml` Changes!)

1. **Generate Multi-Resolution `.ico` and `256×256` `.png` Assets under `v2/ui/assets/`:**
   - Read `"C:\Users\ADMIN\Documents\1 - Basic\square.jpg"` (`1829×1829` RGB square) using Python `Pillow` (`Image.Resampling.LANCZOS`) to create:
     - `v2/ui/assets/app-icon.ico` containing crisp multi-DPI icon frames: `16×16`, `24×24`, `32×32`, `48×48`, `64×64`, `128×128`, `256×256`.
     - `v2/ui/assets/app-icon-256.png` (`256×256` RGBA PNG) for Slint `Window { icon: @image-url("assets/app-icon-256.png"); }`.
   - Create `v2/ui/assets/bridge-v2.rc`:
     ```rc
     1 ICON "app-icon.ico"
     ```
2. **Compile & Link Windows `.res` PE Icon Resource in `v2/build.rs` (without modifying `v2/Cargo.toml` or `v2/Cargo.lock`!):**
   - In `v2/build.rs`:
     - Emit `println!("cargo:rerun-if-changed=ui/assets/app-icon.ico");` and `println!("cargo:rerun-if-changed=ui/assets/bridge-v2.rc");`.
     - On `#[cfg(target_os = "windows")]`: locate `rc.exe` (checking `PATH` first, then `C:\Program Files (x86)\Windows Kits\10\bin\*\x64\rc.exe` sorted descending so `10.0.26100.0\x64\rc.exe` is picked reliably).
     - Invoke `rc.exe /nologo /fo <OUT_DIR>\bridge-v2-icon.res ui/assets/bridge-v2.rc`.
     - Assert `<OUT_DIR>\bridge-v2-icon.res` exists and emit `println!("cargo:rustc-link-arg-bins={}", res_path.display());` so MSVC `link.exe` embeds `RT_GROUP_ICON` + `RT_ICON` directly into `bridge-v2.exe`!
3. **Bind Slint Runtime Window Icon in `v2/ui/app.slint`:**
   - Add `icon: @image-url("assets/app-icon-256.png");` inside `export component MainWindow inherits Window` (`v2/ui/app.slint:65`) so the live Win32 window `WM_SETICON` (Taskbar & Alt+Tab switcher) matches the `.exe` file icon 100%!

---

## 4. Verification & Portable Release Requirements

1. **Automated Tests (`cargo test` — `0` warnings):**
   - `stage37_edit_file_with_target_and_replacement_chunks_never_triggers_false_da4_path_block`:
     - Reproduces exact `step 116` payload from `TASK-445BE2` (`title: "Editing spec-windows-gpu-ocr-export-lock.md"`, `kind: "other"`, `rawInput` containing `"Path"` + `"Edits": [{ "Target": "| `node_modules/ffmpeg-static/ffmpeg.exe` ... |", "Replacement": "..." }]` and single-edit `{ "Path": "...", "Target": "multiline markdown\nwith ../ and .env words", "Replacement": "..." }`) -> verifies `extract_acp_tool_target_paths` extracts **ONLY** `"C:\\...\\spec-windows-gpu-ocr-export-lock.md"` and `evaluate_agy_permission_request_tiered` returns `AllowOnce`!
   - `stage37_auto_codex_da2_arbitrates_zero_change_gate_and_advances_to_carbon_in_apm03`:
     - Verifies that under `SelectedTaskExecution` (`APM03`), when Step 1 (`ImplementChange`) finishes with `0` modified target files on disk while the target file already exists on disk, `spawn_live_orchestrated_turn` **automatically** invokes `Codex (DA2)` arbitration (without manual button click!), receives `"no_change_already_satisfied"`, binds SHA-256 candidate digest, marks Step 1 `Completed`, and automatically dispatches Step 2 (`Carbon · IndependentVerification`) — and verifies the `max 1` auto-arbitration loop guard prevents infinite reruns!
2. **PE Executable Icon Verification & Portable Build:**
   - Run `cargo build --release` (`0` warnings) and `scripts/build-portable-release.ps1`.
   - Verify via PowerShell `[System.Drawing.Icon]::ExtractAssociatedIcon("...\v2\dist\Bridge-V2-0.2.0-windows-x64\bridge-v2.exe")` (or PE `.rsrc` `RT_GROUP_ICON` header inspection) that `bridge-v2.exe` carries the embedded icon resource cleanly!
   - Preserve all guardrails (`Cargo.toml`, `Cargo.lock`, V1 `crates/`, operational rules, and live user SQLite DB untouched; no GUI launches).
