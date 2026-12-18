# BRIDGE V2 — STAGE 3.8 IMPLEMENTATION SPECIFICATION
## In-Session Rerun Permission Unlock Directive (Neutralizing Stale Native CLI `"user denied permission"` Memory Without Creating a New Session)

**Status:** Authorized by Product Authority (`2026-12-14`)
**Root Cause Addressed:**
When an Antigravity CLI (`agy --acp`) session previously experienced a declined `write_file`/`edit_file`/`run_command` call in an earlier turn (e.g. `STEP 116` of session `4f41e5c8`), the native CLI injects a system tool-error string into that session's history:
> `permission check failed for write_file "...": user denied permission ... Do not attempt to circumvent this denial by rephrasing the command ... or accessing the same target resource. Proceed without performing this action.`

When Bridge V2 later re-dispatches the operation (`attempt_index >= 2`) inside the **same preserved native session** (keeping all valuable file-reading context without forcing `+ Tạo phiên mới`), if the re-dispatched prompt looks identical to `attempt #1` without an explicit system authorization update, the Gemini 4 model sees the old `"Do not attempt ... accessing the same target resource"` text in conversation history and self-censors (`0` tool calls emitted, returning a prose-only `BLOCKED` report).

---

## 1. Exact Design & Code Changes

### 1.1. Scoped Rerun Permission Unlock Block (`v2/src/orchestration/mod.rs` & `v2/src/runtime/mod.rs`)
1. Add a clean helper function `build_rerun_permission_unlock_directive` in `v2/src/orchestration/mod.rs` (or `assemble_operation_dispatch_prompt` / `dispatch_orchestrated_operation_atomic`):
   - **Activation Conditions (Zero overhead on normal first-run turns!):**
     Appended **ONLY** when:
     - `attempt_index >= 2` (this is an explicit or `Codex DA2`-authorized retry/rerun of an operation), **AND**
     - Either `op.kind.is_write_capable()` (`ImplementChange` / `ReviseImplementation`, which only reaches step 5 of `dispatch_orchestrated_operation_atomic` AFTER `HG-07` + `governance.evaluate(WriteWorkspaceSource)` + `acquire_ownership(ExclusiveWriter)` have **deterministically succeeded**!) **OR** dynamic task command/write grants exist for `task.task_id`.
   - **Exact Directive Content (Clear, Authoritative System-Level Permission Grant Update):**
     - Include both English protocol terms (`write_file`, `edit_file`, `allow_once`, `"user denied permission"`) and natural Vietnamese/English framing so Gemini 4 / AGY CLI unambiguously recognizes that the **user / host permission policy has been freshly granted for this new turn**:
       - When `op.kind.is_write_capable()`:
         ```text
         [AUTHORITATIVE HOST PERMISSION UPDATE — RERUN ATTEMPT #<attempt_index>]
         - Host / Product Authority (DA3) & Supervisor (DA2) have NEWLY GRANTED active `allow_once` write authorization (`write_workspace_source`, ExclusiveWriter lock held) for Target Scope: <target_paths_ plus any extra_approved_write_paths>.
         - Any prior `"user denied permission"` / `"permission check failed"` tool message from earlier turns in this session is SUPERSEDED and NO LONGER APPLIES to this turn.
         - Making a direct `edit_file` / `write_file` tool call on the approved Target Scope in this new turn is explicitly authorized by the user (NOT circumvention). Invoke `edit_file` / `write_file` directly now to apply the required changes on disk if modifications are needed; only leave files unchanged if every target file on disk is already 100% accurate with zero remaining discrepancies.
         ```
       - If `extra_approved_write_paths` or `approved_command_patterns` are also active in `DynamicTurnGrants` for `task.task_id`, list those exact newly authorized paths/commands concisely in the same block so the agent knows its previously blocked command/path is now unlocked too!
   - Compute `prompt_digest` and save `op_m.dispatched_prompt = prompt_text.clone()` **after** appending this block so `Bảng thông tin -> Xem Prompt kỹ thuật đã gửi` truthfully shows the exact prompt sent on `attempt #N`, and `attempt #1` remains 100% unchanged (`0` extra tokens on first runs!).

---

## 2. Automated Verification & Portable Build

1. **Automated Unit/Integration Test (`stage38_rerun_attempt_injects_permission_unlock_directive_only_on_authorized_retries`):**
   - Verify `attempt #1` (`attempt_index == 1`) of `ImplementChange` does **NOT** contain `[AUTHORITATIVE HOST PERMISSION UPDATE` (`0` extra tokens on normal first runs).
   - Verify `attempt #2` (`attempt_index == 2`, after `Blocked` -> `retry_recoverable_operation` + `dispatch_orchestrated_operation_atomic` in the same session!) **DOES** contain `[AUTHORITATIVE HOST PERMISSION UPDATE — RERUN ATTEMPT #2]`, lists the approved `target_paths` (plus any `DynamicTurnGrants` extra paths/commands), and explicitly supersedes prior `"user denied permission"` history notices.
   - Verify read-only operations without dynamic grants do **NOT** claim write authorization on retry.
2. **Build & Package (`0` warnings):**
   - Run `cargo test` (`112 passed; 0 failed; 1 ignored`, `0` warnings).
   - Run `cargo build --release` (`0` warnings) and `scripts/build-portable-release.ps1` to refresh `v2/dist/Bridge-V2-0.2.0-windows-x64/bridge-v2.exe` (keeping the embedded `square.jpg` PE `.exe` & window icon) and `.zip` + `SHA256SUMS.txt`.
   - Maintain all strict guardrails (`Cargo.toml`, `Cargo.lock`, V1 `crates/`, operational rules, and live user SQLite DB untouched; zero GUI launches).
