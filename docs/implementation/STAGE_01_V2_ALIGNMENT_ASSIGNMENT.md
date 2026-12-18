# BRIDGE V2 — STAGE 1 IMPLEMENTATION ASSIGNMENT
## Full 3-Layer Vietnamese Localization, Lightweight On-Demand AGY Sidecar Translator & Bounded Adaptive Model/Effort/Role Routing (`Phase 1–5 V2 Alignment`)

### 1. Context & Authoritative Reference

You are **Neon**, the implementation Agent for **Bridge V2**.
Read `docs/v2/implementation/V2_MASTER_ALIGNMENT_PLAN.md` **first** as the authoritative anchor, and consult only the specific `docs/v2` source files indexed in Section 5 of that plan (`01-agent-roles.md`, `02-agent-routing.md`, `08.06-autonomous-agent-assignment-handoff.md`, `10.05-persistent-agent-slots-session-management.md`, `10.14-configuration-structure.md`) as needed.

**Core Principles Locked by Product Authority:**
1. **Zero V1 Carryover (`DIR02–DIR07`, `X.20`):** Bridge V2 is 100% independent greenfield. Drop V1 manual slot-effort/model dropdown habits completely.
2. **UI Layout & Light-Theme Freeze:** Keep the current approved 5-page Light-Theme layout, modal sizing, and visual structure intact. Do **NOT** redesign page layouts — only localize text strings cleanly (`Tiếng Việt` default, switchable to `English` in `Settings -> General`), replace the manual `Provider / Model / Effort / Role` dropdowns on `AgentsPage` with clean read-only adaptive status cards/fields, add the on-demand `🌐 Dịch sang Tiếng Việt` button + translated block on messages/logs, and surface `Model + Effort + Complexity` transparently on `Plan Card`, `Workflows` nodes, and `Inspector`.
3. **Preserve All 5 Approved Persistent Agent Slots (`PAS01–PAS05`):**
   - `Slot 1 · Codex` (`Codex App Server`): Chief Technical Authority (`DA2`), fixed user-selected Codex thread configuration (`Sol / Low` preserved, `AAH-R10`).
   - `Slot 2 · Hydrogen`, `Slot 3 · Neon`, `Slot 4 · Carbon`, `Slot 5 · Flexible`: All four are **`AGY ACP`** (`X.5 §7`, `PAS02–PAS05`) with **Bounded Adaptive** `Active Role`, `Model`, and `Reasoning Effort (thought_level)` (`X.5 §7.1 & §28`, `II.5–II.8`, `VIII.6`).

---

### 2. Detailed Stage 1 Deliverables

#### Deliverable A — Eliminate Manual `Model / Effort / Role / Provider` Dropdowns & Implement Bounded Adaptive `Model + Effort + Role` Routing (`II.6`, `II.7`, `II.11–12`, `VIII.6`, `X.5 §28`)

1. **`AgentsPage` Read-Only Adaptive Configuration UI (`v2/ui/pages/agents.slint`):**
   - Remove the manual `Provider`, `Model`, `Reasoning Effort`, and `Assigned Role` `SelectDropdown` controls from `AgentsPage` (`Tab 0` and `Tab 1`). Keep `Assigned Project` selector (or read-only project indicator synced with active project) and **keep the entire `Session Binding` card (`Change Session...`, `+ New Session...`, `Connect`, `Reconnect`, `Disconnect`, `Unbind`, `Clear Context`, `Acknowledge Reconciled`) 100% functional**.
   - Replace those manual dropdowns with clean Light-Theme **Read-Only Adaptive Status Fields** showing:
     - **Runtime / Provider:** `OpenAI Codex (App Server · Cố định)` for Slot 1; `Antigravity (AGY ACP · Cố định)` for Slots 2–5 (`Flexible` is locked to `ProviderKind::Agy` on startup/normalization per `X.5 PAS05`!).
     - **Model Policy & Effective Model:**
       - Slot 1 (`Codex`): displays observed thread model (or `"Theo phiên Codex gốc (Cố định)"`).
       - Slots 2–5 (`AGY`): displays `"Tự động theo nhiệm vụ · <Current Effective Model>"` (e.g. observed ACP model or adaptive target).
     - **Mức suy luận (Effort):**
       - Slot 1 (`Codex`): `"Thấp / Cố định theo phiên (Tiết kiệm quota chỉ huy)"`.
       - Slots 2–5 (`AGY`): `"Tự động thích ứng (CX1–CX4) · Hiện tại: <Thấp / Trung bình / Cao>"` + routing rationale if an assignment is active/recent.
     - **Vai trò đang nhận (Active Role):** Read-only badge showing current dynamically assigned role (`Tổng chỉ huy kỹ thuật`, `Khảo sát / Thực thi`, `Kiến trúc & Triển khai sâu`, `Kiểm định độc lập`, `Linh hoạt theo nhiệm vụ`).

2. **Bounded Adaptive `Model & Effort Resolver` (`AAH-C04` in `v2/src/orchestration/plan.rs` & `v2/src/orchestration/mod.rs` & `v2/src/runtime/mod.rs`):**
   - Extend `WorkflowPlanProposal` (`bridge-plan` JSON schema + parser) with optional/computed adaptive routing fields:
     - `complexity`: `"CX1"` | `"CX2"` | `"CX3"` | `"CX4"` (default `"CX2"` if omitted by Codex).
     - `risk_level`: `"RK1"`..`"RK4"` (default `"RK2"` if omitted).
     - `survey_effort`, `executor_effort`, `verifier_effort`: `"low"` | `"medium"` | `"high"` | `"xhigh"`.
     - `executor_model_tier` / `verifier_model_tier` (or optional preferred model hint: `"fast"` | `"balanced"` | `"deep"` or exact model id).
     - Update `append_plan_mode_instruction` so Codex evaluates `complexity` (`CX1..CX4`) and specifies `executor_slot`, `executor_effort`, `verifier_slot`, `verifier_effort` (and `survey_effort` when `include_survey: true`) following **Minimum Sufficient Effort (`II.7`)**:
       - `CX1` (simple doc/small edit/quick check): `executor_slot = "hydrogen"`, `executor_effort = "low"`, `verifier_effort = "low"`.
       - `CX2` (moderate feature/bugfix): `executor_effort = "medium"`, `verifier_effort = "medium"`.
       - `CX3` / `CX4` (complex architecture/concurrency/governance): `executor_slot = "neon"`, `executor_effort = "high"`, `verifier_effort = "medium"` or `"high"`.
   - Extend `RuntimeOperation` (and SQLite `orchestration_operations` non-destructively via `ALTER TABLE ... ADD COLUMN` migration to **`CURRENT_SCHEMA_VERSION = 7`**) with:
     - `complexity_level: String` (e.g. `"CX2"`),
     - `target_model: String` (resolved or tier hint),
     - `target_effort: String` (`"low"` | `"medium"` | `"high"` | `"xhigh"`),
     - `routing_rationale: String` (concise human-readable reason for `RT-R43`, e.g. `"CX2 · Sửa vừa -> Mức Trung bình"`).
   - **Deterministic Capability Resolution & Dynamic Application Before Dispatch (`runtime/mod.rs` + `adapters/agy.rs`):**
     - Right before dispatching an orchestrated operation on an AGY slot (`Hydrogen`, `Neon`, `Carbon`, `Flexible`), resolve `(effective_model_opt, effective_effort_opt)` against the connected `AgyConnection`'s live `available_models()` and `available_efforts()`:
       - **Effort resolution:** Map logical target (`low` / `medium` / `high` / `xhigh`) to the closest supported value in `conn.available_efforts()` without ever downgrading below required effort just for quota (`RT-R34`); if `available_efforts` is non-empty and doesn't have `"xhigh"`, clamp `"xhigh" -> "high"`; apply via `conn.apply_effort(...)` if `conn.effort_observed() != Some(target)`.
       - **Model resolution:** If `conn.available_models()` reports multiple models and the slot is `Flexible` (or step complexity `CX3/CX4` vs `CX1` warrants selecting an available fast/pro model matching the slot's family or tier without breaking session continuity), select a supported model from `conn.available_models()` only when valid & supported; otherwise keep the slot's observed native AGY model cleanly so we never fail with `"Unsupported AGY model"`. Update `slot.observed_model`, `slot.observed_effort`, and `slot.assigned_role` dynamically on dispatch!
     - For **Direct Free Chat** (`send_message` outside workflow):
       - Slot 1 (`Codex`): pass `None` for model & effort so user's native Codex thread setting (`Low`) is 100% untouched.
       - Slots 2–5 (`AGY`): use sensible lightweight default effort if supported (`Hydrogen`: `"low"`, `Neon`: `"medium"`, `Carbon`: `"medium"`, `Flexible`: `"low"`), never requiring manual dropdown setup.
   - **Cause-Driven Progressive Effort Escalation on Revision (`II.7`, `II.11`, `FA01`):**
     - In `enqueue_bounded_revision_cycle`:
       - **1st revision (`consecutive_revision_failures == 1`):** Keep the same `target_effort` and supply the exact review/verification failure evidence (*"Resolve Information Before Increasing Effort"*, `II.7`).
       - **2nd+ revision (`consecutive_revision_failures >= 2`, after reassessment or reasoning failure):** Automatically escalate `target_effort` by +1 bounded step (`low -> medium -> high`) on `ReviseImplementation` and record the rationale (`"Nâng mức suy luận lên Cao sau lỗi lặp lại (II.7/II.11)"`).
   - **Transparent Display (`RT-R43`):**
     - Show `Model / Effort / Complexity` clearly on:
       1. **`Interaction` Plan Card** (e.g. `Triển khai: Neon (Mức: Trung bình · CX2) -> Kiểm định: Carbon (Mức: Trung bình)`).
       2. **`Workflows` Node Subtitle** (e.g. `Carbon · Mức: Trung bình`).
       3. **Right `Inspector` (`Workflows` & `Interaction`)**: under `Agent phụ trách`, display `Carbon (Slot 4) · Mức suy luận: Trung bình (CX2)` + `routing_rationale`!

---

#### Deliverable B — 3-Layer Vietnamese Localization (`Tiếng Việt` Default, Switchable to `English` in `Settings -> General`)

1. **Layer 1 — Full App UI & System Feedback Localization (`0ms, 0 tokens`):**
   - Make **`"vi"` (`Tiếng Việt`)** the default language for new installs **AND** upgrade existing `app_settings` `"language"` to `"vi"` once during `schema v6 -> v7` migration (while still allowing the user to switch between `Tiếng Việt` and `English` live at any time in `Settings -> General -> Ngôn ngữ / Language`!).
   - Expose `in-out property <bool> is-vi: true;` on `MainWindow` (or a clean `UiText` global singleton in `v2/ui/theme.slint`, e.g. `export global I18n { in-out property <bool> vi: true; ... }` — **a global Slint `I18n` singleton in `theme.slint` is super clean in Slint `1.19.1` because every component `AppHeader`, `NavSidebar`, `StatusBar`, `InspectorPanel`, `InteractionPage`, `WorkflowsPage`, `AgentsPage`, `ArtifactsPage`, `SettingsPage`, `SessionPickerDialog`, `AddProjectDialog`, `ExpandedEditorDialog` can import `I18n` directly without wiring 100 extra properties through `MainWindow`!**).
   - Translate **all** UI labels, section headers, buttons, empty states, tooltips/placeholders, settings categories/descriptions/rows, status badges (`SẴN SÀNG`, `ĐANG CHẠY`, `TẠM DỪNG`, `Đã kết nối`, `Chưa kết nối`, `Hết hạn mức`), execution modes (`Chỉ đọc & Lập kế hoạch`, `Chạy từng bước (Thủ công)`, `Tự động theo Task chọn`, `Tự hành có giới hạn`), shared budget names (`Sửa kế hoạch`, `Sửa triển khai`, `Lập lại kế hoạch động`, `Thử lại truyền tải`, `Đánh giá lại`), handover gate titles/explanations, and governance messages into **clear, natural, easy-to-understand Vietnamese** whenever `vi == true` (and crisp English when `vi == false`). Keep technical proper nouns (`Codex`, `Hydrogen`, `Neon`, `Carbon`, `Flexible`, `Workflow`, `Slot`, `Session`, `Git`, `SQLite`, `VCP`) clear and natural.

2. **Layer 2 — Direct Vietnamese Output Instruction for All 5 Agents (`0 extra AI calls`):**
   - When `app_settings.language == "vi"`, both `append_plan_mode_instruction` and `build_bounded_dispatch_prompt` include a concise mandatory language rule:
     - `"NGÔN NGỮ BẮT BUỘC: Viết toàn bộ phần giải thích, tiêu đề kế hoạch (title), mục tiêu (objective), tóm tắt các bước (steps_summary) và báo cáo kết quả bằng TIẾNG VIỆT rõ ràng, dễ hiểu cho người dùng (giữ nguyên tên file/hàm/lệnh kỹ thuật và giữ đúng dòng chốt máy đọc 'VERDICT: APPROVE' / 'VERDICT: PASS' / 'VERDICT: REVISE' / 'VERDICT: FAIL')."`
   - When `app_settings.language == "en"`, use English instructions.

3. **Layer 3 — Lightweight Isolated On-Demand AGY Sidecar Translator (`v2/src/runtime/translator.rs` + SQLite `message_translations` cache + `InteractionPage` / `Inspector` UI button):**
   - **Strict Architectural Isolation (`X.4`, `X.5 PSS-R009`):**
     - This is **NOT** a 6th Agent Slot. It never appears in `agent_slots`, holds zero workspace permissions, runs in an isolated empty temp directory (`%TEMP%\BridgeV2TranslatorSandbox`), never touches `ParticipationRecord`, and never consumes `5/5/3/3/2` shared budgets.
     - **Lazy Lifecycle & Idle Auto-Shutdown:** Starts `AgyConnection::connect(&sandbox_dir, None, lightest_fast_model, Some("low"))` **only** when the user clicks **`🌐 Dịch sang Tiếng Việt`** on a message (or Inspector evidence log). Picks the lightest/fastest available model from `available_models` (preferring any `flash` / `lite` / `low` model if listed, else default with `thought_level = "low"`). Automatically shuts down the child `agy acp` process after **180 seconds of inactivity** (and on `RuntimeManager::shutdown_all()`) so idle RAM overhead is `0 MB`!
   - **Durable SQLite Cache (`schema v7` table `message_translations`):**
     - `CREATE TABLE IF NOT EXISTS message_translations (source_key TEXT PRIMARY KEY, source_hash TEXT NOT NULL, translated_vi TEXT NOT NULL, updated_at TEXT NOT NULL);`
     - Keyed by `message_uid` (or `sha256` of source text). Once translated, the Vietnamese translation is saved in SQLite so switching pages or restarting the app shows the Vietnamese translation immediately (`0` repeat tokens!), with a small toggle button (`Ẩn bản dịch` / `Xem bản dịch Tiếng Việt` or `Dịch lại` if source changed).
   - **UI Integration in `InteractionPage` (and `InspectorPanel` Evidence Log):**
     - On every non-empty message card in `InteractionPage`, add a compact subtle action pill in the message header row:
       - `🌐 Dịch sang Tiếng Việt` (when not yet translated)
       - `⏳ Đang dịch...` (while sidecar is translating that message)
       - `✓ Bản dịch Tiếng Việt (Ẩn/Hiện)` (once cached/translated — renders a clean Light-Theme Vietnamese translation box right inside/below the message card so both original technical blocks and the Vietnamese translation are crystal clear!).
     - Also add a small `🌐 Dịch` button next to `Nhật ký / Bằng chứng thực thi (Evidence / Execution Log)` in `InspectorPanel` (`Workflows` page) so if any raw tool/evidence log is in English, the user can translate it in 1 click too!

---

### 3. Hard Guardrails & Verification Requirements

1. **Do NOT modify `v2/Cargo.toml` or `v2/Cargo.lock`.**
2. **Do NOT modify V1 (`crates/`) or any of the 46 operational rule/skill files** in `docs/v2/verification/batch-a-original-ui-alignment/pre-batch-a-rule-baseline.json` (`MISMATCHES=0` mandatory).
3. **Do NOT run any Git mutation commands on the live repository.**
4. **Preserve existing user data non-destructively (`schema v6 -> v7`):** Keep all existing conversations, slot session bindings, favorites, registered projects (`VidiSub`, `Bridge V2`), governance records, and shared budgets intact. Update storage migration unit tests cleanly for `CURRENT_SCHEMA_VERSION = 7` (note: update any old test asserting `settings.language == "en"` if `AppSettingsRecord::default().language` is now `"vi"`, while testing both `"vi"` and `"en"` round-trips!).
5. **Automated Test Coverage (`cargo test` with `0` warnings):**
   - All existing 78 tests updated/passing + new Stage 1 unit/integration tests covering:
     1. Schema `v6 -> v7` non-destructive migration (`orchestration_operations` adaptive routing columns + `message_translations` table + default `"vi"` language).
     2. Adaptive `Model & Effort Resolver`: `CX1 -> low`, `CX2 -> medium`, `CX3/CX4 -> high`, capability clamping against `available_efforts`, and `Codex` `Slot 1` fixed config preservation (`None` override).
     3. Cause-driven revision effort escalation (`1st revision` preserves effort + delivers evidence; `2nd revision` escalates `low -> medium` / `medium -> high`).
     4. Flexible slot provider normalization (`Slot 5` locked to `ProviderKind::Agy`) and removal of manual effort override reliance.
     5. Vietnamese prompt language directive injection when `language == "vi"` vs `"en"`.
     6. Sidecar translation SQLite caching (`source_key` + `source_hash` hit without re-invoking runtime, and complete isolation from `agent_slots`, `participations`, and `shared_budgets`).
6. **Clean Release Build (`cargo build --release` with `0` warnings):**
   - Note: If the user still has an open `bridge-v2.exe` window running, rotate `v2/target/release/bridge-v2.exe` safely via rename (just like Batch B) without force-killing the user's active window, and do NOT spawn any leftover test `bridge-v2.exe` processes or take screenshots.
7. Write concise implementation report to:
   `docs/v2/verification/stage-01-v2-alignment/IMPLEMENTATION_REPORT.md`
