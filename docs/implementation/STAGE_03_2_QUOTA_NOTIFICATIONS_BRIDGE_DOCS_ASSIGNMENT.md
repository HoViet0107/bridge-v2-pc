# STAGE 3.2 — PERSONAL PRODUCTIVITY, MULTI-PLAN `.bridge/` STORAGE, NOTIFICATIONS & DUAL LIVE QUOTA TRACKERS

- **Author:** Carbon (External Development Coordinator & Technical Reviewer)
- **Assignee:** Neon (Implementation Executor)
- **Project Root:** `C:\Users\ADMIN\Videos\window-app\auto-vidisub\.future\codex-agy-bridge`
- **Implementation Root:** `v2/`
- **Baseline:** `93/93` unit/integration tests passing (`0` warnings), SQLite Schema `v9`, Stage 3.1 verified.

---

## 0. Hard Guardrails (Mandatory)

1. **Zero Unauthorized Mutations:**
   - Do **NOT** modify `v2/Cargo.toml` or `v2/Cargo.lock`.
   - Do **NOT** modify any V1 files (`crates/`, root `Cargo.toml`, etc.).
   - Do **NOT** modify any of the 46 protected operational rule/skill files (`AGENTS.md`, `.antigravity/`, `.agents/`, etc.).
   - Do **NOT** run any mutating Git commands (`git add`, `git commit`, `git checkout`, `git reset`, `git clean`, `git push`).
   - Do **NOT** launch any GUI windows (`bridge-v2.exe`), take desktop screenshots, or call `Stop-Process` on any running `bridge-v2.exe`.
2. **Preserve Existing Functionality & Layout:**
   - Keep all 93 existing tests passing and preserve the 5-page Light-Theme native Slint layout without clipping or regressions.

---

## 1. Requirement A — Multi-Plan `.bridge/` Workspace Storage, `.gitignore` Management & Settings Integration

The Product Authority works with **many plans** inside a project (such as `auto-vidisub`) and selected **Option 2 (Structured `.bridge/` per-project workspace storage + `.gitignore` management)** with full configuration controls inside **Settings**.

### 1.1. Persisted `AppSettingsRecord` Extensions (`v2/src/storage/mod.rs`)

Extend `AppSettingsRecord` (stored in the existing `app_settings` key-value SQLite table — no destructive schema reset, preserve `CURRENT_SCHEMA_VERSION = 9`) with safe backwards-compatible defaults:
- `sound_notifications_enabled: bool` — default `true` (key `"sound_notifications_enabled"`)
- `bridge_docs_enabled: bool` — default `true` (key `"bridge_docs_enabled"`)
- `bridge_docs_folder: String` — default `".bridge".to_string()` (key `"bridge_docs_folder"`)
- `bridge_docs_auto_gitignore: bool` — default `true` (key `"bridge_docs_auto_gitignore"`)

Sanitize `bridge_docs_folder` via a pure helper `sanitize_bridge_docs_folder(raw: &str) -> String`:
- Trim whitespace and leading/trailing slashes (`/` or `\`).
- Reject empty strings, `.`, `..`, drive colons `:`, absolute paths, or any path segment equal to `..` or `.git` — fallback cleanly to `".bridge"`.

### 1.2. Multi-Plan Directory Structure & Automatic Export (`v2/src/runtime/bridge_docs.rs` + `v2/src/runtime/mod.rs`)

Create a clean, deterministic module `v2/src/runtime/bridge_docs.rs` (wired into `v2/src/runtime/mod.rs`) so multiple plans never overwrite or tangle with one another:

```text
<active_workspace>\<bridge_docs_folder>\
├── INDEX.md                                        # Master catalog of ALL plans/workflows in this project (newest first)
├── plans\
│   └── <YYYY-MM-DD>_<TASK-ID>_<slug>\              # One dedicated folder per workflow/plan task!
│       ├── 01-ke-hoach.md                          # Plan & framing (Objective, Complexity CX, Target Scope, Slots, Steps)
│       ├── 02-thuc-thi.md                          # Implementation summary, changed target files, execution evidence
│       ├── 03-kiem-chung-doc-lap.md                # Carbon Blind-First independent verification report & SHA-256 digests
│       └── 04-nghiem-thu-vcp.md                    # Codex final technical review verdict, User acceptance & VCP commit hash
└── notes\                                          # Dedicated directory for intermediate research/RFC drafts
```

Implement deterministic helpers:
1. `inspect_gitignore_bridge_status(workspace_path: &str, folder: &str) -> GitignoreBridgeStatus`:
   - `MissingWorkspace` (directory missing)
   - `NotGitRepo` (no `.git` in `workspace_path`)
   - `Ignored` (`<workspace>\.gitignore` already contains a line matching `<folder>`, `<folder>/`, `/<folder>`, or `/<folder>/`)
   - `NotIgnored` (Git repo, but `<workspace>\.gitignore` is missing or does not ignore `<folder>`)
2. `ensure_bridge_folder_in_gitignore(workspace_path: &str, folder: &str) -> Result<bool, String>`:
   - Validates `workspace_path` exists and `folder` is sanitized.
   - If `inspect_gitignore_bridge_status` is already `Ignored`, returns `Ok(false)` (no-op).
   - Appends `\n# Bridge V2 local plans & workflow records\n<folder>/\n` cleanly (preserving existing file contents and newline termination) to `<workspace>\.gitignore`, returning `Ok(true)`.
3. `count_exported_plan_folders(workspace_path: &str, folder: &str) -> usize`:
   - Counts subdirectories inside `<workspace>\<folder>\plans\` safely (`0` if not created yet).
4. `sync_task_bridge_documents(...) -> Result<Option<String>, String>`:
   - When `app_settings.bridge_docs_enabled` is `true` and `task.workspace_path` exists on disk:
     - If `app_settings.bridge_docs_auto_gitignore` is `true` and `<workspace>\.git` exists, automatically call `ensure_bridge_folder_in_gitignore`.
     - Ensure `<workspace>\<folder>\plans\<YYYY-MM-DD>_<TASK-ID>_<slug>\` and `<workspace>\<folder>\notes\` exist (derive `<YYYY-MM-DD>` from `task.created_at` prefix so re-syncing the same task always maps to the **exact same folder** without creating duplicate dated folders across midnight!).
     - Write/update `01-ke-hoach.md` on task creation / plan approval, and update `02-thuc-thi.md`, `03-kiem-chung-doc-lap.md`, `04-nghiem-thu-vcp.md` whenever operations in that task complete or user acceptance / VCP commit occurs.
     - Refresh `<workspace>\<folder>\INDEX.md` with a clean Vietnamese/English Markdown summary table of all tasks belonging to that workspace/project (newest first: `Ngày`, `Mã`, `Tên Kế hoạch / Tác vụ`, `Độ phức tạp`, `Trạng thái`, `Tài liệu` relative links `[Kế hoạch](plans/.../01-ke-hoach.md)` etc.).
     - Return the relative/canonical `.md` file path so `ArtifactRegistryRecord.location_ref` points to the real file on disk!
5. `sync_all_project_bridge_documents(&self)` on `RuntimeManager`:
   - Explicit on-demand action callable from Settings (`↻ Đồng bộ INDEX.md & Hồ sơ`) to export/refresh `.bridge/INDEX.md` and plan folders for all existing tasks of the currently selected project.

### 1.3. Plan-Mode Prompt Guidance (`v2/src/orchestration/plan.rs`)

Update `append_plan_mode_instruction_localized` (keeping backwards-compatible signature or adding `bridge_docs_folder: &str` parameter) so Codex knows:
- Intermediate Bridge plans, workflow proposals, and technical notes belong under `<bridge_docs_folder>/plans/` and `<bridge_docs_folder>/notes/` (Bridge automatically exports approved workflow plan cards into `<bridge_docs_folder>/plans/<date>_<task>_<slug>/`, while official product documentation in `docs/` is touched only when explicitly requested by the user).

### 1.4. Settings UI Controls (`v2/ui/pages/settings.slint`, `v2/ui/app.slint`, `v2/src/main.rs`)

Add a dedicated `SettingsCard` **`Hồ sơ Đa Kế hoạch (.bridge) & .gitignore` / `Multi-Plan .bridge Storage & .gitignore`** in **Category 4 (`Thành phẩm / Artifacts`)**, plus a concise quick-status & action row inside **Category 5 (`Không gian làm việc / Workspace`)** so both tabs stay 100% synchronized:
- Switch: `Tự động xuất Kế hoạch & Báo cáo ra thư mục dự án` (`bridge_docs_enabled`)
- Folder `LineEdit`: `Thư mục hồ sơ trong dự án` (`bridge_docs_folder`, default `.bridge`)
- Switch: `Tự động thêm thư mục hồ sơ vào .gitignore` (`bridge_docs_auto_gitignore`)
- Live Status Row for Active Project (`selected-project-name`):
  - Shows `.gitignore` status badge (`Đã ẩn trong .gitignore` green / `Chưa có trong .gitignore` amber / `Không dùng Git` blue / `Thiếu thư mục` red)
  - Shows exported plan folder count (e.g. `3 hồ sơ kế hoạch trong .bridge/plans/`).
- Action Buttons Row:
  - **`+ Thêm vào .gitignore`** (`ensure-bridge-gitignore` callback)
  - **`↻ Đồng bộ INDEX.md`** (`sync-bridge-docs` callback)
  - **`📂 Mở thư mục .bridge`** (`open-bridge-docs-folder` callback -> ensures `<workspace>\<folder>\plans` & `notes` exist and opens the folder in Windows Explorer via `std::process::Command::new("explorer.exe").arg(&dir)`).

---

## 2. Requirement B — Native Audio Chime + Compact Bottom-Right Corner Toast Notification

The Product Authority requested:
1. Audio chime notification when a Workflow finishes (or stops needing user action) OR when an Interaction chat turn finishes responding.
2. A compact bottom-right corner toast notification inside the app window.

### 2.1. Zero-Dependency Windows Native Audio Chime (`v2/src/main.rs`)

Without modifying `Cargo.toml`, implement a non-blocking Win32 system sound helper:
```rust
#[cfg(all(windows, not(test)))]
#[link(name = "winmm")]
extern "system" {
    fn PlaySoundW(psz_sound: *const u16, hmod: *mut core::ffi::c_void, fdw_sound: u32) -> i32;
}

#[cfg(all(windows, not(test)))]
#[link(name = "user32")]
extern "system" {
    fn MessageBeep(u_type: u32) -> i32;
}
```
- Flags: `SND_ASYNC (0x0001) | SND_NODEFAULT (0x0002) | SND_ALIAS (0x0001_0000)` = `0x0001_0003`.
- For normal completion (`"green"` / `"blue"`): alias `"SystemNotification\0"` (fallback `MessageBeep(0x0000_0040)`).
- For warning/blocker (`"amber"` / `"red"`): alias `"SystemExclamation\0"` (fallback `MessageBeep(0x0000_0030)`).
- Under `#[cfg(test)]`, make it a deterministic no-op (or increment an atomic test counter) so unit tests never emit OS sounds!

### 2.2. State-Transition Notification Detector (`v2/src/main.rs`)

Track previous state cleanly in a lightweight struct `NotificationTracker` initialized **from the initial startup `RuntimeSnapshot`** (`seeded = true` on startup without firing!) so initial DB hydration and ordinary UI re-projections NEVER trigger false notifications:
1. **Interaction Turn Completion:**
   - Track `[SlotOperationState; 5]` + whether that slot was running an **orchestrated** operation (`active_execution_op_id`).
   - When a slot that was running a **Direct Interaction** turn transitions from `SlotOperationState::Sending` -> `SlotOperationState::Idle` (or `Unknown`), fire a notification:
     - Note: Sidecar Translator (`request_translate`) does NOT change `slot.operation_state`, so background translation will never spam notifications!
     - Inspect the slot's latest message / error / connection state:
       - Normal reply -> tone `"blue"` / `"green"`, title `"Phản hồi mới từ <Slot>"` (`"New reply from <Slot>"`), body = concise 1-line preview of latest agent reply (`<= 96` chars), target action = jump to `Interaction` (`page 0`) and select that slot!
       - Quota exhausted / error -> tone `"amber"` / `"red"`, title `"<Slot> tạm dừng / gặp lỗi"`, body = error summary, target action = jump to `Interaction` (`page 0`) and select that slot.
2. **Workflow Completion & Attention Milestones:**
   - Track `HashMap<String, (TaskState, usize, bool)>` (`task_id -> (state, completed_ops_count, user_accepted)`).
   - When a task transitions to a new state/milestone:
     - `TaskState::Accepted` (Codex approved technical review, waiting for User Final Acceptance) -> tone `"green"`, title `"Quy trình chờ bạn Nghiệm thu cuối"`, body `"<TASK-ID>: <title> đã qua kiểm chứng & duyệt kỹ thuật."`, target = `Workflows` (`page 1`).
     - `TaskState::Completed` -> tone `"green"`, title `"Quy trình đã hoàn tất"`, body `"<TASK-ID>: <title>"`, target = `Workflows` (`page 1`).
     - `TaskState::Blocked` | `TaskState::Failed` | `TaskState::SuspendedQuota` -> tone `"amber"` (or `"red"` for `Failed`), title `"Quy trình tạm dừng — cần kiểm tra"`, body `"<TASK-ID>: <status/blocker>"`, target = `Workflows` (`page 1`).
     - Step completion handoff in `StepByStep` / `Manual` mode (when `completed_ops_count` increases, task remains `Ready`/`Running`, `control_state != Running`, and `app_settings.notify_on_handoff` is `true`) -> tone `"blue"`, title `"Bước quy trình vừa hoàn tất"`, body `"<TASK-ID>: Sẵn sàng chạy bước tiếp theo."`, target = `Workflows` (`page 1`).
3. **Dispatch Helper `trigger_app_notification(...)`:**
   - Checks `app_settings.sound_notifications_enabled` -> plays native chime.
   - Checks `app_settings.notifications_enabled` -> updates `MainWindow` toast properties (`toast-visible = true`, `toast-tone`, `toast-title`, `toast-body`, `toast-target-page`, `toast-target-slot`) and schedules a `6`-second `slint::Timer::single_shot` guarded by a monotonic `toast_generation: u64` counter so rapid back-to-back notifications reset the full 6-second display window cleanly.

### 2.3. Compact Bottom-Right Toast UI + Settings Controls (`v2/ui/app.slint`, `v2/ui/pages/settings.slint`)

1. In `v2/ui/app.slint`:
   - Render a sleek, non-blocking floating card at the bottom-right corner above `StatusBar`:
     - `x: parent.width - self.width - 16px;`
     - `y: parent.height - self.height - 40px;`
     - `width: 344px;`
     - Clean Light-Theme surface (`#ffffff`), subtle drop shadow, `1.5px` tone border (`green`/`blue`/`amber`/`red`), `4px` left vertical accent strip, status icon (`check` / `bell` / `alert`), bold title (`12.5px`), wrapped 2-line body (`11.5px`), subtle hint `"Nhấn để mở"` / `"Click to view"`, click body -> `toast-clicked()` (navigates to target page/slot and hides toast), and top-right `×` button -> `toast-dismissed()`.
2. In `v2/ui/pages/settings.slint` (`Category 0: General -> Application`):
   - Keep `Hiển thị thông báo góc phải màn hình` (`notifications_enabled`).
   - Add `Phát âm thanh thông báo khi phản hồi hoặc quy trình xong` (`sound_notifications_enabled`).
   - Add a compact action row with **`🔔 Thử âm thanh & thông báo`** (`test-notification` callback) so the user can test both chime + bottom-right toast in 1 click!

---

## 3. Requirement C — Dual Live `5-hour` & `Weekly` Quota Gauges (`Codex Pro` & `Google AI Ultra / AGY`)

The Product Authority provided two reference images showing a compact soft-gray rounded square (`~28×28px`, `border-radius: 7px`) containing a **dual-arc circular ring + center diamond (`◆`)**, paired with a crisp solid dark floating pill:
- **`5-hour · 100% left`** (top arc highlighted)
- **`Weekly · 97% left`** (bottom arc highlighted)

And explicitly requested **two small tracking sections** — one for **`Codex Pro`** and one for **`Google AI Ultra (Antigravity)`** — showing accurate live `5h` and `Weekly` remaining quota.

### 3.1. Exact Native Quota Fetchers (`v2/src/adapters/mod.rs`, `v2/src/adapters/agy.rs`, `v2/src/adapters/codex.rs`)

1. **`QuotaWindow` & `QuotaSnapshot` (`v2/src/adapters/mod.rs`):**
   - Add `pub remaining_percent: i32` to `QuotaWindow` (or deterministic `QuotaWindow::remaining_percent(&self) -> i32`).
   - Update `QuotaSnapshot::from_rpc_value` (Codex `account/rateLimits/read` & `account/rateLimits/updated`):
     - Inspect `primary` and `secondary` windows; assign the `5-hour` window (`windowDurationMins <= 600`, fallback `primary`) to `primary` and the `weekly` window (`windowDurationMins >= 1440`, fallback `secondary`) to `secondary`.
     - Compute `remaining_percent = (100 - used_percent).clamp(0, 100)`.
   - Add `QuotaSnapshot::from_agy_usage_json(v: &Value) -> Option<QuotaSnapshot>`:
     - Parse `agy.exe usage --json` output:
       `command.data.groups[]` -> select group `"Gemini Models"` (or first group having `"5h"` / `"weekly"` buckets).
     - For bucket with `window == "5h"` (or `id` ending with `"-5h"`):
       - `frac = remaining_fraction.clamp(0.0, 1.0)`
       - `remaining_percent = if frac <= 0.0 { 0 } else { ((frac * 100.0).round() as i32).clamp(1, 100) }`
       - `used_percent = (100 - remaining_percent).clamp(0, 100)`
       - `resets_at_unix = reset_time.and_then(|s| { let t = parse_rfc3339_to_unix(s); (t > 0).then_some(t) })`
     - Same for `window == "weekly"` (or `id` ending with `"-weekly"`).
     - Set `plan_type = Some("Google AI Ultra".to_string())`, `ordinary_usage_allowed = Some(five_h_rem > 0 && weekly_rem > 0)`.
2. **`read_agy_usage_quota()` (`v2/src/adapters/agy.rs`):**
   - Invokes resolved `agy` executable with args `["usage", "--json"]`, `CREATE_NO_WINDOW`, `stdout(Stdio::piped())`, `stderr(Stdio::piped())`, 10-second `tokio::time::timeout`.
   - Parses JSON via `QuotaSnapshot::from_agy_usage_json`. (Note: `agy usage --json` uses `0` tokens and `<1s` wall time!).
   - Call `read_agy_usage_quota()` inside `detect_agy()` too so `AgyEnvironmentProbe` includes `pub quota: Option<QuotaSnapshot>` on startup!
3. **Zero-Latency Automatic & Manual Quota Refresh (`v2/src/runtime/mod.rs`):**
   - Store `agy_env.quota_snapshot` on `detect_runtimes` just like `codex_env.quota_snapshot`.
   - Add `pub fn refresh_all_quotas(&self)` on `RuntimeManager` (spawns parallel non-blocking tasks calling `read_codex_rate_limits` and `read_agy_usage_quota`, updating `codex_env.quota_snapshot` and `agy_env.quota_snapshot` + `emit()`, with an atomic `quota_refreshing: bool` guard against concurrent spam clicks).
   - **Post-Turn Background Refresh (Zero pre-turn delay!):**
     - After every completed AGY turn (both Direct Interaction in `send_message` and Orchestrated step execution), spawn a background detached task calling `read_agy_usage_quota()` to update `agy_env.quota_snapshot` and `emit()`.
     - After every completed Codex turn, `outcome.quota_snapshot` already updates `codex_env.quota_snapshot`; if `outcome.quota_snapshot` is `None`, spawn a background detached task calling `read_codex_rate_limits(&cwd)` to keep Codex `5h` and `Weekly` gauges fresh!

### 3.2. Sidebar Dual-Package Gauges & Root Floating Dark Pill (`v2/ui/components/sidebar.slint`, `v2/ui/app.slint`, `v2/ui/pages/settings.slint`, `v2/src/main.rs`)

1. **Exact Dual-Arc + Center-Diamond SVG Helper in Rust (`v2/src/main.rs`):**
   - Write pure tested SVG arc generators for `viewbox 0 0 24 24`, center `(12.0, 12.0)`, radius `7.6`:
     - Top `5-hour` full track: `"M 6.01 7.32 A 7.6 7.6 0 0 1 17.99 7.32"` (sweep from `218°` to `322°`, span `104°`).
     - Top `5-hour` dynamic progress arc `quota_top_arc_svg(pct_left: i32) -> String` (sweeps clockwise from `218°` by `104° * (pct_left / 100.0)`).
     - Bottom `Weekly` full track: `"M 4.77 14.35 A 7.6 7.6 0 0 0 19.23 14.35"` (sweeps left-to-right through bottom `90°`, from `162°` down to `18°`, span `144°`).
     - Bottom `Weekly` dynamic progress arc `quota_bottom_arc_svg(pct_left: i32) -> String` (sweeps from `162°` toward `18°` by `144° * (pct_left / 100.0)`).
     - Center diamond fill path: `"M 12 8.7 L 15.3 12 L 12 15.3 L 8.7 12 Z"`.
2. **2 Compact Subscription Sections in `NavSidebar` (`v2/ui/components/sidebar.slint`):**
   - Placed cleanly between the `Projects` `ScrollView` divider and the bottom `Cài đặt / Settings` button:
     - Section header line (`Hạn mức gói` / `Plan Quotas`) + mini `↻` button (`refresh-quotas()`).
     - **Row 1 — `Codex Pro`**:
       - Two side-by-side compact pills/cells (`horizontal-stretch: 1`):
         - Left cell (`5h`): `26×26px` rounded-square (`#eef2f6`, `border-radius: 7px`) with the dual-arc+diamond icon (top arc active in `#374151` / `#d97706` / `#dc2626`, bottom track `#b8c0cc`, diamond `#c5ccd6`) + concise text `5h` and `XX%` (or `--`).
         - Right cell (`Tuần` / `Wk`): `26×26px` rounded-square (`#eef2f6`, `border-radius: 7px`) with the dual-arc+diamond icon (bottom arc active, top track `#b8c0cc`, diamond `#c5ccd6`) + concise text `Tuần` (`Wk`) and `YY%` (or `--`).
     - **Row 2 — `AGY Ultra`**:
       - Identical two side-by-side cells (`5h` + `Tuần`/`Wk`) bound to `agy_env.quota_snapshot`!
3. **Root-Level Floating Dark Pill Tooltip on Hover (`v2/ui/app.slint` — Zero Z-Order Clipping!):**
   - Because `NavSidebar` is the first child of `MainWindow`'s `HorizontalLayout`, any tooltip inside `NavSidebar` extending past `x = 192px` would be covered by the center page.
   - Therefore, when any of the 4 gauges in `NavSidebar` is hovered (`TouchArea.has-hover`), emit/bind `hovered-quota-pill-text` and `hovered-quota-pill-y` to `MainWindow` and render a **root-level floating dark pill** (`background: #111827`, `border-radius: 13px`, `height: 28px`, bold white `12px` text, `x: (root.width < 980px ? 156px : 188px)`) right across the sidebar border — matching the reference screenshots (`5-hour · 100% left` / `Weekly · 97% left` and localized Vietnamese `Codex Pro · 5 giờ · còn 100% · mở lại 17:00` / `AGY Ultra · Tuần · còn 93% · mở lại 20/12`)!
4. **Settings -> Connections (`Category 1`) Quota Detail Rows (`v2/ui/pages/settings.slint`):**
   - Display both `Hạn mức Codex Pro (5 giờ & Tuần)` and `Hạn mức Google AI Ultra / AGY (5 giờ & Tuần)` with exact `% còn lại`, reset timestamps, and a **`↻ Làm mới hạn mức ngay`** button alongside `Dò lại môi trường CLI`.

---

## 4. Safe Portable Packager Upgrade (`v2/scripts/build-portable-release.ps1`)

1. Before cleaning `$StageDir` (`v2/dist/Bridge-V2-0.2.0-windows-x64`), check `Test-FileLocked -Path (Join-Path $StageDir 'bridge-v2.exe')`.
   - If locked (because the user currently has the packaged `dist\...\bridge-v2.exe` running!), **do NOT fail and NEVER call `Stop-Process`**: rename-rotate `$StageDir\bridge-v2.exe` to `$DistRoot\bridge-v2.prev-dist-running-$stamp.exe`, remove only the remaining unlocked files in `$StageDir` (`release-manifest.json`, `HUONG_DAN_SU_DUNG.md`, `THIRD_PARTY_NOTICES.txt`, `SHA256SUMS.txt`), and write the fresh release files cleanly into `$StageDir`!
2. Update `HUONG_DAN_SU_DUNG.md` inside `build-portable-release.ps1` to briefly document:
   - Quản lý đa kế hoạch tự động trong `.bridge/plans/` + `INDEX.md` & `.gitignore`.
   - Âm thanh thông báo & thông báo góc phải màn hình.
   - Theo dõi trực tiếp hạn mức phiên `5 giờ` và `Tuần` cho cả `Codex Pro` và `Google AI Ultra (AGY)`.

---

## 5. Mandatory Automated Tests & Deliverables

Add comprehensive unit/integration tests covering:
1. `QuotaSnapshot::from_agy_usage_json` parsing real `agy usage --json` structure (`gemini-5h` & `gemini-weekly` `remaining_fraction` -> `% left` & `reset_time`) + `QuotaSnapshot::from_rpc_value` Codex `5h` vs `weekly` `% left`.
2. SVG progress arc generators (`quota_top_arc_svg` & `quota_bottom_arc_svg` for `0%`, `50%`, `97%`, `100%`).
3. Multi-plan `.bridge/` exporter:
   - `sanitize_bridge_docs_folder` path-traversal rejection (`../outside`, `C:\evil`, `.git` -> `".bridge"`).
   - `ensure_bridge_folder_in_gitignore` idempotency & `inspect_gitignore_bridge_status`.
   - Exporting multiple distinct plans/tasks into separate `<workspace>\.bridge\plans\<date>_<TASK-ID>_<slug>\01-ke-hoach.md`..`04-nghiem-thu-vcp.md` folders + master `.bridge\INDEX.md` without overwriting one another!
   - Persisting new `AppSettingsRecord` fields (`sound_notifications_enabled`, `bridge_docs_enabled`, `bridge_docs_folder`, `bridge_docs_auto_gitignore`) across `StateStore` reload.
4. `NotificationTracker` transition logic: startup seed fires `0` notifications; Direct Chat completion fires `1` notification without re-firing on subsequent UI projections; Workflow `Accepted`/`Completed`/`Blocked` transition fires `1` notification.

Run:
- `cargo test` (`0` warnings, `0` failures)
- `powershell -NoProfile -ExecutionPolicy Bypass -File scripts/build-portable-release.ps1`
- Update `docs/v2/verification/stage-03-e2e-and-portable-release/IMPLEMENTATION_REPORT.md` with a Stage 3.2 section recording changed files, test counts, and new portable `.exe` / `.zip` SHA-256 hashes.
