# Bridge V2 — Development Coordination Handover Record

- **Last Updated:** 2026-12-14
- **External Development Coordinator & Independent Reviewer:** Carbon
- **Primary Alignment & Selective Retrieval Anchor:** `docs/v2/implementation/V2_MASTER_ALIGNMENT_PLAN.md` *(Read this file FIRST before scoping or implementing any remaining stage — records the full Phase 1–10 V2 audit, termination of V1 comparison, the 3-Stage completion roadmap, auto Model/Effort/Role routing, 3-layer Vietnamese localization + lightweight on-demand AGY sidecar translator, and the selective `docs/v2/research/more-sources/` + `10-sources/` retrieval index).*
- **Purpose:** Concise operational continuity record for coordinating remaining Bridge V2 development phases. This document does **not** supersede approved research decisions (`docs/v2/DECISION_LOG.md`, `DEC-001`–`DEC-149`) and does **not** modify active native Agent instruction files.

---

## 1. External Development Team & Responsibilities

| Role | Actor | Responsibilities | Hard Boundaries |
|---|---|---|---|
| **Product Authority** | User | Final product decisions, requirement/scope authorization, **direct manual desktop UI acceptance testing** (guided by Carbon's complete all-in-one step-by-step checklist), phase acceptance, release & Git remote/deployment approval | Sole authority to accept a phase or authorize progression to the next phase |
| **Development Coordinator & Technical Reviewer** | **Carbon** *(external coordination role)* | Maintain continuity, analyze requirements selectively, scope phases, author copy-ready English assignments for Neon/Hydrogen, audit actual source code, run automated/adversarial Rust tests & cryptographic rule/DB integrity checks, and provide **one complete all-in-one step-by-step manual desktop test guide in Vietnamese** for the Product Authority | Does **not** perform implementation by default; does **not** run automated Win32 mouse/window UI scripts for app acceptance (Product Authority performs manual desktop UI testing directly); does **not** replace `Codex` inside Bridge V2's internal architecture |
| **Implementation Agents** | **Neon** & **Hydrogen** | Implement authorized phase features/fixes inside `v2/`, perform code-logic verification, run automated unit/integration tests (`cargo test`), compile release binary (`cargo build --release`), and produce concise code/test evidence | Assigned dynamically (prefer single-agent execution when one agent suffices); **do NOT launch live desktop app UI tests or capture UI screenshots** (Product Authority tests the real app directly); cannot self-certify or expand authorized phase scope |

> **Internal vs External Architecture Distinction:** Carbon's appointment as external development coordinator leaves Bridge V2's approved internal 5-slot architecture (**`Codex`**, **`Hydrogen`**, **`Neon`**, **`Carbon`**, **`Flexible`**) completely unchanged. Inside Bridge V2, **`Codex` (`Slot 1 · DA2`)** retains Chief Technical Supervisor, planning, prompt authoring, technical acceptance, and mandatory final workflow review (`DDS-P25`), with no automatic model fallback (`DEC-023`).

---

## 2. Approved Product & Technical Constraints

- **Product Positioning (`DEC-054`, `DEC-149`):** Personal single-user Windows 11 x64 desktop application for coordinating Codex and Antigravity — **not** an enterprise SaaS or distributed orchestration platform. Apply **KISS**, **YAGNI**, selective V1 connection reuse (`X.20`), incremental delivery, and risk-driven verification.
- **Research Baseline Status (`DEC-149`):** Administratively closed (`150/150` subsections across Modules I–X + VCP Addendum). Retrieve requirements selectively via indexes; resolve open unknowns (`POC-01`–`POC-74`, `C01`–`C10`) only when directly required by an active implementation feature.
- **Mandatory Stack (`v2/` only; preserve V1 untouched):**
  - Rust + **Slint `1.19.1`** + Tokio + SQLite (`rusqlite`, WAL) + consistent **Light Theme**.
  - Native CLI integrations (`codex app-server`, `agy --acp`) with lazy per-slot child processes (`CREATE_NO_WINDOW`) and native login reuse (zero stored credentials or hidden reasoning).
  - **Prohibited:** Tauri, Electron, WebView2, browser/HTML/JS frontends, Node.js runtime, unnecessary IPC/HTTP daemons, or unapproved Cargo dependencies.
- **Core UI Structure:** `Interaction` (sole chat/conversation surface), `Workflows` (n8n-style visual execution tracking created via Codex communication), `Agents` (5-slot configuration, session picker, and governance controls — no duplicate chat), `Artifacts` (logical Bridge work products/plans/reports/evidence — not a raw source file browser), and `Settings` (9 Light-Theme categories).

---

## 3. Implementation Roadmap & Current Acceptance Status

| Phase | Scope | Status | Notes |
|---|---|---|---|
| **Phase 1** | Application Shell & UI Foundation | **`ACCEPTED`** | Clean Rust + Slint `1.19.1` Light Theme shell & 5 pages |
| **Phase 2** | Native Runtime Integration | **`ACCEPTED`** | Working native Codex & AGY connections, quota/auth diagnostics |
| **Phase 3** | Persistent Agent Slots & Sessions | **`ACCEPTED`** | 5 persistent slots, Session Picker, Favorites, native history pagination, native inline Markdown (`DEF-01`–`DEF-04` verified fixed) |
| **Phase 4** | Agent Rules & Governance Engine | **`ACCEPTED`** | Accepted by Product Authority on 2026-12-12 (`DEF-P4-01`–`DEF-P4-06` verified fixed by Carbon; Ruleset `v4.0.1`, SQLite `v4`) |
| **Phase 5** | Runtime Orchestration & Adaptive Routing | **`ACCEPTED (STAGE 1)`** | Automated `Model + Effort + Role` resolver (`CX1..CX4`), progressive escalation, 100% `I18n.vi` localization + isolated AGY translator sidecar (`84/84` tests) |
| **Phase 6** | Token & Context Optimization | **`VERIFIED (STAGE 2)`** | `PAM01 Full` vs `PAM02 Delta` continuation, **Blind-First Independent Verification**, collapsible Step Prompt Inspector |
| **Phase 7** | Workflow Execution & VCP | **`VERIFIED (STAGE 2 & 3)`** | Multi-task `1..N` DAG plans, scoped native ACP `"allow_once"` file-write mediation (`VIII.8`), byte-exact `SHA-256` VCP Local Commit (`EIC12`) |
| **Phase 8** | Artifacts, Settings & Persistence | **`VERIFIED (STAGE 2, 3 & 3.2)`** | SQLite `v9` (`WAL`), durable `artifacts_registry`, structured multi-plan `.bridge/plans/<date>_<task>_<slug>/` + `INDEX.md` & `.gitignore` management, Win32 audio chime + bottom-right corner toast, safe task cleanup, `2,000`-row `slot_journal` cap |
| **Phase 9** | Integration Testing & Optimization | **`VERIFIED (STAGE 3.1–4B · 27/27 AUDIT ITEMS)`** | **`121/121`** automated unit/contract/concurrency/E2E tests passing in **`10.00s`** (`0` warnings), including **Stage 4B** persistent `WAL` SQLite connection (`3.7x` speedup, $O(1)$ journal pruning, atomic `persist_*_atomic` transactions), `CoalescedUiSyncQueue` 60fps UI frame coalescing with lossless notifications, zero `std::fs` disk I/O in UI projection (`CachedWorkspaceFsInfo` + memoized Codex plan cache), and zero SQLite/SHA-256 calls under `inner.lock()`; **Stage 4A** zero UI-thread blocking (`< 1ms` async dispatch), universal `< 16ms` button busy-locks & `"Đang hủy…"` / `⏹ Hủy kết nối` cancellation restoring Ready state, bounded subprocess timeouts (`60s` DA2, `90s` Translator, `15s` Quota, `5s` post-cancel kill, `<= 3s` window shutdown); durable user-configurable operational constants (`3600` B handover, `2`-failure reassessment, `5/5/3/3/2` budget caps + reset, `180`s translator timeout, `6`s toast, `2000` journal rows) with Amber Risk Warnings & locked safety invariants; `3,600`-byte structured evidence handover, explicit root-cause banner/Inspector reasons & 1-click `DA3` Fast-Track Acceptance (`✓ Chốt Đạt & Bỏ qua Sửa đổi thừa`); 3-Tier Autonomous Permission Escalation (`Bridge DA0 -> Codex DA2 -> User DA3`); Unified 5-Agent Group Chat (`Kênh Chung`); strict `Gemini 4` fixed-slot model lock; and dual live `5h` + `Weekly` quota trackers |
| **Phase 10** | Packaging & Release | **`PRODUCTION_READY_FOR_USER_ACCEPTANCE`** | Standalone Portable Windows 11 x64 package with custom embedded multi-DPI PE `.exe` & window icon (`square.jpg`) assembled & SHA-256 verified at `v2/dist/Bridge-V2-0.2.0-windows-x64/` (`bridge-v2.exe` SHA-256: `8c80eeb78c7c6b5b8c5f3b366bb3c65ffacd1516c9a7bdf0495147828c1c128c`) + `.zip` (`98f7fc6c6b621d682953a5511c8c1158c097900374c2fb30262d97f059c2c0a0`) |

---

## 4. Native Rule File Isolation Policy (Mandatory)

- **Touch-Nothing Operational Rule:** Existing operational native instruction and skill files (`AGENTS.md`, `ANTIGRAVITY.md`, `CLAUDE.md`, `.antigravity/*`, `.agents/**`, and `~/.codex/AGENTS.md`) must **never** be modified, overwritten, deleted, or replaced without separate explicit Product Authority activation approval.
- **Exclusive Staging Path:** When Bridge V2 static native rule files are authored in a future authorized scope (`DEC-144`, Strategy `M-C`), they must be staged **exclusively** under `docs/v2/rules/` (`docs/v2/rules/AGENTS.md` and `docs/v2/rules/.antigravity/rules/...`) without automatic runtime discovery or deployment.

---

## 5. Immediate Pending Tasks & Key Phase 5+ Carryover Notes

1. **Immediate Task:** Await Product Authority manual desktop acceptance of **Phase 5 + Phase 5.5** on `v2/target/release/bridge-v2.exe` (`SHA-256: 88A69087...`). Once accepted by the Product Authority, scope and assign **Phase 6 (`Token & Context Optimization`)**.
2. **Important Deferred / Carryover Items for Subsequent Phases:**
   - **Atomic Dispatch + Ownership Lock (Phase 5):** Automated task dispatch must execute permission evaluation, `Once`-approval consumption, `ExclusiveWriter` acquisition, and durable intent persistence inside one atomic critical section, and canonicalize existing workspace root directories (`std::fs::canonicalize`) to collapse Windows 8.3/junction/symlink aliases.
   - **Runtime Suspension & Machine-Observed Reconciliation (Phase 5/7, `REV-R141–152`):** Automated execution suspension must verify actual child-process tree stop confirmation (`stop request != confirmed stop`) and bind workspace diff observations (`git status`/file hashes) before clearing a `Suspended` hold.
   - **Candidate File-Digest Binding for VCP (Phase 7, `VET-P01–26`):** Actual Bridge `DA0` VCP local commit execution must bind `VerificationReferenceRecord` to exact candidate file paths and SHA-256 content digests so post-verification edits invalidate commit eligibility automatically.
   - **Deferred UI Polish:** Minor conversation inline-wrap cosmetics and `Agents -> Role & Policies` bottom scroll-edge clipping (`UIP-P4-01`..`03`) remain deferred to UI Polish.

---

## 6. Authoritative Reference Index (Selective Retrieval)

- **Index & Decisions:** `docs/v2/README.md`, `docs/v2/DECISION_LOG.md` (`DEC-001`–`DEC-149`), `docs/v2/RESEARCH_PROGRESS.md`, `docs/v2/TECHNICAL_UNKNOWNS.md`
- **Core Architecture & Governance Specs:** `docs/v2/research/01-agent-roles.md`, `04-task-lifecycle.md`, `05-context-management.md`, `06-quality-assurance.md`, `07-decision-escalation.md`, `08-autonomous-execution.md`, `09-agent-rules.md`, `10-application-design.md` (`docs/v2/module-10/`)
- **UI Visual References:** `docs/v2/design/ui/01-interaction.png` .. `13-interaction-dashboard.png`
- **Verification History:** `docs/v2/verification/phase-02-03-final-retest/`, `phase-04-implementation/`, `phase-04-acceptance/`, `phase-04-defect-correction/`, `phase-04-final-retest/`, `phase-05-implementation/`, `phase-05-acceptance/`, `phase-05-defect-correction/`, `phase-05-final-retest/`, `phase-05-5-ui-sync/`, `phase-05-5-acceptance/`
