# Bridge V2 — Stage M1 & Stage M2: Tailscale `seq_id` Mobile Sync Daemon, QR Pairing, `< 0.5s` `ntfy` Push & Native iPhone 13 SwiftUI App (`v2-mobile-ios/` -> `BridgeMobile.ipa`)

## 1. Authorized Scope & Performance Parity Mandates

Authorized by Product Authority to implement **Stage M1** (Rust Mobile Sync Server + Tailscale QR Pairing + `< 0.5s` `ntfy` APNs Push inside `v2/`) and **Stage M2** (complete native iPhone 13 `SwiftUI` application inside `v2-mobile-ios/` + GitHub Actions `.ipa` CI workflow + 1024x1024 app icon from `C:\Users\ADMIN\Documents\1 - Basic\square.jpg`), adhering strictly to:
1. **100% Core Reuse (`0` Backend Forking):** Single source of truth inside `v2/src/` (`RuntimeManager`, `Governance`, `Orchestration`, `StateStore` persistent `WAL` SQLite).
2. **Zero Changes to `v2/Cargo.toml` and `v2/Cargo.lock` (`DEC-144`):**
   - Add `"net"` feature? **WAIT:** `Cargo.toml` currently has `tokio = { version = "1.43", features = ["rt-multi-thread", "process", "io-util", "sync", "time", "macros"] }` — we MUST NOT touch `v2/Cargo.toml` or `v2/Cargo.lock`!
   - Therefore, the embedded local/Tailscale HTTP + SSE/Long-Poll/WebSocket server in `v2/src/mobile_sync/mod.rs` MUST use **`std::net::TcpListener` / `std::net::TcpStream`** on dedicated non-blocking/threaded worker tasks (or non-blocking `std::net` + `tokio::sync::broadcast`/`watch` bridges) + pure-Rust SHA-1/SHA-256 + pure-Rust QR SVG matrix generator + `powershell.exe` / WinHTTP background `ntfy` HTTPS POST with `CREATE_NO_WINDOW` & `5s` timeout — requiring **ZERO changes** to `v2/Cargo.toml` and `v2/Cargo.lock`!
3. **Stage 4A + Stage 4B Production Concurrency & 60fps Parity (Both PC & iPhone 13):**
   - **Zero UI-Thread Blocking (`0ms` freeze):** Every PC Settings action (Enable/Disable Mobile Sync, Regenerate Pairing PIN, Revoke Paired Devices, Test Mobile Push) and every iPhone 13 SwiftUI action runs asynchronously off `@MainActor` / Slint UI thread.
   - **Universal `< 16ms` Button Busy-Lock & `⏹ Hủy` Cancellation:** Every action button in `v2-mobile-ios/` (`Gửi`, `✓ Duyệt & Bắt đầu`, `Chỉ tạo Kế hoạch`, `▶ Chạy Bước`, `🤖 Nhờ Codex Duyệt`, `✓ Cấp quyền`, `✓ Chốt Đạt & Bỏ qua Sửa đổi`, `Kết nối` / `⏹ Hủy kết nối`, `+ Tạo phiên sạch mới`, `🌐 Dịch TV`, `Lưu thay đổi`) locks immediately in `< 16ms` with haptic feedback (`UIImpactFeedbackGenerator`), prevents duplicate submission (`client_action_id` idempotency), and supports instant `⏹ Hủy` restoring Ready state.
   - **60fps Frame Coalescing (`16ms` Throttle):** Both Slint PC (`CoalescedUiSyncQueue`) and iPhone 13 (`MobileSyncStore` `16ms` frame coalescer + `LazyVStack`) coalesce rapid streaming token deltas and `last_seq_id` catch-up bursts into at most **1 UI render per 16ms frame** with zero scroll jumps.
   - **Zero Disk/SQLite Inside `RuntimeManager.inner.lock()`:** Mobile sync projections read purely from emitted `RuntimeSnapshot` clones and cached metadata outside `RuntimeManager.inner.lock()`.

---

## 2. Stage M1 — Embedded Rust Mobile Sync Server, Tailscale Security, `seq_id` Ring Buffer, Pure-Rust QR SVG & `< 0.5s` `ntfy` Push (`v2/src/mobile_sync/`)

### 2.1. Durable Settings & Security Configuration (`AppSettingsRecord` & `StateStore`)
Extend `AppSettingsRecord` (`v2/src/storage/mod.rs`) via backward-compatible key-value rows in existing `app_settings` table (preserving `CURRENT_SCHEMA_VERSION = 9` without destructive schema changes):
- `mobile_sync_enabled: bool` (default **`false`** — strictly Off-by-Default security!)
- `mobile_sync_port: u16` (default **`47821`**, clamped `1024..=65535`)
- `mobile_ntfy_enabled: bool` (default **`false`**)
- `mobile_ntfy_server: String` (default **`"https://ntfy.sh"`**)
- `mobile_ntfy_topic: String` (auto-seeded on first load if empty with a cryptographically random unguessable topic `bridge_v2_<16-hex-uuid>` persisted in `app_settings`, editable by user)
- Paired device registry stored as JSON in `app_settings` key `mobile_paired_devices_json` (`Vec<PairedMobileDevice>`: `device_id`, `device_name`, `token_sha256`, `paired_at`, `last_seen_at`) — **never** storing raw bearer tokens in plaintext SQLite (`token_sha256 = sha256_bytes(token)`!).

### 2.2. Strict Tailscale CGNAT (`100.64.0.0/10`) & Loopback (`127.0.0.1`) Network Isolation
In `v2/src/mobile_sync/mod.rs`:
- **IP Validator `is_allowed_mobile_peer_ip(ip: IpAddr) -> bool`:**
  - Allows **ONLY**:
    1. IPv4 Loopback `127.0.0.0/8` (`ip.is_loopback()`) for local testing / USB tunnel.
    2. Tailscale CGNAT space **`100.64.0.0/10`** (`octets[0] == 100 && (octets[1] & 0xC0) == 64`, i.e. `100.64.0.0` .. `100.127.255.255`) or Tailscale ULA IPv6 **`fd7a:115c:a1e0::/48`**.
  - **Hard-rejects (`403 Forbidden` / immediate socket close)** LAN Wi-Fi (`192.168.x.x`, `10.x.x.x`, `172.16-31.x.x`) and public WAN IPs so public café Wi-Fi can NEVER probe the mobile port!
- **Tailscale Interface Auto-Discovery (`detect_tailscale_ipv4()`):**
  - Inspects local Windows network interfaces (or `ipconfig` / UDP socket routing probe to `100.100.100.100:80` which requires zero subprocesses and completes in `< 0.2ms`!) to detect the host's active Tailscale `100.x.y.z` IPv4 address!
  - Binds listeners ONLY on `127.0.0.1:<port>` and (when detected) `<tailscale_100_ip>:<port>` — **never** `0.0.0.0`!

### 2.3. One-Time QR + 6-Digit PIN Pairing & Pure-Rust QR SVG Generator
- **Ephemeral Pairing Session (`5-minute TTL`):**
  - Generates a 6-digit numeric PIN (`NNN-NNN`, e.g. `482-915`) + 128-bit pairing nonce (`Uuid::new_v4()`) valid for `300s` (with brute-force lockout after 5 wrong attempts).
  - Pairing URI encoded in QR code:
    `bridgemobile://pair?host=<tailscale_or_local_ip>&port=<port>&nonce=<nonce>&pin=<6digits>&pc=<hostname>`
- **Pure-Rust ISO/IEC 18004 QR Code SVG Generator (`v2/src/mobile_sync/qr_svg.rs`):**
  - Self-contained pure-Rust Byte-mode QR Code generator (Versions 1..=6, ECC Level L/M, GF(256) Reed-Solomon generator polynomials, finder/alignment/timing patterns, mask evaluation) rendering a crisp `<svg viewBox="...">` path string (`slint::Image::load_from_svg_data(svg.as_bytes())`) so `Settings -> Kết nối` on the Windows PC displays a real, scannable QR code on screen with **zero external crates**!
- **`POST /api/v1/pair`:**
  - Validates `{ nonce, pin, device_name }` against active unexpired pairing session.
  - Mints a 256-bit high-entropy Bearer Token (`bm_live_<uuid><uuid>`), stores only `sha256_bytes(token)` in `mobile_paired_devices_json`, invalidates the one-time PIN/nonce immediately, and returns `{ token, device_id, pc_name, current_seq_id, snapshot }`.
  - User can click **`Tạo mã QR / PIN mới`** or **`Thu hồi tất cả thiết bị`** (`Revoke Devices`) at any time in PC Settings (or from a paired iPhone).

### 2.4. Monotonic `seq_id` Event Journal, Real-Time Stream (RFC 6455 WebSocket + SSE) & Bidirectional Command API
- **Monotonic `seq_id` Ring Buffer (`CAP = 512` events + Full Snapshot Fallback):**
  - Every `RuntimeSnapshot` update emitted by `RuntimeManager` increments `seq_id: u64` (`1, 2, 3...`), projects a compact, mobile-ready `MobileSyncStateDto` (matching all 5 pages + all 9 Settings categories + Unified Group Chat + Plan Cards + Root-Cause Banners + Dual 5h/Weekly Quotas + `.bridge` Artifacts), and appends a `MobileSyncEvent { seq_id, timestamp_ms, kind, summary, notification, state }` to an in-memory ring buffer.
  - When iPhone reconnects after iOS background freeze or Wi-Fi <-> 5G handoff and sends `last_seq_id`:
    - `GET /api/v1/sync?since_seq=<N>`:
      - If `N == current_seq_id`: returns `{ up_to_date: true, seq_id, events: [], state: None }` (`< 100 bytes`!).
      - If `N < current_seq_id` and `N` is within ring buffer: returns missed milestone/notification events `(N..=current_seq_id]` + latest authoritative `state` (`Zero-Desync` guaranteed in 1 round-trip!).
      - If `N` is older than ring buffer (or `0`): returns `full_resync: true` + latest authoritative `state`.
- **Real-Time Push Socket (`GET /api/v1/ws` RFC 6455 WebSocket AND `GET /api/v1/events` Server-Sent Events):**
  - Implement clean RFC 6455 WebSocket upgrade (`Sec-WebSocket-Key` + `258EAFA5-E914-47DA-95CA-C5AB0DC85B11` via pure-Rust SHA-1 + Base64, supporting server->client JSON frames, ping/pong heartbeats every 15s, and client->server JSON action commands) **AND** `GET /api/v1/events?since_seq=<N>` SSE stream!
  - Supporting both RFC 6455 WebSocket (`URLSessionWebSocketTask` on iOS) and REST/SSE ensures rock-solid `< 10ms` push delivery while foregrounded and instant catch-up on `scenePhase == .active`.
- **Complete Bidirectional Command Endpoint (`POST /api/v1/command` & WS Command Frames):**
  - Authenticated via `Authorization: Bearer <token>` (constant-time SHA-256 digest comparison) + `client_action_id` idempotency cache (deduplicates retries on spotty 5G!).
  - Supports **100% of Bridge V2 operations** across all 5 tabs & 9 Settings sections:
    1. **Interaction:** `send_message` (`slot_id` or `"group"` -> routes to `Codex` with optional `ask_codex_for_plan: bool`), `cancel_slot_turn`, `approve_plan` (`plan_uid`, `start_immediately: bool`), `translate_text` (`source_key`, `text`), `load_older_history` (`slot_id`).
    2. **Workflows:** `select_task`, `set_execution_mode`, `run_primary_step` (`start_or_step`), `pause_orchestration`, `resume_orchestration`, `cancel_orchestration`, `retry_step` (`op_id`), `resolve_via_codex`, `user_grant_and_rerun`, `accept_existing_targets`, `fast_accept_verified`, `reassess_task`, `accept_task_tech`, `accept_task_user`, `vcp_local_commit`, `requeue_interrupted`, `acknowledge_unknown`.
    3. **Agents & Governance:** `connect_slot`, `disconnect_slot` (also aborts in-flight connect!), `reconnect_slot`, `create_new_session` (`slot_id`, `custom_label`), `bind_existing_session` (`slot_id`, `session_id`), `refresh_sessions` (`provider`), `toggle_favorite_session`, `clear_flexible_context`, `request_write_approval`, `decide_approval` (`approval_id`, `decision`: `"approve" | "conditional" | "reject" | "revoke"`), `reconcile_ownership`.
    4. **Artifacts:** `read_artifact_detail` (`artifact_id`), `sync_bridge_docs`, `ensure_bridge_gitignore`.
    5. **Projects, Quotas & All 9 Settings:** `select_project`, `register_project`, `remove_project`, `refresh_quotas`, `detect_runtimes`, `update_app_setting`, `commit_tunable_constant`, `commit_budget_limit`, `reset_budgets_used`, `restore_default_budget_limits`, `reset_settings_default`, `cleanup_finished_tasks`, `test_mobile_push`.

### 2.5. `< 0.5s` Lock-Screen Push Notification Dispatcher (`ntfy` APNs + `bridgemobile://` Deep Link)
- Whenever `NotificationTracker` fires an `AppNotificationEvent` (or user clicks `🔔 Gửi thông báo thử` on PC or iPhone) and `mobile_ntfy_enabled` is `true` with a non-empty `mobile_ntfy_topic`:
  - Spawns a non-blocking background delivery task (bounded `8s` timeout, `CREATE_NO_WINDOW`, zero UI impact) posting UTF-8 JSON to `<mobile_ntfy_server>` (default `https://ntfy.sh`) with:
    - `topic`: `<mobile_ntfy_topic>`
    - `title`: `ev.title`
    - `message`: `ev.body`
    - `priority`: `4` (high / immediate wake) for halted/approval/plan events, `3` for normal completion
    - `click`: `bridgemobile://open?page=<target_page>&slot=<target_slot>&seq=<seq_id>`
    - `actions`: `[{ "action": "view", "label": "Mở trong Bridge V2", "url": "bridgemobile://open?...", "clear": true }]`
- Also add the **Mobile Sync & QR Pairing Card** inside `Settings -> 2. Kết nối` (`v2/ui/pages/settings.slint`) on the Windows PC app so the user can toggle Tailscale Sync ON/OFF, view their detected Tailscale IP (`100.x.y.z:47821`), scan the live QR code + 6-digit PIN (`482-915`), configure/copy the `ntfy` private topic, click **`🔔 Gửi thông báo thử (< 0,5s)`**, and manage/revoke paired iPhones!

---

## 3. Stage M2 — Native iPhone 13 SwiftUI Application (`v2-mobile-ios/` -> `BridgeMobile.ipa`)

Create a complete, self-contained, production-grade Xcode / XcodeGen SwiftUI project under `v2-mobile-ios/` tailored specifically for **iPhone 13 (`390 × 844 pt`, Notch safe areas, Deployment Target `iOS 16.6+`)**:

### 3.1. Project Structure (`v2-mobile-ios/`)
1. `v2-mobile-ios/project.yml` (XcodeGen spec generating `BridgeMobile.xcodeproj` deterministically on GitHub Actions `macos-latest` with Bundle ID `com.bridgev2.mobile`, URL Scheme `bridgemobile`, Light Mode appearance lock `UIUserInterfaceStyle = Light`, local network / Tailscale ATS permissions, and `AppIcon`).
2. `v2-mobile-ios/BridgeMobile/Assets.xcassets/AppIcon.appiconset/` — pre-rendered `AppIcon-1024.png` generated directly from `C:\Users\ADMIN\Documents\1 - Basic\square.jpg`!
3. `v2-mobile-ios/BridgeMobile/BridgeMobileApp.swift` — `@main` entry point handling:
   - Uniform 5-tab `TabView` (`Tương tác · Quy trình · Đặc vụ · Thành phẩm · Cài đặt`).
   - `scenePhase` lifecycle observer: instant local disk cache hydration (`0ms` cold open), immediate WebSocket reconnect + `since_seq` delta catch-up (`< 150ms`) whenever `scenePhase == .active`.
   - `.onOpenURL` handler for `bridgemobile://pair?...` (auto-fills QR pairing) and `bridgemobile://open?page=...&slot=...` (jumps straight from `ntfy` Lock Screen notification to the exact chat channel or workflow step!).
4. `v2-mobile-ios/BridgeMobile/Core/`:
   - `Models.swift` — Strongly-typed `Codable`, `Equatable`, `Identifiable` DTOs matching `v2/src/mobile_sync/mod.rs` 1:1.
   - `KeychainHelper.swift` — Secure iOS Keychain storage for Bearer Token & Tailscale host endpoint.
   - `LocalSnapshotCache.swift` — Atomic background JSON cache in iOS Application Support so opening the app offline or on slow 5G displays the last state in `0ms`.
   - `MobileSyncStore.swift` — `@MainActor final class MobileSyncStore: ObservableObject` + background `URLSessionWebSocketTask` & REST client enforcing:
     - **60fps Frame Coalescer (`16ms` batching):** buffers rapid incoming WS `seq_id` frames and publishes to SwiftUI at most once per `16ms` frame.
     - **Universal `< 16ms` Action Busy-Lock Registry:** `busyActions: Set<String>` + per-action `Task` cancellation handles + `UIImpactFeedbackGenerator` haptic feedback + `client_action_id` UUID deduplication so tapping any button disables it in `< 16ms` and tapping `⏹ Hủy` aborts & restores Ready state immediately!
   - `Theme.swift` — Exact Bridge V2 Light Theme palette (`#F8FAFC`, `#FFFFFF`, `#E2E8F0`, `#2563EB`, `#16A34A`, `#D97706`, `#DC2626`, `#0F172A`), role badges, and reusable `BusyLockButton` / `StatusPill` / `CardContainer` SwiftUI components.
5. `v2-mobile-ios/BridgeMobile/Views/` (Matching All 9 Approved iPhone 13 UI Mockup Boards!):
   - `InteractionView.swift` (`Bảng 1`): Project & Task header pills, `● PC · seq #...` live badge, horizontal channel pills (`Kênh Chung`, `Codex`, `Hydrogen`, `Neon`, `Carbon`, `Flex`), Messenger right-aligned blue user bubbles (`#2563EB`), left-aligned agent cards with `📋 Chép` & `🌐 Dịch TV`, inline `Codex` DAG Plan Approval Card (`✓ Duyệt & Bắt đầu Quy trình` / `Chỉ tạo Kế hoạch`), `ScrollViewReader` bottom-anchor preservation (never jumps to top on tab switch!), and `📋 Lập kế hoạch` toggle composer.
   - `WorkflowsView.swift` (`Bảng 2`): Task selector, execution mode picker, primary `▶ Chạy Bước` with `< 16ms` busy lock + `⏹ Hủy`, contextual Root-Cause Banner (`REVISE / FAIL / Permission Escalation` with `🤖 Nhờ Codex Duyệt`, `✓ Cấp quyền`, `Giữ tệp hiện có`, `✓ Chốt Đạt & Bỏ qua Sửa đổi thừa`, `VCP Commit`), vertical DAG step cards, and iOS `.sheet` (`presentationDetents([.medium, .large])`) Step Inspector (`Nhiệm vụ`, `CX1..CX4` auto routing, `HG-01..07`, `3.600 B` evidence, `🌐 Dịch TV`, `📋 Chép Prompt`).
   - `AgentsView.swift` (`Bảng 3 - Trái`): 5-Slot segmented picker (`Codex · Hydrogen · Neon · Carbon · Flex`), connection card with `< 16ms` `Đang kết nối...` busy lock + red `⏹ Hủy kết nối`, `+ Tạo phiên sạch mới` (with custom label sheet), Session Picker sheet (`★ Yêu thích / Gần đây / Tất cả`), read-only auto `CX1..CX4` routing badge, Dual `5h / Tuần` Quota bars (`Codex Pro` & `Google AI Ultra`) with `↻`, and Pending Governance Approval cards.
   - `ArtifactsView.swift` (`Bảng 3 - Phải`): Project/Task/Category filter pills, `.bridge/` `.gitignore` status badge, live artifact list, and full Markdown Reader `.sheet` with `📋 Chép` & `🌐 Dịch TV`.
   - `PairingScannerView.swift` (`Bảng 4`): Native `AVCaptureSession` camera QR scanner for `bridgemobile://pair?...` + manual IP/PIN entry fallback (`482-915`) + instant Tailscale WireGuard verification card.
   - `SettingsView.swift` (`Bảng 5 – 9`): Complete Settings Hub + **all 9 dedicated subpages** (`1. Tổng quan`, `2. Kết nối & Đồng bộ` with QR scanner, `ntfy` push test & 1-tap `SideStore` refresh shortcut launcher `sidestore://` / `shortcuts://run-shortcut?name=Gia%20han%20Bridge`, `3. Đặc vụ 5 Slot`, `4. Quy trình` with live Amber constant-change warning card, `5. Thành phẩm .bridge`, `6. Không gian làm việc`, `7. Thực thi & Ngân sách 5/5/3/3/2`, `8. Bảo mật & VCP`, and `9. Nâng cao & 5 Nhóm Hằng số Khóa cứng`).
6. **Automated Cloud `.ipa` Builder & Setup Guide:**
   - `.github/workflows/build-bridge-mobile-ios.yml` — Zero-config GitHub Actions workflow on `macos-14` (`macos-latest`) that installs `xcodegen`, generates `BridgeMobile.xcodeproj`, runs `swift test` on the pure-Swift protocol/coalescer unit tests, builds unsigned `Release-iphoneos` (`CODE_SIGNING_ALLOWED=NO`), packages `Payload/BridgeMobile.app` into **`BridgeMobile.ipa`**, and uploads it as a downloadable GitHub Artifact!
   - `docs/v2/MOBILE_IPHONE13_SETUP_GUIDE.md` — Clear Vietnamese step-by-step checklist for when the user returns to their PC (pushing to a private GitHub repo to download `BridgeMobile.ipa`, installing via SideStore, importing the 3-action 1-tap "Gia hạn Bridge" iOS Shortcut, and subscribing to the private `ntfy` topic).

---

## 4. Required Automated Tests & Guardrails
- Add comprehensive Rust unit & integration tests in `v2/src/mobile_sync/tests.rs` (and `v2/src/main.rs`) covering:
  1. **Tailscale IP Firewall (`100.64.0.0/10` + `127.0.0.1` allowed; `192.168.1.50`, `10.0.0.5`, `8.8.8.8` strictly rejected!).**
  2. **Pure-Rust QR SVG generation (valid SVG output, non-empty finder patterns, deterministic encoding for `bridgemobile://pair?...`).**
  3. **One-time PIN/nonce pairing flow, wrong-PIN brute-force lockout, SHA-256 hashed token storage, and instant device revocation (`401 Unauthorized` after revoke).**
  4. **Monotonic `seq_id` catch-up (`GET /api/v1/sync?since_seq=N`), RFC 6455 WebSocket handshake + live push frame delivery, and bidirectional `POST /api/v1/command` idempotency (`client_action_id` deduplication across chat, plan approval, workflow control, and settings updates).**
- **Strict Guardrails (`DEC-144`):**
  - **ZERO edits** to `v2/Cargo.toml`, `v2/Cargo.lock`, V1 `crates/`, operational `AGENTS.md` / `.antigravity` / skill files, or `%LOCALAPPDATA%\BridgeV2\state\bridge-v2.sqlite`.
  - No mutating Git commands, no GUI window launches, no killing running `bridge-v2.exe`.
