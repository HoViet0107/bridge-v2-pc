# STAGE 3.5 — INTERACTION UI UPGRADE: FULL-RESPONSE COPY BUTTON, UNIFIED 5-AGENT GROUP CHAT SLOT, AND MESSENGER-STYLE RIGHT-ALIGNED USER BUBBLES

- **Status:** AUTHORIZED FOR IMMEDIATE EXECUTION (Stage 3.5 — Targeted Interaction UI & Timeline Projection Enhancement)
- **Coordinator & Independent Verifier:** Carbon
- **Implementation Executor:** Neon
- **Project Root:** `C:\Users\ADMIN\Videos\window-app\auto-vidisub\.future\codex-agy-bridge`
- **Implementation Directory:** `v2/`
- **Strictly Out of Scope (Explicit Product Authority Deferral):**
  - Do **NOT** modify permission/governance evaluation or blocked-step retry logic (`HG-07` / blocked permission loops — explicitly deferred by the Product Authority: *"còn có 1 cái nữa nhưng chưa cần xử lý liền đó là khi 1 agent bị blocked quyền... chưa cần làm ngay bây giờ"*).
  - Do **NOT** modify `v2/Cargo.toml`, `v2/Cargo.lock`, V1 `crates/`, Git staging/commits, operational `AGENTS.md` / `.antigravity` files, or the user's live SQLite DB (`%LOCALAPPDATA%\BridgeV2\state\bridge-v2.sqlite`).
  - Do **NOT** launch GUI windows, capture screenshots, or terminate running `bridge-v2.exe` processes.

---

## 1. Product Authority Requirements (3 Exact Enhancements on `InteractionPage`)

1. **1-Click Copy Button for Full Agent Responses (`Sao chép toàn bộ phản hồi của Agent`):**
   - Every completed message card in `Interaction` (`v2/ui/pages/interaction.slint`) — especially every Agent response (`msg.sender-kind != "you" && !msg.streaming && msg.body != ""`), and optionally subtle copy on user messages (`msg.sender-kind == "you" && msg.body != ""`) — must provide a crisp 1-click **`📋 Chép` / `✓ Đã chép`** (`Copy` / `✓ Copied`) pill button in the message header (right next to `🌐 Dịch sang Tiếng Việt`).
   - Clicking **`Chép`** copies the clean full message Markdown body (`msg.body`, i.e. `prose_body` without raw `bridge-plan` JSON fences, or if `msg.show-translation && msg.translated-vi != ""`, keep main `Chép` copying the agent response and optionally add a mini `Chép bản dịch` inside the Vietnamese translation box!) to the system clipboard and shows **`✓ Đã chép`** (`✓ Copied`) green feedback **only on that specific message card** (preventing identical short replies from lighting up multiple cards simultaneously, while preserving code-block `Copy` inside `MarkdownMessageView`!).

2. **Unified 5-Agent Group Chat Slot (`Kênh Chung · Nhóm 5 Agent`) in `Interaction`:**
   - Keep all **5 individual Agent Slot views** (`Codex`, `Hydrogen`, `Neon`, `Carbon`, `Flexible`) working **100% identically as today**:
     - Selecting `Codex` (`Slot 1`) shows **only** `Codex`'s isolated conversation (`Slot 1`'s messages only).
     - Selecting `Hydrogen`, `Neon`, `Carbon`, or `Flexible` shows **only** that individual slot's isolated conversation.
   - Add **1 new Unified Group Chat option** in `Interaction`'s `Slot:` dropdown (`slot-options`):
     - Option `id: "group"` (placed as the very first option in `interaction_slot_options` so it is immediately accessible at the top of the `Slot:` dropdown, followed by `codex`, `hydrogen`, `neon`, `carbon`, `flexible`):
       - Vietnamese label: **`Kênh Chung (Nhóm 5 Agent · Codex: <trạng thái>)`** (e.g. `Kênh Chung (Nhóm 5 Agent · Đã kết nối)`), subtitle: **`Gộp phản hồi cả 5 Agent theo thời gian · Nhắn trực tiếp với Codex`**.
       - English label: **`Group Chat (All 5 Agents · Codex: <state>)`**, subtitle: **`Chronological feed of all 5 Agents · Messages send to Codex`**.
     - Icon: `"agents"` (already defined in `v2/ui/components/icons.slint:26` as the multi-user group icon!).
   - **Exact Behavior inside Unified Group Chat (`interaction_group_chat == true`):**
     - **Timeline Content ("ai nói trước thì hiện trước"):**
       - Aggregates messages across **all 5 Agent Slots** (`SlotId::ALL`: `Codex`, `Hydrogen`, `Neon`, `Carbon`, `Flexible`) into one chronological group chat timeline!
       - Includes:
         - Every human user message (`sender_kind == "you"`). If the user sent a direct message to `Hydrogen` / `Neon` / `Carbon` / `Flexible`, show a subtle recipient tag in `timestamp`/`meta` (e.g. `→ Neon · ...` — note `user_meta` already says `"To Neon · <short_sid>"`!).
         - Every response from **all 5 Agents** (`Codex`, `Hydrogen`, `Neon`, `Carbon`, `Flexible` — `sender_kind == "agent"` or `"error"`), covering **both Direct Chat replies and all Orchestrated Workflow step responses** (including live streaming turns as each agent executes a workflow step!).
       - **Clean Filtering of Machine-Generated Governance Dispatch Blobs:**
         - Orchestrated workflow steps inject a 50-line machine prompt (`sender_kind == "bridge"`, `author == "Bridge Orchestrator"`, `[Bridge Governance v4.0.1 ...]`) into the target slot before the agent's reply.
         - In **individual slot views** (`Codex`, `Hydrogen`, `Neon`, `Carbon`, `Flexible`), keep existing message display unchanged so technical inspection still sees everything.
         - In **Unified Group Chat (`Kênh Chung`)**, **omit** `m.sender_kind == "bridge"` machine prompt blobs so the group chat stays clean and human-readable like a real Messenger group chat showing **User messages** + **All 5 Agents' actual responses**!
       - **True Chronological Ordering ("ai nói trước thì hiện trước"):**
         - Add `pub created_at_ms: i64` to `LiveMessage` in `v2/src/runtime/mod.rs`!
         - Populate `created_at_ms` deterministically everywhere `LiveMessage` is constructed:
           1. `push_message` (live direct turns & live orchestrated turns): `Utc::now().timestamp_millis()` (ensure assistant placeholder created right after user message gets `>= user_ms + 1` so an agent's reply always sorts strictly after the prompt that triggered it!).
           2. `live_message_from_persisted` (hydrated from SQLite `conversation_messages.created_at`): parse `rec.created_at` (`chrono::DateTime::parse_from_rfc3339(&rec.created_at).map(|dt| dt.timestamp_millis()).unwrap_or(0)`).
           3. `reconcile_history_messages` (hydrated from native Codex/AGY history):
              - If matched to an existing `LiveMessage` with `created_at_ms > 0`, preserve `existing[mi].created_at_ms`!
              - Else if `hm.timestamp` parses as RFC3339 or Unix seconds/millis, use that timestamp!
              - Else assign a deterministic historical timestamp baseline (e.g. `0` or session `updated_unix * 1000` if available, falling back to `(created_at_ms, seq_order, id)` tie-breaking) so native history messages without per-item timestamps never jump ahead of newer live turns (`created_at_ms > 0`)!
         - Sort key in `build_group_chat_messages(snap: &RuntimeSnapshot) -> Vec<LiveMessage>`:
           - Filter `m.sender_kind != "bridge"`.
           - Sort deterministically by `(m.created_at_ms, m.id)` (note: for messages hydrated before live turns with `created_at_ms == 0`, `(0, m.id)` preserves exact hydration/sequence order and places them before live timestamped messages; for all persisted SQLite messages and all live turns across all 5 slots, `created_at_ms` is real wall-clock epoch milliseconds, guaranteeing true **"ai nói trước thì hiện trước"** chronological order across `Codex`, `Hydrogen`, `Neon`, `Carbon`, and `Flexible`, even across app restarts!).
     - **Direct Communication with Codex + Plan Mode in Group Chat:**
       - When `interaction_group_chat == true`, the composer, draft buffer, connection status, `active-session-id` / `active-session-short`, `+ Thread mới` button, and **`✦ Yêu cầu Codex lập Kế hoạch` (`ask-plan-mode`)** toggle all bind directly to **`Slot 1 · Codex`**!
       - Sending a message in Group Chat sends directly to **`Slot 1 · Codex`** (and if `ask-plan-mode` is ON, appends the Plan Mode instruction so Codex returns an interactive **Workflow Plan Proposal Card** right inside the Group Chat timeline, where clicking `✓ Duyệt & Bắt đầu Quy trình` works identically to `Slot 1 · Codex`!).
       - Clicking an Agent card in the Right Inspector (`InspectorPanel` -> `select-agent-slot(idx)`) or `go_to_interaction(slot_idx)` from `Agents` / `Artifacts` / toast notifications switches cleanly to that specific individual slot (`interaction_group_chat = false`, `interaction_target_index = idx`), while selecting `"group"` in the `Slot:` dropdown enters `Kênh Chung` (`interaction_group_chat = true`, `interaction_target_index = 0`).

3. **Messenger-Style Right-Aligned User Messages (`Tin nhắn của tôi nằm bên phải khung chat`):**
   - Apply clean Messenger-style left/right chat alignment across `InteractionPage` (both in `Kênh Chung` and in individual Slot chats, so the entire chat UI is 100% consistent!):
     - **User messages (`msg.sender-kind == "you"`):**
       - Aligned to the **right** side of the conversation viewport:
         - Outer `HorizontalLayout` uses a flexible left spacer (`Rectangle { horizontal-stretch: 1; min-width: 72px; }`), followed by the right-aligned message column (`max-width: min(680px, (chat-sv.visible-width - 48px) * 0.78)` or clean percentage/stretch cap so short messages wrap compactly to their content width instead of stretching artificially across the whole screen, while long messages wrap neatly at ~`76%` viewport width!).
         - Let's verify Slint 1.19.1 bubble sizing carefully so short user messages like `"ok làm đi"` look crisp and compact on the right while multi-line user prompts wrap cleanly without clipping or zero-width collapse:
           - Compute `property <length> max-user-bubble-w: max(220px, (chat-sv.visible-width - 56px) * 0.76);`
           - Compute `property <length> max-agent-bubble-w: max(280px, (chat-sv.visible-width - 56px) * 0.88);`
           - For a user bubble (`msg.sender-kind == "you"`):
             - Measure natural single-line width or clamp card width cleanly: e.g., use an unclipped or `width: min(max-user-bubble-w, max(140px, user-probe.preferred-width + 28px))` (using a hidden `Text { visible: false; text: msg.body; font-size: 13px; }` single-line width probe — zero wrap on probe gives exact natural width of short messages, capped at `max-user-bubble-w`, while the visible `Text` inside the bubble sets `width: parent.width - 26px; wrap: word-wrap;`!). That guarantees:
               1. Short messages (`"Xin chào"`, `"Đồng ý phương án B"`) shrink-wrap tightly on the right like real Messenger!
               2. Long or multiline messages cap at `76%` width and word-wrap cleanly with zero horizontal overflow or clipping!
         - User header row above the bubble is right-aligned (`alignment: end`): subtle timestamp + copy icon/pill + **`Bạn`** (`You`) label (and optional `28×28px` user avatar on the far right, or clean Messenger style without redundant left avatar!). Keeping a crisp `28×28px` blue `"user"` avatar on the **far right** (or clean header `"Bạn"` on right) — let's place the compact `28×28px` `"user"` avatar on the **right** of the user bubble (`[Flexible Left Spacer] -> [Right-Aligned Header + Soft-Blue Bubble (#dbeafe / border #93c5fd, dark #0f172a crisp text)] -> [28px User Avatar]`), which mirrors the `32px` Agent Avatar on the **left** of Agent bubbles!
     - **Agent / Error / Bridge messages (`msg.sender-kind != "you"`):**
       - Aligned to the **left** side of the conversation viewport:
         - `[32px Distinct Per-Agent Avatar on Left]` (`codex`, `hydrogen`, `neon`, `carbon`, `flexible`, with subtle per-agent accent tint in Light Theme so the 5 agents are visually distinguishable at a glance in Group Chat!) -> `[Left-Aligned Header (Agent Name + Slot/Model Badge + Timestamp + 📋 Chép + 🌐 Dịch sang Tiếng Việt) + White Surface Markdown Card]` -> `[Right margin spacer min-width: 44px]` so agent cards clearly sit on the left side opposite the user's right-aligned bubbles!

---

## 2. Detailed Technical Design

### 2.1 `LiveMessage` Chronological Timestamp & Shared Message Keys (`v2/src/runtime/mod.rs` & `v2/src/main.rs`)

1. **`LiveMessage` (`v2/src/runtime/mod.rs`):**
   - Add `pub created_at_ms: i64` to `LiveMessage`.
   - Add helper `pub fn parse_rfc3339_or_unix_ms(raw: &str) -> i64`:
     - Parses RFC3339 (`chrono::DateTime::parse_from_rfc3339(trimmed).map(|dt| dt.timestamp_millis())`), or numeric Unix seconds/millis, returning `0` if empty/unparseable.
   - Add monotonic timestamp allocator on `RuntimeInner` (e.g. `last_live_msg_ms: i64`):
     ```rust
     fn alloc_live_msg_ms(&mut self) -> i64 {
         let now = Utc::now().timestamp_millis();
         let next = if now > self.last_live_msg_ms {
             now
         } else {
             self.last_live_msg_ms + 1
         };
         self.last_live_msg_ms = next;
         next
     }
     ```
     Use `alloc_live_msg_ms()` inside `push_message(...)` AND convert that exact timestamp (or `Utc::now().to_rfc3339()`) when writing `PersistedMessageRecord.created_at` so in-memory `created_at_ms` and SQLite `created_at` never drift, and consecutive messages (like user prompt + streaming assistant placeholder, or fast workflow handoffs across `Neon -> Carbon -> Codex`) have strictly increasing `created_at_ms`!
   - In `live_message_from_persisted`:
     - Set `created_at_ms: parse_rfc3339_or_unix_ms(&rec.created_at)`.
   - In `reconcile_history_messages`:
     - If `matched_idx` is `Some(mi)` and `existing[mi].created_at_ms > 0`, preserve `existing[mi].created_at_ms` (and preserve `existing_created_at` in `to_persist` instead of overwriting `created_at` with `now_str`, though note SQLite `ON CONFLICT(message_uid) DO UPDATE` already preserves `conversation_messages.created_at`!).
     - Otherwise, parse `hm.timestamp.as_deref().map(parse_rfc3339_or_unix_ms).unwrap_or(0)`.

2. **Shared Per-Message Key Between Individual Slot View and Group Chat (`v2/src/main.rs`):**
   - Notice line `3061` of `v2/src/main.rs` currently writes:
     `let msg_key = format!("msg:{}:{}", target_slot_id.id_str(), msg_uid_part);`
   - Change `target_slot_id.id_str()` to:
     ```rust
     let msg_slot_str = if m.slot_id.trim().is_empty() {
         target_slot_id.id_str()
     } else {
         m.slot_id.as_str()
     };
     let msg_key = format!("msg:{}:{}", msg_slot_str, msg_uid_part);
     ```
   - Why this is crucial:
     - For individual slots, `m.slot_id` is already identical to `target_slot_id.id_str()`, so `100%` of existing SQLite `message_translations` cache keys remain valid!
     - In **Unified Group Chat**, a `Neon` message has `m.slot_id == "neon"` (`msg:neon:...`), a `Carbon` message has `msg:carbon:...`, and a `Codex` message has `msg:codex:...` — so translating a reply in Group Chat automatically shows as translated when viewing `Neon`'s individual slot, and vice versa!
   - Also check `MarkdownRenderCache` (`cache.get_or_parse(m.id, &prose_body, m.streaming)`): `m.id` is allocated from `RuntimeInner.next_msg_id` which is already globally unique across all 5 slots!

3. **Group Chat Selection & Projection (`v2/src/state/mod.rs` & `v2/src/main.rs`):**
   - In `UiShellState` (`v2/src/state/mod.rs`):
     - Add `pub interaction_group_chat: bool` (default `false`; also persist/restore `"interaction_group_chat"` `"true" | "false"` via `update_app_setting` if convenient, or keep in `UiShellState` — persisting via `update_app_setting("interaction_group_chat", ...)` and reading from `app_settings` or keeping default `true`/`false`: let's default to `false` or restore if saved, and keep all existing unit tests expecting `interaction_target_index == 0` working cleanly!). Wait: check existing tests in `v2/src/main.rs`! If any test inspects `interaction_slot_options`, let's check `v2/src/main.rs` tests before altering indices, or support both cleanly.
   - Let's check `SelectDropdown` callback for `Slot:` in `InteractionPage`:
     - Add `in property <bool> is-group-chat: false;` and `in property <bool> is-codex-recipient: true;` on `InteractionPage` (and matching `interaction-is-group-chat` / `interaction-is-codex-recipient` on `MainWindow` in `app.slint`), plus `callback select-target-slot-option(int, string);` (passing `(idx, id)` from `SelectDropdown`!).
     - Keep `select-target-slot(int)` for `0..=4` callers (`InspectorPanel.select-agent-slot(idx)` -> switches `s.interaction_group_chat = false; s.interaction_target_index = idx;`).
     - In `on_select_target_slot_option(move |_opt_idx, opt_id)`:
       - If `opt_id.as_str() == "group"`:
         - Save current slot's draft, set `s.interaction_group_chat = true`, `s.interaction_target_index = 0` (`SlotId::Codex`), load `SlotId::Codex`'s draft!
       - Else (`"codex" | "hydrogen" | "neon" | "carbon" | "flexible"`):
         - Map `slot_id_from_str(opt_id.as_str())`, save previous slot's draft, set `s.interaction_group_chat = false`, `s.interaction_target_index = next_slot.as_index()`, load `next_slot`'s draft!
   - In `interaction_slot_options`:
     - Option `0`: `id: "group"` — `Kênh Chung (Nhóm 5 Agent · <trạng thái Codex>)` / `Group Chat (All 5 Agents · <Codex state>)`
     - Options `1..=5`: `Codex`, `Hydrogen`, `Neon`, `Carbon`, `Flexible` (`id: sid.id_str()`).
     - Add `interaction_slot_dropdown_index: i32` (or set `ui.set_interaction_target_index(if state.interaction_group_chat { 0 } else { (state.interaction_target_index + 1) as i32 })`? **NO!** Do NOT shift `interaction_target_index` by `+1`, because existing code/tests read `ui.get_interaction_target_index()` expecting `0..=4` for `SlotId::from_index(...)`!).
     - Instead: keep `interaction-target-index` strictly `0..=4` (`0 = Codex .. 4 = Flexible`), and add a dedicated `in property <int> slot-dropdown-index: 1;` (`interaction-slot-dropdown-index` on `MainWindow`: `0` when `interaction_group_chat == true`, or `target_slot_id.as_index() as i32 + 1` when `interaction_group_chat == false`)!
     - And set `is-codex-recipient: true` whenever `state.interaction_group_chat || target_slot_id == SlotId::Codex` (`target_slot_id` is already `SlotId::Codex` when `interaction_group_chat == true`!).
     - That way:
       - `ui.get_interaction_target_index()` is **always** `0..=4` (`0` = `Codex` in both Group Chat and Codex view)!
       - `+ Thread mới` (`if root.is-codex-recipient && !root.target-sending`) and `✦ Yêu cầu Codex lập Kế hoạch` (`if root.is-codex-recipient`) work in **both** `Slot 1 · Codex` and `Kênh Chung · Nhóm 5 Agent`!
       - Sending a message, cancelling, editing draft, creating `+ Thread mới`, and Plan Proposal Cards all target `Slot 1 · Codex` seamlessly!
       - `InteractionScrollTrack::observe`: pass a distinct conversation key for Group Chat (e.g. `session_key = format!("group_all:{}", codex_sid)`) so switching between `Slot 1 · Codex` (Codex-only messages) and `Kênh Chung` (all 5 agents' messages) triggers `conversation_changed = true` and jumps cleanly to the latest message!
       - In Group Chat mode, `history-has-more` / `history-loading`: bind to `Codex`'s `history_has_more` / `history_loading` (so `Tải tin nhắn cũ hơn` loads older Codex thread history if available).

### 2.2 Per-Message Full-Response Copy Button (`📋 Chép` / `✓ Đã chép`)

- Currently `MainWindow.copied-notice-code` stores the copied text string, and `MarkdownMessageView` compares `root.copied-notice-code == blk.raw-code` for code-block copy feedback, while `InspectorPanel` checks `root.copied-feedback != ""`.
- To make per-message **`📋 Chép` -> `✓ Đã chép`** highlight **only** the exact clicked message card (and auto-clear after `2.2` seconds so it feels crisp and responsive):
  - Add `in-out property <string> copied-message-key: "";` on `MainWindow` (`app.slint`) and `in property <string> copied-message-key: "";` + `callback copy-message(string, string);` (`(message_key, text)`) on `InteractionPage` (`interaction.slint`).
  - In `v2/src/main.rs`, wire `ui.on_copy_message(move |msg_key, txt| { ... })`:
    - Copies `txt` to system clipboard via `arboard::Clipboard::new()`.
    - Sets `ui.set_copied_message_key(msg_key)` and starts a `2200ms` `Timer::single_shot` (guarded by an `AtomicU64` generation counter just like `TOAST_GENERATION`) that clears `copied_message_key` back to `""`!
  - On **every Agent / Error / Bridge message header** in `InteractionPage` (when `!msg.streaming && msg.body != ""`):
    - Render a compact `22px`-tall pill button right next to `🌐 Dịch sang Tiếng Việt`:
      - Icon: `"check"` when `root.copied-message-key == msg.message-key`, else `"copy"`.
      - Label:
        - When `root.copied-message-key == msg.message-key`: `I18n.vi ? "Đã chép" : "Copied"` (green `#ecfdf5` bg, `#bbf7d0` border, `Theme.status-green` text/icon).
        - Otherwise: `I18n.vi ? "Chép" : "Copy"` (clean `#f8fafc` / hover `#eef2f7` surface, `Theme.border-subtle` border, `Theme.text-secondary` text/icon).
      - Clicked: `root.copy-message(msg.message-key, msg.body);`
  - Inside the **Vietnamese Translation Box** (`if msg.translated-vi != "" && msg.show-translation`):
    - Also add a compact **`Chép bản dịch` / `Đã chép`** mini pill in the translation box header (`key = msg.message-key + ":vi"`, copying `msg.translated-vi`) so if the user translated an English response to Vietnamese, they can copy either the original response OR the Vietnamese translation in 1 click!
  - On **User messages** (`msg.sender-kind == "you" && msg.body != ""`):
    - Include a subtle compact `Chép` / `Đã chép` mini pill in the right-aligned user header as well (`root.copy-message(msg.message-key, msg.body)`), handy when re-sending or copying a previous prompt.

### 2.3 Distinct Per-Agent Visual Identity in Group Chat & Messenger Right-Aligned User Bubbles (`v2/ui/pages/interaction.slint`)

- In `InteractionPage` (`v2/ui/pages/interaction.slint`):
  1. **Right-Aligned User Message Row (`if msg.sender-kind == "you"`):**
     - `HorizontalLayout { spacing: 10px; alignment: end; ... }`:
       - Left flexible spacer: `Rectangle { horizontal-stretch: 1; min-width: 64px; }`
       - Right-aligned message column (`VerticalLayout { spacing: 4px; horizontal-stretch: 0; ... }`):
         - Hidden single-line width probe (`user-probe := Text { visible: false; width: 0px; height: 0px; text: msg.body; font-size: 13px; }` — WAIT: in Slint, setting `width: 0px` overrides `preferred-width`! Instead, put `user-probe := Text { visible: false; text: msg.body; font-size: 13px; }` inside a `0px × 0px` clipped overlay `Rectangle { width: 0px; height: 0px; clip: true; user-probe := Text { text: msg.body; font-size: 13px; } }` so `user-probe.preferred-width` reflects the true unconstrained natural text width without affecting layout!).
         - Compute `property <length> max-user-w: max(240px, (chat-sv.visible-width - 88px) * 0.74);`
         - Compute `property <length> bubble-w: clamp(user-probe.preferred-width + 30px, 140px, max-user-w);`
         - Header row (`HorizontalLayout { spacing: 7px; alignment: end; }`):
           - Timestamp (`msg.timestamp`, `11px`, `Theme.text-subtle`).
           - Subtle `Chép` / `✓ Đã chép` mini pill (`20px` height).
           - Author label: `I18n.vi ? "Bạn" : "You"` (`12px`, `font-weight: 700`, `#1d4ed8`).
         - Messenger User Bubble (`Rectangle`):
           - `width: bubble-w;` (aligned to the right end of the column via `HorizontalLayout { alignment: end; Rectangle { width: bubble-w; ... } }`).
           - `border-radius: 14px; border-top-right-radius: 4px;` (note: verify if Slint 1.19.1 `Rectangle` supports `border-top-right-radius`; `markdown_view.slint:167` already uses `border-top-left-radius` and `border-bottom-left-radius`, so individual corner radii ARE supported in Slint 1.19.1!).
           - Light-Theme Messenger palette: `background: #dbeafe;` (crisp soft sky-blue), `border-width: 1px; border-color: #bfdbfe;`, text `color: #0f172a;` (`13px`, `wrap: word-wrap`).
       - Far-right `28×28px` circular `"user"` avatar (`background: #dbeafe; border-color: #93c5fd; VectorIcon { kind: "user"; stroke-color: #1d4ed8; }`).
  2. **Left-Aligned Agent / System / Error Message Row (`if msg.sender-kind != "you"`):**
     - `HorizontalLayout { spacing: 11px; ... }`:
       - Left `32×32px` circular Agent Avatar with subtle per-slot Light-Theme identity so the 5 agents are immediately distinguishable in `Kênh Chung`:
         - `codex`: `#f1f5f9` bg, `#cbd5e1` border, `#0f172a` icon
         - `hydrogen`: `#eff6ff` bg, `#bfdbfe` border, `#2563eb` icon
         - `neon`: `#ecfdf5` bg, `#a7f3d0` border, `#059669` icon
         - `carbon`: `#f5f3ff` bg, `#ddd6fe` border, `#7c3aed` icon
         - `flexible`: `#fffbeb` bg, `#fde68a` border, `#d97706` icon
         - `error`: `Theme.status-red-bg`, `Theme.status-red-border`, `Theme.status-red` icon
       - Message column (`VerticalLayout { horizontal-stretch: 1; min-width: 0px; spacing: 5px; }`):
         - Header row:
           - `msg.author` (`12.5px`, `font-weight: 700`, `Theme.text-primary`)
           - In Group Chat (`root.is-group-chat && msg.slot-id != ""`), optionally show a subtle slot role tag or rely on `msg.author` + `msg.model-badge` (note `msg.author` is already `"Codex"`, `"Hydrogen"`, `"Neon"`, `"Carbon"`, `"Flexible"` and `msg.model-badge` shows the model + effort!).
           - `msg.timestamp` (`11px`, `Theme.text-subtle`)
           - `Streaming` / `Error` pill if applicable
           - `Rectangle { horizontal-stretch: 1; }`
           - **`📋 Chép` / `✓ Đã chép`** button (`if !msg.streaming && msg.body != ""`)
           - **`🌐 Dịch sang Tiếng Việt`** button (`if msg.can-translate && !msg.streaming`)
         - Card (`border-radius: 12px; border-top-left-radius: 4px; background: Theme.bg-surface; border-width: 1px; border-color: Theme.border-subtle;`) containing streaming indicator, `MarkdownMessageView`, Vietnamese translation box (with its own `Chép bản dịch` pill), and Codex Workflow Plan Proposal Card (`if msg.has-plan`).
       - Right visual separation margin (`Rectangle { width: 44px; horizontal-stretch: 0; }`) so left-aligned Agent bubbles never collide visually with the right edge where the user's own Messenger bubbles sit!
  3. **Group Chat Empty State Banner (when `root.messages.length == 0` in `Kênh Chung`):**
     - When `root.is-group-chat` is `true` and `root.messages.length == 0`, show a clear Vietnamese/English welcome card explaining:
       - *"Kênh Chung hiển thị toàn bộ phản hồi của cả 5 Agent (Codex, Hydrogen, Neon, Carbon, Flexible) theo đúng thứ tự thời gian ai nói trước hiện trước. Khi bạn nhắn tin tại đây, tin nhắn sẽ gửi trực tiếp tới Codex (hỗ trợ bật ✦ Yêu cầu Codex lập Kế hoạch)."*

---

## 3. Required Unit Tests & Build Deliverables

1. **Inspect existing `Interaction` tests in `v2/src/main.rs` first** so no existing assertion breaks when `slot-options` gains the `"group"` entry at index `0` (update or keep `interaction_target_index` `0..=4` invariant intact!).
2. **Add dedicated Stage 3.5 automated unit tests (`v2/src/main.rs` / `v2/src/runtime/mod.rs`):**
   - `stage35_group_chat_merges_all_5_agents_chronologically_and_filters_machine_prompts`:
     - Populate messages across `Codex`, `Hydrogen`, `Neon`, `Carbon`, and `Flexible` (including human `"you"` prompts, `"agent"` replies across direct chat and workflow steps, and `"bridge"` raw `[Bridge Governance ...]` dispatch prompts) with interleaved `created_at_ms` timestamps.
     - Assert `build_group_chat_messages(&snap)`:
       1. Includes `100%` of human `"you"` messages and `100%` of responses from all 5 agents (`Codex`, `Hydrogen`, `Neon`, `Carbon`, `Flexible`).
       2. Excludes raw `"bridge"` machine governance prompt blobs (while individual slot `snap.slot(SlotId::Neon).messages` still retains them intact!).
       3. Orders every message strictly chronologically ("ai nói trước thì hiện trước") by `(created_at_ms, id)`.
   - `stage35_individual_slots_remain_strictly_isolated_and_share_translation_keys_with_group_chat`:
     - Verify `Slot 1 · Codex` view still contains **only** Codex messages (zero leakage from `Hydrogen`/`Neon`/`Carbon`/`Flexible`), while `msg_key` (`msg:<slot_id>:<uid>`) matches identically between individual slot projection and Group Chat projection.
   - `stage35_group_chat_dropdown_routes_composer_and_plan_mode_to_codex`:
     - Verify `interaction_slot_options` contains `6` options (`group` + `5` individual slots), `interaction_target_index` stays `0..=4`, `is_codex_recipient` is `true` in both `group` and `codex` modes (and `false` in `hydrogen`..`flexible`), and `Inspector` / `go_to_interaction` switches back to individual slot mode cleanly.
3. **Verification & Portable Build:**
   - Run `cargo test` in `v2/` -> must pass `100%` with **`0` compiler warnings**.
   - Run `powershell -ExecutionPolicy Bypass -File scripts/build-portable-release.ps1` in `v2/` -> rebuilds `v2/target/release/bridge-v2.exe`, `v2/dist/Bridge-V2-0.2.0-windows-x64/bridge-v2.exe`, `.zip`, and `SHA256SUMS.txt`.
