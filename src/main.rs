#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod adapters;
mod governance;
mod markdown;
mod mobile_sync;
mod orchestration;
mod runtime;
mod state;
mod storage;

use slint::Model;
use adapters::{
    ProviderKind, QuotaSnapshot, QuotaWindow, SessionAvailability, SessionSummary,
    SlotConnectionState, SlotOperationState,
};
use chrono::{Local, TimeZone, Timelike, Utc};
use governance::{
    AgentRole, ApprovalActor, ApprovalCondition, ApprovalScope, ApprovalStatus, AuthorityTier,
    GovernanceEngine, OwnershipMode, OwnershipState, RuleEffect,
};
use markdown::{MarkdownRenderCache, ParsedInlineRun, ParsedMdBlock, SafeLinkAction};
use orchestration::plan::{
    append_plan_mode_instruction_with_docs, extract_plan_from_markdown, WorkflowPlanProposal,
};
#[cfg(test)]
use orchestration::plan::append_plan_mode_instruction_localized;
use orchestration::{
    BudgetReservationState, ExecutionMode, OperationKind, OperationState,
    OrchestrationControlState, TaskState, WaitingReason,
};
use runtime::bridge_docs::GitignoreBridgeStatus;
use runtime::translator::translation_source_hash;
use runtime::{
    format_session_title_with_label, short_id, AgentSlotRuntimeView, RuntimeManager,
    RuntimeSnapshot, SlotId,
};
use slint::{ModelRc, PhysicalPosition, SharedString, Timer, VecModel};
use state::demo_data::{APPROVED_AGENT_SLOTS, DEMO_AUX_ROWS, SETTINGS_CATEGORIES};
use state::{AppPage, UiShellState};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use storage::{
    clamp_evidence_handover_bytes, clamp_max_journal_rows, clamp_mobile_sync_port,
    clamp_reassessment_threshold, clamp_shared_budget_limit, clamp_toast_duration_secs,
    clamp_translator_timeout_secs, default_shared_budget_limit, generate_random_ntfy_topic,
    inspect_project_workspace_status, is_quiet_hours_active, sanitize_bridge_docs_folder,
    sanitize_hhmm_time, sanitize_mobile_ntfy_server, sanitize_mobile_ntfy_topic,
    should_allow_notification_now, AppSettingsRecord, NotificationRecord,
    RegisteredProjectRecord, StateStore,
    DEFAULT_EVIDENCE_HANDOVER_MAX_BYTES, DEFAULT_MAX_RETAINED_JOURNAL_ROWS,
    DEFAULT_REASSESSMENT_FAILURE_THRESHOLD, DEFAULT_TOAST_DURATION_SECS,
    DEFAULT_TRANSLATOR_IDLE_TIMEOUT_SECS, MAX_EVIDENCE_HANDOVER_MAX_BYTES, MAX_MOBILE_SYNC_PORT,
    MAX_REASSESSMENT_FAILURE_THRESHOLD, MAX_SHARED_BUDGET_LIMIT, MAX_TOAST_DURATION_SECS,
    MAX_TRANSLATOR_IDLE_TIMEOUT_SECS, MIN_EVIDENCE_HANDOVER_MAX_BYTES, MIN_MOBILE_SYNC_PORT,
    MIN_REASSESSMENT_FAILURE_THRESHOLD, MIN_RETAINED_JOURNAL_ROWS, MIN_SHARED_BUDGET_LIMIT,
    MIN_TOAST_DURATION_SECS, MIN_TRANSLATOR_IDLE_TIMEOUT_SECS, UPPER_MAX_RETAINED_JOURNAL_ROWS,
};

slint::include_modules!();

/// Authoritative per-slot draft storage keyed by `(SlotId, bound_session_id)` so switching slots
/// or rebinding sessions NEVER leaks unsent prompts between Hydrogen, Carbon, Neon, Codex, or Flexible.
#[derive(Debug, Default)]
struct SlotDraftStore {
    drafts: HashMap<(SlotId, String), String>,
}

impl SlotDraftStore {
    fn key(slot_id: SlotId, session_id: &str) -> (SlotId, String) {
        (slot_id, session_id.trim().to_string())
    }

    fn get(&self, slot_id: SlotId, session_id: &str) -> String {
        self.drafts
            .get(&Self::key(slot_id, session_id))
            .cloned()
            .unwrap_or_default()
    }

    fn set(&mut self, slot_id: SlotId, session_id: &str, text: String) {
        let k = Self::key(slot_id, session_id);
        if text.is_empty() {
            self.drafts.remove(&k);
        } else {
            self.drafts.insert(k, text);
        }
    }

    fn clear(&mut self, slot_id: SlotId, session_id: &str) {
        self.drafts.remove(&Self::key(slot_id, session_id));
    }
}

fn slot_bound_session_key(slot: &AgentSlotRuntimeView) -> &str {
    if !slot.active_session_id.is_empty() {
        slot.active_session_id.as_str()
    } else {
        slot.selected_session_id.as_str()
    }
}

// =========================================================================
// Stage 3.2 Requirement B: Win32 Non-Blocking Audio Chime + NotificationTracker
// =========================================================================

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

#[cfg(test)]
static TEST_CHIME_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Plays a non-blocking Windows notification sound (`SND_ASYNC | SND_NODEFAULT | SND_ALIAS = 0x0001_0003`)
/// without spawning any external process or adding any crate dependency (`Stage 3.2 §2.1`).
/// Under `#[cfg(test)]`, increments `TEST_CHIME_COUNTER` without emitting OS audio!
fn play_notification_chime(tone: &str) {
    #[cfg(test)]
    {
        let _ = tone;
        TEST_CHIME_COUNTER.fetch_add(1, Ordering::SeqCst);
    }
    #[cfg(all(windows, not(test)))]
    {
        const SND_ASYNC_NODEFAULT_ALIAS: u32 = 0x0001_0003;
        let is_alert = matches!(tone, "amber" | "red");
        let alias = if is_alert {
            "SystemExclamation\0"
        } else {
            "SystemNotification\0"
        };
        let wide: Vec<u16> = alias.encode_utf16().collect();
        unsafe {
            if PlaySoundW(
                wide.as_ptr(),
                core::ptr::null_mut(),
                SND_ASYNC_NODEFAULT_ALIAS,
            ) == 0
            {
                let beep_kind = if is_alert { 0x0000_0030 } else { 0x0000_0040 };
                let _ = MessageBeep(beep_kind);
            }
        }
    }
    #[cfg(all(not(windows), not(test)))]
    {
        let _ = tone;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct AppNotificationEvent {
    tone: String, // "green" | "blue" | "amber" | "red"
    title: String,
    body: String,
    target_page: i32, // 0 = Interaction, 1 = Workflows, -1 = none
    target_slot: i32, // 0..=4 or -1
    target_task_id: String,
    target_turn_id: String,
    target_plan_uid: String,
    /// Mục 3: `true` ONLY for user-awaited results or action-needed alerts (may chime / push to lock screen per settings).
    /// `false` for progress, auto-retries, and autonomous Agent handoffs (in-app silent only).
    allow_sound_and_lockscreen: bool,
}

#[derive(Debug, Clone, Default)]
struct ToastNavTarget {
    task_id: String,
    turn_id: String,
    plan_uid: String,
}

static LAST_TOAST_NAV_TARGET: OnceLock<Mutex<ToastNavTarget>> = OnceLock::new();

fn last_toast_nav_target() -> &'static Mutex<ToastNavTarget> {
    LAST_TOAST_NAV_TARGET.get_or_init(|| Mutex::new(ToastNavTarget::default()))
}

/// Deterministic snapshot-transition tracker (`Stage 3.2 §2.2` + `Item 3`):
/// - Seeded on startup (`seeded = true`) so initial hydration fires `0` notifications.
/// - Emits Vietnamese, user-friendly notifications with clear channel gating:
///   - User-awaited results & action-needed alerts (`allow_sound_and_lockscreen = true`).
///   - Auto-retry / autonomous step transitions (`allow_sound_and_lockscreen = false`, in-app silent only).
/// - Deduplicates: 1 primary notification per event (Codex plan -> `"Có kế hoạch mới cần bạn xem"`;
///   agent turn end + workflow halt -> single workflow-halt notification).
fn humanize_wait_reason_vi(
    raw_reason: &str,
    short_title: &str,
    op_opt: Option<&orchestration::RuntimeOperation>,
) -> String {
    let low = raw_reason.to_lowercase();
    let step_ctx = if let Some(op) = op_opt {
        format!(
            "Bước '{}' ({} · {})",
            short_title,
            localized_op_kind_short(op.kind, true),
            op.slot_id.display_name()
        )
    } else {
        format!("Bước '{}'", short_title)
    };
    if low.contains("approval") || low.contains("phê duyệt") || low.contains("quyền ghi") {
        format!(
            "{} đang chờ bạn duyệt quyền thực thi hoặc ghi tệp. Mở Quy trình để xem và phê duyệt.",
            step_ctx
        )
    } else if low.contains("reassessment") || low.contains("tái đánh giá") {
        format!(
            "{} chạm ngưỡng sửa đổi liên tiếp. Mở Quy trình để xem nguyên nhân và xác nhận tái đánh giá.",
            step_ctx
        )
    } else if low.contains("connected")
        || low.contains("sessionbound")
        || low.contains("chưa kết nối")
        || low.contains("unbound")
    {
        let actor = op_opt
            .map(|o| o.slot_id.display_name())
            .unwrap_or("Agent phụ trách");
        format!(
            "{} chưa chạy tiếp được vì {} chưa kết nối phiên. Mở Đặc vụ để kết nối rồi tiếp tục.",
            step_ctx, actor
        )
    } else if low.contains("budget") || low.contains("ngân sách") {
        format!(
            "{} tạm dừng vì đã chạm giới hạn ngân sách dùng chung. Mở Quy trình để kiểm tra hoặc đặt lại ngân sách.",
            step_ctx
        )
    } else if low.contains("quota") || low.contains("hạn mức") {
        format!(
            "{} tạm dừng vì hết hạn mức gói. Mở Quy trình để xem thời điểm phục hồi.",
            step_ctx
        )
    } else if low.contains("ownership")
        || low.contains("reconcil")
        || low.contains("target")
        || low.contains("scope")
        || low.contains("phạm vi")
    {
        format!(
            "{} bị chặn ở kiểm tra phạm vi hoặc quyền sở hữu tệp. Mở Quy trình để xem tệp đang vướng và xử lý.",
            step_ctx
        )
    } else {
        format!(
            "{} đang tạm dừng ở cổng kiểm tra bàn giao. Mở Quy trình để xem lý do và chọn bước tiếp theo.",
            step_ctx
        )
    }
}

/// Detects whether `t` is genuinely stopped awaiting user action — EVEN WHEN `t.state` remains `InProgress` or `Ready`
/// (e.g. next operation waiting on write approval, mandatory reassessment, handover gate `OperationState::Blocked`, or head failure).
/// Returns `Some((stable_dedup_sig, tone, title, body))` when stopped for user, or `None` when running/idle-unstarted/done.
fn detect_task_user_wait_signature(
    snap: &RuntimeSnapshot,
    t: &orchestration::OrchestratedTask,
    vi: bool,
) -> Option<(String, String, String, String)> {
    if matches!(
        t.state,
        TaskState::Completed | TaskState::Accepted | TaskState::Cancelled | TaskState::Draft
    ) {
        return None;
    }
    if snap.codex_mediating_permission
        || snap.retry_backoff_in_flight
        || snap.auto_transition_in_flight
    {
        return None;
    }

    let mut task_ops: Vec<&orchestration::RuntimeOperation> = snap
        .orchestration
        .operations
        .iter()
        .filter(|o| o.task_id == t.task_id)
        .collect();
    task_ops.sort_by_key(|o| o.sequence_order);

    if task_ops.iter().any(|o| o.state.is_in_flight()) {
        return None;
    }

    let short_title = truncate_toast_line(&t.title, 72);

    // 1. Mandatory Reassessment (`task.reassessment_required` or `WaitingReassessment`)
    let reassess_op = task_ops.iter().copied().find(|o| {
        o.state == OperationState::Waiting
            && o.waiting_reason == Some(WaitingReason::WaitingReassessment)
    });
    if (t.reassessment_required && !t.reassessment_completed) || reassess_op.is_some() {
        let sig = format!("reassess:{}", t.task_id);
        let title = if vi {
            format!("Quy trình {} chờ bạn tái đánh giá", t.task_id)
        } else {
            format!("Workflow {} requires reassessment", t.task_id)
        };
        let body = if vi {
            humanize_wait_reason_vi("reassessment", &short_title, reassess_op)
        } else {
            format!(
                "Step '{}' hit the consecutive revision limit. Open Workflows to review and confirm reassessment.",
                short_title
            )
        };
        return Some((sig, "amber".into(), title, body));
    }

    // 2. Scope Expansion (`modify_task_target_scope` Pending DA3) & Write/Command Approval (`WaitingApproval`)
    let pending_scope_app = snap.governance.approvals.iter().find(|a| {
        a.task_id == t.task_id
            && a.action_kind == "modify_task_target_scope"
            && a.status == ApprovalStatus::Pending
    });
    if let Some(scope_ap) = pending_scope_app {
        let sig = format!("scope_approval:{}:{}", t.task_id, scope_ap.approval_id);
        let title = if vi {
            format!("Quy trình {} chờ bạn duyệt mở rộng phạm vi", t.task_id)
        } else {
            format!("Workflow {} waiting for scope approval", t.task_id)
        };
        let body = if vi {
            format!(
                "Bước '{}' đề nghị mở rộng danh sách tệp được phép sửa. Mở Quy trình để xem và phê duyệt DA3.",
                short_title
            )
        } else {
            format!(
                "Step '{}' requested target scope expansion. Open Workflows to review and approve.",
                short_title
            )
        };
        return Some((sig, "amber".into(), title, body));
    }

    let waiting_app_op = task_ops.iter().copied().find(|o| {
        o.state == OperationState::Waiting
            && o.waiting_reason == Some(WaitingReason::WaitingApproval)
    });
    let pending_gov_app = snap.governance.approvals.iter().find(|a| {
        a.task_id == t.task_id
            && a.action_kind != "modify_task_target_scope"
            && a.status == ApprovalStatus::Pending
    });
    if waiting_app_op.is_some() || pending_gov_app.is_some() {
        let sig_key = waiting_app_op
            .map(|o| o.operation_id.as_str())
            .or_else(|| pending_gov_app.map(|a| a.approval_id.as_str()))
            .unwrap_or("pending");
        let sig = format!("approval:{}:{}", t.task_id, sig_key);
        let title = if vi {
            format!("Quy trình {} chờ bạn duyệt quyền", t.task_id)
        } else {
            format!("Workflow {} waiting for approval", t.task_id)
        };
        let body = if vi {
            humanize_wait_reason_vi("approval", &short_title, waiting_app_op)
        } else {
            format!(
                "Step '{}' needs write or command approval to continue. Open Workflows to review.",
                short_title
            )
        };
        return Some((sig, "amber".into(), title, body));
    }

    // 3. Ownership / File Reconciliation (`WaitingReconciliation`)
    if let Some(rec_op) = task_ops.iter().copied().find(|o| {
        o.state == OperationState::Waiting
            && o.waiting_reason == Some(WaitingReason::WaitingReconciliation)
    }) {
        let sig = format!("reconcile:{}:{}", t.task_id, rec_op.operation_id);
        let title = if vi {
            format!("Quy trình {} chờ đối chiếu tệp", t.task_id)
        } else {
            format!("Workflow {} needs file reconciliation", t.task_id)
        };
        let body = if vi {
            humanize_wait_reason_vi("reconcile", &short_title, Some(rec_op))
        } else {
            format!(
                "Step '{}' needs ownership reconciliation before continuing.",
                short_title
            )
        };
        return Some((sig, "amber".into(), title, body));
    }

    // 4. Quota Suspended (`TaskState::SuspendedQuota` or `WaitingQuota`)
    let quota_op = task_ops.iter().copied().find(|o| {
        o.state == OperationState::Waiting && o.waiting_reason == Some(WaitingReason::WaitingQuota)
    });
    if t.state == TaskState::SuspendedQuota || quota_op.is_some() {
        let sig = format!("quota:{}", t.task_id);
        let title = if vi {
            format!("Quy trình {} tạm dừng do hạn mức", t.task_id)
        } else {
            format!("Workflow {} paused on quota", t.task_id)
        };
        let body = if vi {
            humanize_wait_reason_vi("quota", &short_title, quota_op)
        } else {
            format!(
                "Step '{}' paused due to quota limit. Open Workflows to inspect recovery time.",
                short_title
            )
        };
        return Some((sig, "amber".into(), title, body));
    }

    // 5. Handover gate / Operation Blocked or Task Blocked (even while `t.state` is `InProgress` / `Ready`!)
    let blocked_op = task_ops
        .iter()
        .copied()
        .find(|o| o.state == OperationState::Blocked);
    if t.state == TaskState::Blocked || blocked_op.is_some() {
        let raw_reason = blocked_op
            .map(|o| o.blocker_reason.as_str())
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                if !t.blocker_reason.trim().is_empty() {
                    Some(t.blocker_reason.as_str())
                } else if !snap.orchestration.control.last_feedback.trim().is_empty() {
                    Some(snap.orchestration.control.last_feedback.as_str())
                } else {
                    None
                }
            })
            .unwrap_or("");
        let op_key = blocked_op.map(|o| o.operation_id.as_str()).unwrap_or("task");
        let sig = format!("blocked:{}:{}", t.task_id, op_key);
        let title = if vi {
            format!("Quy trình {} đang chờ bạn xử lý", t.task_id)
        } else {
            format!("Workflow {} needs your action", t.task_id)
        };
        let body = if vi {
            humanize_wait_reason_vi(raw_reason, &short_title, blocked_op)
        } else {
            format!(
                "Step '{}' is blocked at handover check. Open Workflows to review and continue.",
                short_title
            )
        };
        return Some((sig, "amber".into(), title, body));
    }

    // 5B. Next Queued Operation Blocked at Handover Gate BEFORE dispatch (`step_next_orchestration` -> `last_handover_eval`, `M3-R1-F1`):
    //     When Op 1 finishes and `select_next_eligible_operation` fails `HG-01..HG-07` on the next `Queued` op (missing write approval,
    //     disconnected slot, budget exhausted, ownership reconciliation), `op.state` remains `Queued` and `task.state` stays `InProgress`/`Ready`!
    if let Some(ref eval) = snap.orchestration.last_handover_eval {
        if !eval.all_passed && !eval.operation_id.is_empty() {
            if let Some(queued_op) = task_ops
                .iter()
                .copied()
                .find(|o| o.operation_id == eval.operation_id && o.state.is_queue_dispatchable())
            {
                let raw_reason = eval
                    .gates
                    .iter()
                    .find(|g| !g.passed)
                    .map(|g| format!("{}: {}", g.gate_id, g.detail))
                    .or_else(|| eval.first_blocker.clone())
                    .unwrap_or_default();
                let raw_low = raw_reason.to_lowercase();
                let is_transient_busy = raw_low.contains("another slot")
                    || raw_low.contains("in flight")
                    || raw_low.contains("active turn");
                if !raw_reason.trim().is_empty() && !is_transient_busy {
                    let (sig, title) = if raw_low.contains("approval")
                        || raw_low.contains("phê duyệt")
                        || raw_low.contains("quyền ghi")
                    {
                        (
                            format!("hg_approval:{}:{}", t.task_id, queued_op.operation_id),
                            if vi {
                                format!("Quy trình {} chờ bạn duyệt quyền", t.task_id)
                            } else {
                                format!("Workflow {} waiting for approval", t.task_id)
                            },
                        )
                    } else if raw_low.contains("reassessment") || raw_low.contains("tái đánh giá") {
                        (
                            format!("reassess:{}", t.task_id),
                            if vi {
                                format!("Quy trình {} chờ bạn tái đánh giá", t.task_id)
                            } else {
                                format!("Workflow {} requires reassessment", t.task_id)
                            },
                        )
                    } else if raw_low.contains("connected")
                        || raw_low.contains("sessionbound")
                        || raw_low.contains("chưa kết nối")
                        || raw_low.contains("unbound")
                    {
                        (
                            format!("hg_slot:{}:{}", t.task_id, queued_op.operation_id),
                            if vi {
                                format!(
                                    "Quy trình {} dừng — {} chưa kết nối",
                                    t.task_id,
                                    queued_op.slot_id.display_name()
                                )
                            } else {
                                format!(
                                    "Workflow {} paused — {} disconnected",
                                    t.task_id,
                                    queued_op.slot_id.display_name()
                                )
                            },
                        )
                    } else if raw_low.contains("budget") || raw_low.contains("ngân sách") {
                        (
                            format!("hg_budget:{}:{}", t.task_id, queued_op.operation_id),
                            if vi {
                                format!("Quy trình {} chạm giới hạn ngân sách", t.task_id)
                            } else {
                                format!("Workflow {} hit shared budget limit", t.task_id)
                            },
                        )
                    } else if raw_low.contains("ownership")
                        || raw_low.contains("reconcil")
                        || raw_low.contains("uncertain")
                    {
                        (
                            format!("hg_reconcile:{}:{}", t.task_id, queued_op.operation_id),
                            if vi {
                                format!("Quy trình {} chờ đối chiếu tệp", t.task_id)
                            } else {
                                format!("Workflow {} needs file reconciliation", t.task_id)
                            },
                        )
                    } else {
                        (
                            format!("hg_blocked:{}:{}", t.task_id, queued_op.operation_id),
                            if vi {
                                format!("Quy trình {} đang chờ bạn xử lý", t.task_id)
                            } else {
                                format!("Workflow {} needs your action", t.task_id)
                            },
                        )
                    };
                    let body = if vi {
                        humanize_wait_reason_vi(&raw_reason, &short_title, Some(queued_op))
                    } else {
                        format!(
                            "Next step '{}' ({} · {}) is waiting at handover check. Open Workflows to review and continue.",
                            short_title,
                            queued_op.kind.short_label(),
                            queued_op.slot_id.display_name()
                        )
                    };
                    return Some((sig, "amber".into(), title, body));
                }
            }
        }
    }

    // 6. Task Failed or latest active head operation Failed / Interrupted without any subsequent recovery op
    let unrecovered_failed_op = if snap.orchestration.control.control_state
        == OrchestrationControlState::Idle
    {
        task_ops.last().copied().filter(|last_op| {
            matches!(
                last_op.state,
                OperationState::Failed | OperationState::Interrupted
            )
        })
    } else {
        None
    };
    if t.state == TaskState::Failed || unrecovered_failed_op.is_some() {
        let op_key = unrecovered_failed_op
            .map(|o| o.operation_id.as_str())
            .unwrap_or("task");
        let sig = format!("failed:{}:{}", t.task_id, op_key);
        let title = if vi {
            format!("Quy trình {} dừng do bước chạy chưa đạt", t.task_id)
        } else {
            format!("Workflow {} halted on step failure", t.task_id)
        };
        let body = if vi {
            if let Some(op) = unrecovered_failed_op {
                format!(
                    "Bước '{}' ({} · {}) gặp lỗi khi chạy. Mở Quy trình để xem nguyên nhân và chọn thử lại hoặc sửa.",
                    short_title,
                    localized_op_kind_short(op.kind, true),
                    op.slot_id.display_name()
                )
            } else {
                format!(
                    "Bước '{}' chưa thành công. Mở Quy trình để xem lý do và chọn hướng xử lý.",
                    short_title
                )
            }
        } else {
            format!(
                "Step '{}' failed. Open Workflows to inspect details and retry or revise.",
                short_title
            )
        };
        return Some((sig, "red".into(), title, body));
    }

    None
}

fn slot_running_internal_work(snap: &RuntimeSnapshot, sid: SlotId) -> bool {
    let orch_active = snap.orchestration.control.active_execution_op_id.is_some();
    let orch_owner = snap.orchestration.control.active_execution_owner_slot;
    if orch_active && orch_owner == Some(sid) {
        return true;
    }
    if snap
        .orchestration
        .operations
        .iter()
        .any(|o| o.slot_id == sid && o.state.is_in_flight())
    {
        return true;
    }
    if sid == SlotId::Codex {
        let view = snap.slot(SlotId::Codex);
        if snap.codex_mediating_permission || view.current_assignment.contains("Codex (DA2)") {
            return true;
        }
    }
    false
}

#[derive(Debug, Clone)]
struct NotificationTracker {
    seeded: bool,
    prev_slot_states: [SlotOperationState; 6],
    prev_slot_was_orch: [bool; 6],
    prev_slot_attempt_counts: [usize; 6],
    prev_slot_last_msg_ids: [u64; 6],
    prev_task_states: HashMap<String, TaskState>,
    prev_task_wait_sigs: HashMap<String, String>,
    prev_completed_ops: HashSet<String>,
    prev_op_retries: HashMap<String, i32>,
}

impl Default for NotificationTracker {
    fn default() -> Self {
        Self {
            seeded: false,
            prev_slot_states: [SlotOperationState::Idle; 6],
            prev_slot_was_orch: [false; 6],
            prev_slot_attempt_counts: [0; 6],
            prev_slot_last_msg_ids: [0; 6],
            prev_task_states: HashMap::new(),
            prev_task_wait_sigs: HashMap::new(),
            prev_completed_ops: HashSet::new(),
            prev_op_retries: HashMap::new(),
        }
    }
}

impl NotificationTracker {
    fn seed_from_snapshot(&mut self, snap: &RuntimeSnapshot) {
        let vi = is_vi(snap);
        for sid in SlotId::ALL {
            let idx = sid.as_index();
            let view = snap.slot(sid);
            let st = view.operation_state;
            self.prev_slot_states[idx] = st;
            self.prev_slot_was_orch[idx] = matches!(
                st,
                SlotOperationState::Sending | SlotOperationState::Cancelling
            ) && slot_running_internal_work(snap, sid);
            self.prev_slot_attempt_counts[idx] = snap
                .orchestration
                .attempts
                .iter()
                .filter(|a| a.slot_id == sid)
                .count();
            self.prev_slot_last_msg_ids[idx] = view.messages.last().map(|m| m.id).unwrap_or(0);
        }
        self.prev_task_states.clear();
        self.prev_task_wait_sigs.clear();
        for t in &snap.orchestration.tasks {
            self.prev_task_states.insert(t.task_id.clone(), t.state);
            if let Some((sig, _, _, _)) = detect_task_user_wait_signature(snap, t, vi) {
                self.prev_task_wait_sigs.insert(t.task_id.clone(), sig);
            }
        }
        self.prev_completed_ops.clear();
        self.prev_op_retries.clear();
        for op in &snap.orchestration.operations {
            if op.state == OperationState::Completed {
                self.prev_completed_ops.insert(op.operation_id.clone());
            }
            self.prev_op_retries
                .insert(op.operation_id.clone(), op.transport_retries_used);
        }
        self.seeded = true;
    }

    fn observe(&mut self, snap: &RuntimeSnapshot) -> Vec<AppNotificationEvent> {
        if !self.seeded {
            self.seed_from_snapshot(snap);
            return Vec::new();
        }

        // Hold transient transitions between auto-chained workflow steps so we never emit a premature
        // blocked/stopped push while Bridge immediately dispatches the next step or Codex (DA2) arbitration.
        if snap.auto_transition_in_flight {
            for sid in SlotId::ALL {
                let idx = sid.as_index();
                let st = snap.slot(sid).operation_state;
                if matches!(st, SlotOperationState::Sending | SlotOperationState::Cancelling)
                    && slot_running_internal_work(snap, sid)
                {
                    self.prev_slot_was_orch[idx] = true;
                }
                self.prev_slot_states[idx] = st;
            }
            return Vec::new();
        }

        let vi = is_vi(snap);
        let mut events = Vec::new();
        let orch_active = snap.orchestration.control.active_execution_op_id.is_some();
        let workflow_still_running = orch_active
            || snap.codex_mediating_permission
            || snap.retry_backoff_in_flight
            || snap
                .orchestration
                .operations
                .iter()
                .any(|o| o.state.is_in_flight());

        // Pre-scan workflow task milestones AND operation-level user-wait halts FIRST so if an autonomous
        // Agent turn ends and the workflow simultaneously halts (even with `t.state == InProgress/Ready`),
        // we emit ONLY the single user-action notification and NEVER emit a false "auto-advancing" toast!
        let mut milestone_fired_for_task: HashSet<String> = HashSet::new();
        let mut currently_waiting_tasks: HashSet<String> = HashSet::new();
        let mut milestone_events: Vec<AppNotificationEvent> = Vec::new();
        let mut next_task_map = HashMap::with_capacity(snap.orchestration.tasks.len());
        let mut next_wait_sigs: HashMap<String, String> = HashMap::new();

        for t in &snap.orchestration.tasks {
            let prev_opt = self.prev_task_states.get(&t.task_id).copied();
            next_task_map.insert(t.task_id.clone(), t.state);
            let short_title = truncate_toast_line(&t.title, 72);

            if prev_opt != Some(t.state) {
                match t.state {
                    TaskState::Accepted => {
                        milestone_fired_for_task.insert(t.task_id.clone());
                        let awaiting_user_acceptance = !t.user_accepted && !workflow_still_running;
                        milestone_events.push(AppNotificationEvent {
                            tone: "blue".into(),
                            title: if awaiting_user_acceptance {
                                if vi {
                                    format!("{} đã đạt duyệt kỹ thuật — chờ bạn nghiệm thu", t.task_id)
                                } else {
                                    format!("{} passed Codex Technical Review", t.task_id)
                                }
                            } else if vi {
                                format!("Bước {} đạt duyệt kỹ thuật — đang tự chạy bước tiếp", t.task_id)
                            } else {
                                format!("{} passed technical review — advancing", t.task_id)
                            },
                            body: if awaiting_user_acceptance {
                                if vi {
                                    format!("Bước '{}' đã sẵn sàng để bạn mở xem và bấm Nghiệm thu.", short_title)
                                } else {
                                    format!("'{}' is ready for your final User Acceptance.", short_title)
                                }
                            } else if vi {
                                format!("Bước '{}' đã đạt kiểm chứng; quy trình đang tự chạy tiếp.", short_title)
                            } else {
                                format!("'{}' passed technical review; continuing workflow automatically.", short_title)
                            },
                            target_page: 1,
                            target_slot: -1,
                            target_task_id: t.task_id.clone(),
                            target_turn_id: String::new(),
                            target_plan_uid: String::new(),
                            allow_sound_and_lockscreen: awaiting_user_acceptance,
                        });
                    }
                    TaskState::Completed => {
                        milestone_fired_for_task.insert(t.task_id.clone());
                        milestone_events.push(AppNotificationEvent {
                            tone: "green".into(),
                            title: if vi {
                                format!("Quy trình {} đã hoàn thành", t.task_id)
                            } else {
                                format!("Workflow {} completed", t.task_id)
                            },
                            body: if vi {
                                format!("Bước '{}' đã hoàn tất. Chạm để xem kết quả.", short_title)
                            } else {
                                format!("'{}' finished. Tap to review results.", short_title)
                            },
                            target_page: 1,
                            target_slot: -1,
                            target_task_id: t.task_id.clone(),
                            target_turn_id: String::new(),
                            target_plan_uid: String::new(),
                            allow_sound_and_lockscreen: false, // SILENT in-app N1 only after user acceptance
                        });
                    }
                    _ => {}
                }
            }

            if let Some((sig, tone, title, body)) = detect_task_user_wait_signature(snap, t, vi) {
                currently_waiting_tasks.insert(t.task_id.clone());
                let prev_sig = self.prev_task_wait_sigs.get(&t.task_id);
                if prev_sig != Some(&sig) {
                    milestone_fired_for_task.insert(t.task_id.clone());
                    milestone_events.push(AppNotificationEvent {
                        tone,
                        title,
                        body,
                        target_page: 1,
                        target_slot: -1,
                        target_task_id: t.task_id.clone(),
                        target_turn_id: String::new(),
                        target_plan_uid: String::new(),
                        allow_sound_and_lockscreen: true,
                    });
                }
                next_wait_sigs.insert(t.task_id.clone(), sig);
            }
        }
        self.prev_task_states = next_task_map;
        self.prev_task_wait_sigs = next_wait_sigs;

        // 1. Direct Manual Chat turn completions (excluding orchestrated ops, Codex DA2 internal turns & Sidecar Translator)
        for sid in SlotId::ALL {
            let idx = sid.as_index();
            let prev_st = self.prev_slot_states[idx];
            let was_orch = self.prev_slot_was_orch[idx];
            let prev_attempts = self.prev_slot_attempt_counts[idx];
            let prev_last_msg_id = self.prev_slot_last_msg_ids[idx];
            let view = snap.slot(sid);
            let cur_st = view.operation_state;
            let cur_attempts = snap
                .orchestration
                .attempts
                .iter()
                .filter(|a| a.slot_id == sid)
                .count();
            let cur_last_msg = view.messages.last();
            let cur_last_msg_id = cur_last_msg.map(|m| m.id).unwrap_or(0);
            let is_new_da2_card = cur_last_msg_id != prev_last_msg_id
                && cur_last_msg.is_some_and(|m| {
                    m.body.contains("[DA2")
                        || m.body.contains("[Codex DA2")
                        || m.body.contains("Codex (DA2)")
                });
            let is_internal_turn =
                was_orch || cur_attempts > prev_attempts || slot_running_internal_work(snap, sid) || is_new_da2_card;
            let now_inflight = matches!(
                cur_st,
                SlotOperationState::Sending | SlotOperationState::Cancelling
            );

            if now_inflight {
                if slot_running_internal_work(snap, sid) || cur_attempts > prev_attempts {
                    self.prev_slot_was_orch[idx] = true;
                } else if !matches!(
                    prev_st,
                    SlotOperationState::Sending | SlotOperationState::Cancelling
                ) {
                    self.prev_slot_was_orch[idx] = false;
                }
            } else if matches!(
                prev_st,
                SlotOperationState::Sending | SlotOperationState::Cancelling
            ) {
                self.prev_slot_was_orch[idx] = false;
                // Deduplication: if this slot was running an orchestrated op or internal Codex DA2 arbitration,
                // never emit a duplicate direct chat notification!
                if !is_internal_turn {
                    if cur_st == SlotOperationState::Unknown || view.error.is_some() {
                        events.push(AppNotificationEvent {
                            tone: "amber".into(),
                            title: if vi {
                                format!("{} chưa hoàn tất phản hồi", sid.display_name())
                            } else {
                                format!("{} turn needs attention", sid.display_name())
                            },
                            body: if vi {
                                "Phản hồi gặp gián đoạn hoặc chưa xác nhận. Mở khung chat để xem chi tiết.".into()
                            } else {
                                "Turn ended with an unconfirmed state. Open chat for technical details.".into()
                            },
                            target_page: 0,
                            target_slot: idx as i32,
                            target_task_id: String::new(),
                            target_turn_id: String::new(),
                            target_plan_uid: String::new(),
                            allow_sound_and_lockscreen: true,
                        });
                    } else {
                        let last_status = view
                            .messages
                            .last()
                            .map(|m| m.status.as_str())
                            .unwrap_or("completed");
                        if last_status != "cancelled" {
                            let proposed_plan_uid = if sid == SlotId::Codex {
                                view.messages.last().and_then(|m| {
                                    if !m.streaming && m.sender_kind == "agent" {
                                        extract_plan_from_markdown(&m.body, "")
                                            .1
                                            .map(|p| p.plan_uid)
                                    } else {
                                        None
                                    }
                                })
                            } else {
                                None
                            };
                            let has_plan = proposed_plan_uid.is_some();
                            events.push(AppNotificationEvent {
                                tone: if has_plan { "blue".into() } else { "green".into() },
                                title: if has_plan {
                                    if vi {
                                        // Mục 3 exact required copy when Codex replies with a plan needing approval
                                        "Có kế hoạch mới cần bạn xem".into()
                                    } else {
                                        "New workflow plan ready for review".into()
                                    }
                                } else if vi {
                                    format!("{} đã trả lời xong", sid.display_name())
                                } else {
                                    format!("{} finished replying", sid.display_name())
                                },
                                body: if has_plan {
                                    if vi {
                                        "Mở khung chat để xem kế hoạch và bấm Duyệt & Bắt đầu.".into()
                                    } else {
                                        "Open chat to review the Plan Card and start execution.".into()
                                    }
                                } else if vi {
                                    format!(
                                        "Phản hồi mới từ {} đã sẵn sàng để bạn xem.",
                                        sid.display_name()
                                    )
                                } else {
                                    format!(
                                        "New reply ready from {}.",
                                        sid.display_name()
                                    )
                                },
                                target_page: 0,
                                target_slot: idx as i32,
                                target_task_id: String::new(),
                                target_turn_id: String::new(),
                                target_plan_uid: proposed_plan_uid.unwrap_or_default(),
                                // Push/chime ONLY when Codex proposes a plan awaiting user approval;
                                // plain chat replies stay silent in-app (N1).
                                allow_sound_and_lockscreen: has_plan,
                            });
                        }
                    }
                }
            }
            self.prev_slot_states[idx] = cur_st;
            self.prev_slot_attempt_counts[idx] = cur_attempts;
            self.prev_slot_last_msg_ids[idx] = cur_last_msg_id;
        }

        // 2. Append workflow milestones collected above
        events.extend(milestone_events);

        // 3. Step Progress & Retry notifications — strictly SILENT in-app only (`allow_sound_and_lockscreen = false`)!
        // Only actual stops for approval, permission, error/block, or user acceptance use sound/push (`milestone_events`).
        let mut next_completed_ops = HashSet::new();
        let mut next_op_retries = HashMap::with_capacity(snap.orchestration.operations.len());
        let exec_mode = snap.orchestration.control.execution_mode;
        let notify_manual_handoff = snap.app_settings.notify_on_handoff
            && exec_mode == ExecutionMode::ManualTaskExecution;
        let is_auto_mode = matches!(
            exec_mode,
            ExecutionMode::SelectedTaskExecution | ExecutionMode::BoundedAutonomousExecution
        );

        for op in &snap.orchestration.operations {
            let prev_retries = self
                .prev_op_retries
                .get(&op.operation_id)
                .copied()
                .unwrap_or(op.transport_retries_used);
            next_op_retries.insert(op.operation_id.clone(), op.transport_retries_used);

            if op.transport_retries_used > prev_retries
                && !milestone_fired_for_task.contains(&op.task_id)
            {
                events.push(AppNotificationEvent {
                    tone: "blue".into(),
                    title: if vi {
                        format!(
                            "Đang tự thử lại bước {} ({})",
                            localized_op_kind_short(op.kind, true),
                            op.slot_id.display_name()
                        )
                    } else {
                        format!(
                            "Auto-retrying {} ({})",
                            op.kind.short_label(),
                            op.slot_id.display_name()
                        )
                    },
                    body: if vi {
                        format!(
                            "Hệ thống đang tự thử lại lần {} cho {} — không cần bạn thao tác.",
                            op.transport_retries_used, op.task_id
                        )
                    } else {
                        format!(
                            "Retrying attempt {} for {} automatically.",
                            op.transport_retries_used, op.task_id
                        )
                    },
                    target_page: 1,
                    target_slot: -1,
                    target_task_id: op.task_id.clone(),
                    target_turn_id: String::new(),
                    target_plan_uid: String::new(),
                    allow_sound_and_lockscreen: false, // SILENT in-app only!
                });
            }

            if op.state == OperationState::Completed {
                let newly_done = !self.prev_completed_ops.contains(&op.operation_id);
                next_completed_ops.insert(op.operation_id.clone());
                if newly_done
                    && !milestone_fired_for_task.contains(&op.task_id)
                    && !currently_waiting_tasks.contains(&op.task_id)
                {
                    if notify_manual_handoff {
                        events.push(AppNotificationEvent {
                            tone: "blue".into(),
                            title: if vi {
                                format!(
                                    "Bước {} ({}) đã xong — sẵn sàng chạy tiếp",
                                    localized_op_kind_short(op.kind, true),
                                    op.slot_id.display_name()
                                )
                            } else {
                                format!(
                                    "{} step ({}) completed",
                                    op.kind.short_label(),
                                    op.slot_id.display_name()
                                )
                            },
                            body: if vi {
                                format!(
                                    "{} đã xong lượt này. Mở Quy trình khi bạn muốn chạy bước tiếp theo.",
                                    op.task_id
                                )
                            } else {
                                format!("{} completed this step.", op.task_id)
                            },
                            target_page: 1,
                            target_slot: -1,
                            target_task_id: op.task_id.clone(),
                            target_turn_id: String::new(),
                            target_plan_uid: String::new(),
                            allow_sound_and_lockscreen: false, // SILENT in-app N1 only!
                        });
                    } else if is_auto_mode && workflow_still_running {
                        events.push(AppNotificationEvent {
                            tone: "blue".into(),
                            title: if vi {
                                format!(
                                    "Đã xong bước {} — đang tự chuyển bước tiếp",
                                    localized_op_kind_short(op.kind, true)
                                )
                            } else {
                                format!(
                                    "{} completed — advancing automatically",
                                    op.kind.short_label()
                                )
                            },
                            body: if vi {
                                format!(
                                    "{} ({}) đã hoàn tất và hệ thống đang tự chạy bước kế tiếp.",
                                    op.task_id,
                                    op.slot_id.display_name()
                                )
                            } else {
                                format!("{} ({}) advancing automatically.", op.task_id, op.slot_id.display_name())
                            },
                            target_page: 1,
                            target_slot: -1,
                            target_task_id: op.task_id.clone(),
                            target_turn_id: String::new(),
                            target_plan_uid: String::new(),
                            allow_sound_and_lockscreen: false, // SILENT in-app only!
                        });
                    }
                }
            }
        }
        self.prev_completed_ops = next_completed_ops;
        self.prev_op_retries = next_op_retries;

        events
    }
}

fn truncate_toast_line(s: &str, max_chars: usize) -> String {
    let clean = s.trim().replace('\n', " ");
    if clean.chars().count() <= max_chars {
        clean
    } else {
        let mut out: String = clean.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}

static TOAST_GENERATION: AtomicU64 = AtomicU64::new(0);
static COPIED_MSG_GENERATION: AtomicU64 = AtomicU64::new(0);
static LAST_SETTINGS_CLAMP_NOTICE: OnceLock<Mutex<String>> = OnceLock::new();
static MOBILE_SYNC_CTRL: OnceLock<Arc<mobile_sync::MobileSyncController>> = OnceLock::new();

thread_local! {
    static CACHED_MOBILE_QR_IMAGE: RefCell<(String, slint::Image)> =
        RefCell::new((String::new(), slint::Image::default()));
    static CHAT_MESSAGES_MODEL: RefCell<Option<Rc<VecModel<ChatMessageModel>>>> =
        RefCell::new(None);
    static CHAT_RENDERED_META: RefCell<(i32, u64, Vec<u64>)> =
        RefCell::new((-1, 0, Vec::new()));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChatModelUpdatePlan {
    FullRebuild,
    UpdateTailInPlace(usize),
    AppendTail(usize),
}

/// Decides whether the chat `VecModel` can be updated in O(1) without rebuilding older rows (`Item 2B`):
/// - `UpdateTailInPlace(idx)`: same conversation, same extra state hash, same message IDs -> only row `idx` (streaming tail) changed!
/// - `AppendTail(start_idx)`: same conversation, same extra state hash, previous IDs are an exact prefix of `next_ids` -> push only new tail rows!
/// - `FullRebuild`: conversation switched, translations/flags changed, or older messages were prepended.
fn plan_chat_model_update(
    prev_gen: i32,
    next_gen: i32,
    prev_extra_hash: u64,
    next_extra_hash: u64,
    prev_ids: &[u64],
    next_ids: &[u64],
) -> ChatModelUpdatePlan {
    if prev_gen != next_gen || prev_extra_hash != next_extra_hash || prev_ids.is_empty() || next_ids.is_empty() {
        return ChatModelUpdatePlan::FullRebuild;
    }
    if prev_ids == next_ids {
        return ChatModelUpdatePlan::UpdateTailInPlace(next_ids.len() - 1);
    }
    if next_ids.len() > prev_ids.len() && next_ids.starts_with(prev_ids) {
        return ChatModelUpdatePlan::AppendTail(prev_ids.len());
    }
    ChatModelUpdatePlan::FullRebuild
}

fn get_last_settings_clamp_notice() -> String {
    LAST_SETTINGS_CLAMP_NOTICE
        .get_or_init(|| Mutex::new(String::new()))
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default()
}

fn set_last_settings_clamp_notice(notice: String) {
    if let Ok(mut g) = LAST_SETTINGS_CLAMP_NOTICE
        .get_or_init(|| Mutex::new(String::new()))
        .lock()
    {
        *g = notice;
    }
}

#[derive(Debug, Default)]
struct NotifUiFilterState {
    filter: String,
    selected_id: String,
}

static BUSINESS_BANNER_QUEUE: OnceLock<Mutex<std::collections::VecDeque<NotificationRecord>>> =
    OnceLock::new();
static NOTIF_DRAWER_STATE: OnceLock<Mutex<NotifUiFilterState>> = OnceLock::new();

fn business_banner_queue() -> &'static Mutex<std::collections::VecDeque<NotificationRecord>> {
    BUSINESS_BANNER_QUEUE.get_or_init(|| Mutex::new(std::collections::VecDeque::new()))
}

fn notif_drawer_state() -> &'static Mutex<NotifUiFilterState> {
    NOTIF_DRAWER_STATE.get_or_init(|| {
        Mutex::new(NotifUiFilterState {
            filter: "all".to_string(),
            selected_id: String::new(),
        })
    })
}

fn classify_notification_event(
    ev: &AppNotificationEvent,
    vi: bool,
) -> (&'static str, &'static str, &'static str, String) {
    // Any silent event (autonomous progress, auto-retries, normal chat replies, final Completed log)
    // MUST stay strictly N1 In-App without sound, floating banner popup, or ntfy lockscreen push!
    if !ev.allow_sound_and_lockscreen {
        let cat = if !ev.target_task_id.is_empty() {
            "workflow_progress"
        } else if ev.target_page == 0 {
            "agent_reply"
        } else {
            "system"
        };
        let cta_kind = if ev.target_page == 0 {
            "open_interaction"
        } else {
            "open_workflow"
        };
        return ("N1", cat, cta_kind, String::new());
    }
    let lower_title = ev.title.to_ascii_lowercase();
    if ev.tone == "red" {
        let lbl = if vi { "Kiểm tra ngay" } else { "Inspect" };
        return ("N4", "connection_issue", "open_workflow", lbl.to_string());
    }
    if !ev.target_plan_uid.is_empty() {
        let lbl = if vi { "Xem kế hoạch ->" } else { "Review Plan ->" };
        return ("N3", "plan_review", "open_plan", lbl.to_string());
    }
    if ev.tone == "amber"
        || lower_title.contains("phạm vi")
        || lower_title.contains("scope")
        || lower_title.contains("quyền")
        || lower_title.contains("permission")
    {
        let cta_kind = if lower_title.contains("phạm vi") || lower_title.contains("scope") {
            "open_scope_expansion"
        } else if lower_title.contains("quyền") || lower_title.contains("permission") {
            "open_permission"
        } else {
            "open_workflow"
        };
        let lbl = if vi { "Xử lý ngay ->" } else { "Handle ->" };
        return ("N3", "permission_request", cta_kind, lbl.to_string());
    }
    if lower_title.contains("nghiệm thu") || lower_title.contains("technical review") {
        let lbl = if vi { "Mở nghiệm thu ->" } else { "Open Acceptance ->" };
        return ("N3", "user_acceptance", "open_acceptance", lbl.to_string());
    }
    let cta_kind = if ev.target_page == 0 {
        "open_interaction"
    } else {
        "open_workflow"
    };
    let lbl = if vi {
        if ev.target_page == 0 {
            "Mở hội thoại ->"
        } else {
            "Mở quy trình ->"
        }
    } else {
        "Open ->"
    };
    ("N3", "agent_reply", cta_kind, lbl.to_string())
}

fn notification_category_enabled(settings: &AppSettingsRecord, category: &str, level: &str) -> bool {
    if level == "N0" && !settings.notify_internal_n0 {
        return false;
    }
    match category {
        "agent_reply" => settings.notify_agent_reply,
        "plan_review" => settings.notify_plan_ready,
        "permission_request" => settings.notify_permission_wait || settings.notify_scope_expansion,
        "user_acceptance" => settings.notify_user_acceptance,
        "connection_issue" => settings.notify_connection_issue,
        _ => true,
    }
}

fn event_to_notification_record(ev: &AppNotificationEvent, vi: bool) -> NotificationRecord {
    let (level, category, cta_kind, cta_label) = classify_notification_event(ev, vi);
    let now = Utc::now().to_rfc3339();
    let dedupe_key = format!(
        "{}:{}:{}:{}:{}",
        category, ev.target_task_id, ev.target_plan_uid, ev.target_slot, ev.title
    );
    let id = format!(
        "ntf-{:016x}",
        {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            dedupe_key.hash(&mut h);
            h.finish()
        }
    );
    let resolution_state = if level == "N3" || level == "N4" {
        "pending"
    } else {
        "none"
    };
    NotificationRecord {
        id,
        level: level.to_string(),
        category: category.to_string(),
        title: ev.title.clone(),
        body: ev.body.clone(),
        detail_md: ev.body.clone(),
        project_id: String::new(),
        task_id: ev.target_task_id.clone(),
        step_number: 0,
        operation_id: ev.target_turn_id.clone(),
        channel: if ev.target_slot >= 0 {
            format!("slot-{}", ev.target_slot + 1)
        } else {
            String::new()
        },
        plan_uid: ev.target_plan_uid.clone(),
        cta_kind: cta_kind.to_string(),
        cta_label,
        is_read: false,
        resolution_state: resolution_state.to_string(),
        unavailable_reason: String::new(),
        dedupe_key,
        created_at: now.clone(),
        updated_at: now,
    }
}

fn format_notif_timestamp(iso: &str) -> String {
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(iso) {
        return dt.with_timezone(&Local).format("%H:%M").to_string();
    }
    iso.chars().take(16).collect()
}

fn map_notification_to_ui(rec: &NotificationRecord, vi: bool) -> PcNotificationModel {
    let resolution_label = match rec.resolution_state.as_str() {
        "pending" => {
            if vi { "Chờ xử lý" } else { "Action Needed" }
        }
        "resolved_on_pc" => {
            if vi { "Đã xử lý trên PC" } else { "Resolved on PC" }
        }
        "resolved_on_mobile" => {
            if vi { "Đã xử lý trên iPhone" } else { "Resolved on iPhone" }
        }
        "unavailable" => {
            if vi { "Không còn hiệu lực" } else { "Unavailable" }
        }
        _ => "",
    };
    PcNotificationModel {
        id: SharedString::from(rec.id.as_str()),
        level: SharedString::from(rec.level.as_str()),
        category: SharedString::from(rec.category.as_str()),
        title: SharedString::from(rec.title.as_str()),
        body: SharedString::from(rec.body.as_str()),
        detail_md: SharedString::from(rec.detail_md.as_str()),
        timestamp_label: SharedString::from(format_notif_timestamp(&rec.created_at)),
        project_label: SharedString::from(rec.project_id.as_str()),
        task_id: SharedString::from(rec.task_id.as_str()),
        step_number: rec.step_number,
        channel: SharedString::from(rec.channel.as_str()),
        plan_uid: SharedString::from(rec.plan_uid.as_str()),
        cta_kind: SharedString::from(rec.cta_kind.as_str()),
        cta_label: SharedString::from(rec.cta_label.as_str()),
        is_read: rec.is_read,
        resolution_state: SharedString::from(rec.resolution_state.as_str()),
        resolution_label: SharedString::from(resolution_label),
        unavailable_reason: SharedString::from(rec.unavailable_reason.as_str()),
    }
}

fn empty_pc_notification_model() -> PcNotificationModel {
    PcNotificationModel {
        id: SharedString::new(),
        level: SharedString::from("N1"),
        category: SharedString::new(),
        title: SharedString::new(),
        body: SharedString::new(),
        detail_md: SharedString::new(),
        timestamp_label: SharedString::new(),
        project_label: SharedString::new(),
        task_id: SharedString::new(),
        step_number: 0,
        channel: SharedString::new(),
        plan_uid: SharedString::new(),
        cta_kind: SharedString::new(),
        cta_label: SharedString::new(),
        is_read: true,
        resolution_state: SharedString::from("none"),
        resolution_label: SharedString::new(),
        unavailable_reason: SharedString::new(),
    }
}

fn sync_notification_center_ui(ui: &MainWindow, settings: &AppSettingsRecord, db_path: &str) {
    let vi = !settings.language.trim().eq_ignore_ascii_case("en");
    let local_now = Local::now();
    let qh_active = is_quiet_hours_active(settings, local_now.hour(), local_now.minute());
    ui.set_notif_quiet_hours_active(qh_active);
    ui.set_notif_quiet_hours_range(SharedString::from(format!(
        "{}–{}",
        settings.quiet_hours_start, settings.quiet_hours_end
    )));
    ui.set_notif_paused(!settings.notifications_enabled);

    let (filter, selected_id) = notif_drawer_state()
        .lock()
        .map(|g| (g.filter.clone(), g.selected_id.clone()))
        .unwrap_or_else(|_| ("all".to_string(), String::new()));
    ui.set_notif_active_filter(SharedString::from(filter.as_str()));

    if let Ok(store) = StateStore::open_at(std::path::PathBuf::from(db_path)) {
        if let Ok((unread, action)) = store.count_unread_and_action_notifications() {
            ui.set_notif_unread_count(unread as i32);
            ui.set_notif_action_count(action as i32);
        }
        if let Ok(all_rows) = store.load_notifications(120) {
            let filtered: Vec<PcNotificationModel> = all_rows
                .iter()
                .filter(|r| match filter.as_str() {
                    "action" => r.resolution_state == "pending",
                    "unread" => !r.is_read,
                    _ => true,
                })
                .map(|r| map_notification_to_ui(r, vi))
                .collect();
            let detail_opt = if !selected_id.is_empty() {
                all_rows.iter().find(|r| r.id == selected_id)
            } else {
                None
            };
            ui.set_notif_has_detail(detail_opt.is_some());
            ui.set_notif_selected_detail(
                detail_opt
                    .map(|r| map_notification_to_ui(r, vi))
                    .unwrap_or_else(empty_pc_notification_model),
            );
            ui.set_pc_notifications(ModelRc::new(VecModel::from(filtered)));
        }
    }

    let banner = business_banner_queue()
        .lock()
        .ok()
        .map(|q| {
            if let Some(front) = q.front() {
                BusinessBannerModel {
                    visible: true,
                    notification_id: SharedString::from(front.id.as_str()),
                    level: SharedString::from(front.level.as_str()),
                    title: SharedString::from(front.title.as_str()),
                    body: SharedString::from(front.body.as_str()),
                    cta_label: SharedString::from(front.cta_label.as_str()),
                    cta_kind: SharedString::from(front.cta_kind.as_str()),
                    queue_count: q.len() as i32,
                }
            } else {
                BusinessBannerModel {
                    visible: false,
                    notification_id: SharedString::new(),
                    level: SharedString::new(),
                    title: SharedString::new(),
                    body: SharedString::new(),
                    cta_label: SharedString::new(),
                    cta_kind: SharedString::new(),
                    queue_count: 0,
                }
            }
        })
        .unwrap_or(BusinessBannerModel {
            visible: false,
            notification_id: SharedString::new(),
            level: SharedString::new(),
            title: SharedString::new(),
            body: SharedString::new(),
            cta_label: SharedString::new(),
            cta_kind: SharedString::new(),
            queue_count: 0,
        });
    ui.set_business_banner(banner);
}

fn show_action_toast(ui: &MainWindow, tone: &str, title: &str, body: &str) {
    let gen = TOAST_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
    ui.set_toast_tone(SharedString::from(tone));
    ui.set_toast_title(SharedString::from(title));
    ui.set_toast_body(SharedString::from(body));
    ui.set_toast_target_page(-1);
    ui.set_toast_target_slot(-1);
    ui.set_toast_visible(true);
    let ui_weak = ui.as_weak();
    Timer::single_shot(std::time::Duration::from_millis(2500), move || {
        if TOAST_GENERATION.load(Ordering::SeqCst) == gen {
            if let Some(w) = ui_weak.upgrade() {
                w.set_toast_visible(false);
            }
        }
    });
}

fn record_and_enqueue_notifications(
    db_path: &str,
    settings: &AppSettingsRecord,
    events: &[AppNotificationEvent],
    ui: &MainWindow,
) {
    if events.is_empty() {
        return;
    }
    let vi = !settings.language.trim().eq_ignore_ascii_case("en");
    let local_now = Local::now();
    let store_opt = StateStore::open_at(std::path::PathBuf::from(db_path)).ok();
    for ev in events {
        let rec = event_to_notification_record(ev, vi);
        if !notification_category_enabled(settings, &rec.category, &rec.level) {
            continue;
        }
        if let Some(ref st) = store_opt {
            let _ = st.upsert_notification(&rec);
        }
        if settings.notifications_enabled && should_play_notification_chime(settings, ev) {
            play_notification_chime(&ev.tone);
        }
        if settings.notifications_enabled
            && settings.desktop_banner_enabled
            && matches!(rec.level.as_str(), "N2" | "N3" | "N4")
            && should_allow_notification_now(settings, &rec.level, local_now.hour(), local_now.minute())
        {
            if let Ok(mut q) = business_banner_queue().lock() {
                if !q.iter().any(|existing| existing.id == rec.id) {
                    if q.len() >= 12 {
                        q.pop_front();
                    }
                    q.push_back(rec.clone());
                }
            }
        }
    }
    sync_notification_center_ui(ui, settings, db_path);
}

fn should_play_notification_chime_at(
    settings: &AppSettingsRecord,
    ev: &AppNotificationEvent,
    local_hour: u32,
    local_minute: u32,
) -> bool {
    if !settings.notifications_enabled
        || !settings.sound_notifications_enabled
        || !ev.allow_sound_and_lockscreen
    {
        return false;
    }
    let level = if ev.tone == "red" {
        "N4"
    } else if ev.tone == "amber" || !ev.target_plan_uid.is_empty() || ev.target_page == 1 {
        "N3"
    } else {
        "N2"
    };
    should_allow_notification_now(settings, level, local_hour, local_minute)
}

fn should_play_notification_chime(
    settings: &AppSettingsRecord,
    ev: &AppNotificationEvent,
) -> bool {
    let local_now = Local::now();
    should_play_notification_chime_at(settings, ev, local_now.hour(), local_now.minute())
}

fn trigger_app_notification(
    ui: &MainWindow,
    settings: &AppSettingsRecord,
    ev: &AppNotificationEvent,
) {
    // Mục 3: Turning OFF in-app notifications disables BOTH banner AND audio chime (even if sound switch stays on).
    if !settings.notifications_enabled {
        return;
    }
    if should_play_notification_chime(settings, ev) {
        play_notification_chime(&ev.tone);
    }
    {
        let gen = TOAST_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
        if let Ok(mut nav) = last_toast_nav_target().lock() {
            nav.task_id = ev.target_task_id.clone();
            nav.turn_id = ev.target_turn_id.clone();
            nav.plan_uid = ev.target_plan_uid.clone();
        }
        ui.set_toast_tone(SharedString::from(ev.tone.as_str()));
        ui.set_toast_title(SharedString::from(ev.title.as_str()));
        ui.set_toast_body(SharedString::from(ev.body.as_str()));
        ui.set_toast_target_page(ev.target_page);
        ui.set_toast_target_slot(ev.target_slot);
        ui.set_toast_visible(true);

        let toast_secs = clamp_toast_duration_secs(settings.toast_duration_secs);
        let ui_weak = ui.as_weak();
        Timer::single_shot(std::time::Duration::from_secs(toast_secs), move || {
            if TOAST_GENERATION.load(Ordering::SeqCst) == gen {
                if let Some(w) = ui_weak.upgrade() {
                    w.set_toast_visible(false);
                }
            }
        });
    }
}

// =========================================================================
// Stage 3.2 Requirement C: Dual-Arc SVG Quota Gauge Math & Formatters
// =========================================================================

fn deg_to_svg_xy(deg: f64, radius: f64) -> (f64, f64) {
    let rad = deg.to_radians();
    (12.0 + radius * rad.cos(), 12.0 + radius * rad.sin())
}

/// Pure tested SVG command generator for the top `5-hour` quota arc (`218° -> 322°`, span `104°`, clockwise `sweep = 1`).
pub fn quota_top_arc_svg(pct_left: i32) -> String {
    let clamped = pct_left.clamp(0, 100);
    if clamped <= 0 {
        return String::new();
    }
    let radius = 7.6_f64;
    let start_deg = 218.0_f64;
    let span_deg = 104.0_f64 * (clamped as f64 / 100.0);
    let end_deg = start_deg + span_deg.max(2.5);
    let (sx, sy) = deg_to_svg_xy(start_deg, radius);
    let (ex, ey) = deg_to_svg_xy(end_deg, radius);
    format!(
        "M {:.2} {:.2} A {:.1} {:.1} 0 0 1 {:.2} {:.2}",
        sx, sy, radius, radius, ex, ey
    )
}

/// Pure tested SVG command generator for the bottom `Weekly` quota arc (`162° -> 18°`, span `144°`, counter-clockwise `sweep = 0`).
pub fn quota_bottom_arc_svg(pct_left: i32) -> String {
    let clamped = pct_left.clamp(0, 100);
    if clamped <= 0 {
        return String::new();
    }
    let radius = 7.6_f64;
    let start_deg = 162.0_f64;
    let span_deg = 144.0_f64 * (clamped as f64 / 100.0);
    let end_deg = start_deg - span_deg.max(2.5);
    let (sx, sy) = deg_to_svg_xy(start_deg, radius);
    let (ex, ey) = deg_to_svg_xy(end_deg, radius);
    format!(
        "M {:.2} {:.2} A {:.1} {:.1} 0 0 0 {:.2} {:.2}",
        sx, sy, radius, radius, ex, ey
    )
}

fn quota_tone_for_percent(pct_left: i32) -> &'static str {
    if pct_left <= 10 {
        "red"
    } else if pct_left <= 25 {
        "amber"
    } else {
        "dark"
    }
}

fn format_quota_reset_short(resets_at_unix: Option<i64>, vi: bool) -> String {
    let Some(ts) = resets_at_unix.filter(|&t| t > 0) else {
        return String::new();
    };
    let Some(dt) = Local.timestamp_opt(ts, 0).single() else {
        return String::new();
    };
    let now = Local::now();
    if dt.date_naive() == now.date_naive() {
        if vi {
            format!(" · mở lại {}", dt.format("%H:%M"))
        } else {
            format!(" · resets {}", dt.format("%H:%M"))
        }
    } else if vi {
        format!(" · mở lại {}", dt.format("%d/%m %H:%M"))
    } else {
        format!(" · resets {}", dt.format("%b %d %H:%M"))
    }
}

fn project_quota_window_cell(
    provider_title: &str,
    is_five_hour: bool,
    win: Option<&QuotaWindow>,
    vi: bool,
) -> (String, String, &'static str, String) {
    let win_label = if is_five_hour {
        if vi { "5 giờ" } else { "5-hour" }
    } else if vi {
        "Tuần"
    } else {
        "Weekly"
    };
    match win {
        Some(w) => {
            let pct = w.remaining_percent.clamp(0, 100);
            let pct_txt = format!("{}%", pct);
            let arc = if is_five_hour {
                quota_top_arc_svg(pct)
            } else {
                quota_bottom_arc_svg(pct)
            };
            let tone = quota_tone_for_percent(pct);
            let reset_part = format_quota_reset_short(w.resets_at_unix, vi);
            let pill = if vi {
                format!("{} · {} · còn {}%{}", provider_title, win_label, pct, reset_part)
            } else {
                format!("{} · {} · {}% left{}", provider_title, win_label, pct, reset_part)
            };
            (pct_txt, arc, tone, pill)
        }
        None => {
            let pill = if vi {
                format!("{} · {} · chưa tải (bấm làm mới)", provider_title, win_label)
            } else {
                format!("{} · {} · not loaded yet (click refresh)", provider_title, win_label)
            };
            ("—".to_string(), String::new(), "gray", pill)
        }
    }
}

fn format_provider_quota_detail_line(
    snap_opt: Option<&QuotaSnapshot>,
    vi: bool,
) -> String {
    let Some(q) = snap_opt else {
        return String::new();
    };
    let fmt_w = |label_vi: &str, label_en: &str, w_opt: Option<&QuotaWindow>| -> String {
        match w_opt {
            Some(w) => {
                let pct = w.remaining_percent.clamp(0, 100);
                let rst = format_quota_reset_short(w.resets_at_unix, vi);
                if vi {
                    format!("{}: còn {}%{}", label_vi, pct, rst)
                } else {
                    format!("{}: {}% left{}", label_en, pct, rst)
                }
            }
            None => {
                if vi {
                    format!("{}: —", label_vi)
                } else {
                    format!("{}: —", label_en)
                }
            }
        }
    };
    let p5 = fmt_w("5 giờ", "5-hour", q.primary.as_ref());
    let wk = fmt_w("Hàng tuần", "Weekly", q.secondary.as_ref());
    format!("{}  |  {}", p5, wk)
}

fn is_vi_lang(lang: &str) -> bool {
    !lang.trim().eq_ignore_ascii_case("en")
}

fn is_vi(snap: &RuntimeSnapshot) -> bool {
    is_vi_lang(&snap.app_settings.language)
}

fn format_connected_age(connected_at_unix: i64, is_connected: bool, vi: bool) -> String {
    if !is_connected || connected_at_unix <= 0 {
        return if vi {
            "Chưa kết nối".to_string()
        } else {
            "Not connected".to_string()
        };
    }
    let elapsed = (Utc::now().timestamp() - connected_at_unix).max(0);
    if elapsed < 60 {
        if vi {
            "Đã kết nối <1 phút".to_string()
        } else {
            "Connected <1 min".to_string()
        }
    } else if elapsed < 3600 {
        if vi {
            format!("Đã kết nối {} phút", elapsed / 60)
        } else {
            format!("Connected {} min", elapsed / 60)
        }
    } else if vi {
        format!("Đã kết nối {}g {}p", elapsed / 3600, (elapsed % 3600) / 60)
    } else {
        format!("Connected {}h {}m", elapsed / 3600, (elapsed % 3600) / 60)
    }
}

fn localized_connection_state(st: SlotConnectionState, vi: bool) -> &'static str {
    if !vi {
        return st.as_label();
    }
    match st {
        SlotConnectionState::RuntimeUnavailable => "Chưa có Runtime",
        SlotConnectionState::Disconnected => "Ngắt kết nối",
        SlotConnectionState::Connecting => "Đang kết nối...",
        SlotConnectionState::Connected => "Đã kết nối",
        SlotConnectionState::Reconnecting => "Đang kết nối lại...",
        SlotConnectionState::SessionUnavailable => "Phiên không khả dụng",
        SlotConnectionState::SessionBusy => "Phiên đang bận",
        SlotConnectionState::ConnectionFailed => "Lỗi kết nối",
        SlotConnectionState::UnknownOperation => "Cần đối soát",
    }
}

fn localized_slot_operation_state(st: SlotOperationState, vi: bool) -> &'static str {
    if !vi {
        return st.as_label();
    }
    match st {
        SlotOperationState::Idle => "Sẵn sàng",
        SlotOperationState::Sending => "Đang xử lý...",
        SlotOperationState::Cancelling => "Đang hủy...",
        SlotOperationState::Unknown => "Cần đối soát",
    }
}

fn localized_role_label(role: AgentRole, vi: bool) -> &'static str {
    if !vi {
        return role.label();
    }
    match role {
        AgentRole::ChiefSupervisor => "Điều phối & Phê duyệt Kỹ thuật",
        AgentRole::Planner => "Lập kế hoạch",
        AgentRole::Architect => "Kiến trúc hệ thống",
        AgentRole::SeniorExecutor => "Thực thi Chính (Senior)",
        AgentRole::JuniorExecutor => "Thực thi Nhanh (Junior)",
        AgentRole::Researcher => "Khảo sát & Nghiên cứu",
        AgentRole::Debugger => "Chẩn đoán & Gỡ lỗi",
        AgentRole::Tester => "Kiểm thử Độc lập",
        AgentRole::IndependentReviewer => "Kiểm chứng Độc lập",
        AgentRole::ManualChat => "Trò chuyện Trực tiếp (Chỉ đọc / Tư vấn)",
    }
}

fn localized_authority_label(tier: AuthorityTier, vi: bool) -> &'static str {
    if !vi {
        return tier.label();
    }
    match tier {
        AuthorityTier::Da0BridgeDeterministic => "DA0 · Kiểm soát Tất định Bridge",
        AuthorityTier::Da1DelegatedAgent => "DA1 · Agent Thực thi Theo Phân công",
        AuthorityTier::Da2CodexSupervisor => "DA2 · Thẩm quyền Kỹ thuật (Codex)",
        AuthorityTier::Da3ProductAuthority => "DA3 · Thẩm quyền Sản phẩm (Người dùng)",
        AuthorityTier::Da4Prohibited => "DA4 · Bị cấm Tuyệt đối",
    }
}

fn localized_task_state_label(st: TaskState, vi: bool) -> &'static str {
    if !vi {
        return st.label();
    }
    match st {
        TaskState::Draft => "Nháp",
        TaskState::Ready => "Sẵn sàng",
        TaskState::InProgress => "Đang chạy",
        TaskState::WaitingVerification => "Chờ kiểm chứng",
        TaskState::WaitingTechnicalAcceptance => "Chờ duyệt kỹ thuật",
        TaskState::Accepted => "Đã duyệt kỹ thuật",
        TaskState::Completed => "Hoàn thành",
        TaskState::Paused => "Tạm dừng",
        TaskState::Blocked => "Bị chặn",
        TaskState::SuspendedQuota => "Tạm hoãn (Hạn mức)",
        TaskState::Failed => "Thất bại",
        TaskState::Cancelled => "Đã hủy",
    }
}

fn localized_op_state_label(st: OperationState, vi: bool) -> &'static str {
    if !vi {
        return st.label();
    }
    match st {
        OperationState::Created => "Đã tạo",
        OperationState::Queued => "Chờ chạy",
        OperationState::Blocked => "Bị chặn",
        OperationState::Ready => "Sẵn sàng",
        OperationState::Dispatching => "Đang điều phối",
        OperationState::Running => "Đang chạy",
        OperationState::Waiting => "Đang chờ",
        OperationState::Verifying => "Đang kiểm chứng",
        OperationState::Interrupting => "Đang dừng",
        OperationState::Interrupted => "Đã tạm dừng",
        OperationState::Recovering => "Đang khôi phục",
        OperationState::Completed => "Hoàn tất",
        OperationState::Failed => "Thất bại",
        OperationState::Cancelled => "Đã hủy",
        OperationState::Unknown => "Chưa rõ kết quả",
    }
}

fn localized_waiting_reason(wr: WaitingReason, vi: bool) -> &'static str {
    if !vi {
        return wr.label();
    }
    match wr {
        WaitingReason::WaitingApproval => "Chờ cấp quyền ghi",
        WaitingReason::WaitingQuota => "Chờ hạn mức",
        WaitingReason::WaitingReassessment => "Chờ tái đánh giá",
        WaitingReason::WaitingReconciliation => "Chờ đối soát",
    }
}

fn localized_op_kind_label(kind: OperationKind, vi: bool) -> &'static str {
    if !vi {
        return kind.label();
    }
    match kind {
        OperationKind::FrameTaskPrompt => "Định khung & Kế hoạch (Codex)",
        OperationKind::SurveyOrResearch => "Khảo sát & Nghiên cứu",
        OperationKind::ImplementChange => "Thực thi Thay đổi",
        OperationKind::ReviseImplementation => "Sửa đổi Thực thi",
        OperationKind::IndependentVerification => "Kiểm chứng Độc lập",
        OperationKind::TechnicalReview => "Đánh giá Kỹ thuật (Codex)",
    }
}

fn localized_op_kind_short(kind: OperationKind, vi: bool) -> &'static str {
    if !vi {
        return kind.short_label();
    }
    match kind {
        OperationKind::FrameTaskPrompt => "Định khung",
        OperationKind::SurveyOrResearch => "Khảo sát",
        OperationKind::ImplementChange => "Thực thi",
        OperationKind::ReviseImplementation => "Sửa đổi",
        OperationKind::IndependentVerification => "Kiểm chứng",
        OperationKind::TechnicalReview => "Duyệt kỹ thuật",
    }
}

#[allow(dead_code)]
fn localized_required_gate(kind: OperationKind, vi: bool) -> &'static str {
    if !vi {
        return kind.required_gate_label();
    }
    match kind {
        OperationKind::FrameTaskPrompt => "Định khung Chỉ đọc (Slot 1 · Codex)",
        OperationKind::SurveyOrResearch => "Khảo sát Chỉ đọc (Không khóa ghi)",
        OperationKind::ImplementChange => "HG-07 Quyền ghi Phạm vi + Khóa Single-Writer",
        OperationKind::ReviseImplementation => "HG-07 Quyền ghi + Ngân sách Sửa đổi (5)",
        OperationKind::IndependentVerification => "HG-03 Tách biệt Tác giả ≠ Kiểm chứng (Chỉ đọc)",
        OperationKind::TechnicalReview => "Đánh giá Kỹ thuật Độc lập (Codex Chỉ đọc)",
    }
}

fn localized_recovery_label(snap: &RuntimeSnapshot, vi: bool) -> &'static str {
    let raw = snap.recovery_label();
    if !vi {
        return raw;
    }
    match raw {
        "Reconciliation Required" => "Cần đối soát",
        "Paused (Manual)" => "Tạm dừng (Thủ công)",
        "Turn Active" => "Đang chạy lượt",
        "Attention Needed" => "Cần chú ý",
        _ => "Ổn định",
    }
}

/// Lock-light 60fps UI event-loop frame coalescer (`Stage 4B AUD-13`):
/// - Observes every `RuntimeSnapshot` emission via `NotificationTracker` immediately so **zero**
///   turn/milestone completion chimes or toast events are ever lost when intermediate `TextDelta` frames coalesce!
/// - Coalesces rapid background snapshot emissions (`100+` tokens/sec) into at most **1** scheduled
///   `slint::invoke_from_event_loop` callback per UI frame via `ui_sync_queued: AtomicBool`!
struct CoalescedUiSyncQueue {
    /// Serializes `MobileSyncController::on_runtime_snapshot` & `latest_snap` updates between
    /// `RuntimeManager::emit()` and background disk-SHA refresh callbacks so an older snapshot
    /// can NEVER overwrite a newer workflow state at a higher `seq_id` (`M2A-F1-R1`).
    sync_order_lock: Mutex<()>,
    runtime_ref: OnceLock<Arc<RuntimeManager>>,
    latest_snap: Mutex<Option<RuntimeSnapshot>>,
    pending_notifications: Mutex<Vec<AppNotificationEvent>>,
    notif_tracker: Mutex<NotificationTracker>,
    ui_sync_queued: AtomicBool,
}

impl CoalescedUiSyncQueue {
    fn new() -> Self {
        Self {
            sync_order_lock: Mutex::new(()),
            runtime_ref: OnceLock::new(),
            latest_snap: Mutex::new(None),
            pending_notifications: Mutex::new(Vec::new()),
            notif_tracker: Mutex::new(NotificationTracker::default()),
            ui_sync_queued: AtomicBool::new(false),
        }
    }

    fn bind_runtime(&self, rt: Arc<RuntimeManager>) {
        let _ = self.runtime_ref.set(rt);
    }

    fn seed_from_snapshot(&self, snap: &RuntimeSnapshot) {
        self.notif_tracker.lock().unwrap().seed_from_snapshot(snap);
    }

    /// Stores the authoritative latest runtime frame under `sync_order_lock`, records notification
    /// transitions, and returns `true` ONLY when the caller won the `false -> true` transition.
    /// Reading `runtime_ref.snapshot()` **inside** `sync_order_lock` guarantees that even a pre-cloned
    /// `snap_old` from `RuntimeManager::emit()` waiting on `sync_order_lock` can NEVER overwrite a
    /// newer `Completed` state in MobileSync, WebSocket, or Windows UI (`M2A-F1-R1`).
    fn push_snapshot(&self, emitted_snap: RuntimeSnapshot) -> bool {
        let _order = self.sync_order_lock.lock().unwrap();
        let authoritative_snap = self
            .runtime_ref
            .get()
            .map(|rt| rt.snapshot())
            .unwrap_or(emitted_snap);
        let evs = self.notif_tracker.lock().unwrap().observe(&authoritative_snap);
        if let Some(mc) = MOBILE_SYNC_CTRL.get() {
            let mobile_notifs: Vec<mobile_sync::dto::MobileNotificationDto> = evs
                .iter()
                .map(|e| mobile_sync::dto::MobileNotificationDto {
                    tone: e.tone.clone(),
                    title: e.title.clone(),
                    body: e.body.clone(),
                    target_page: e.target_page,
                    target_slot: e.target_slot,
                    target_task_id: e.target_task_id.clone(),
                    target_turn_id: e.target_turn_id.clone(),
                    target_plan_uid: e.target_plan_uid.clone(),
                    allow_sound_and_lockscreen: e.allow_sound_and_lockscreen,
                })
                .collect();
            mc.on_runtime_snapshot(authoritative_snap.clone(), &mobile_notifs);
        }
        if !evs.is_empty() {
            let mut q = self.pending_notifications.lock().unwrap();
            q.extend(evs);
            if q.len() > 32 {
                let drop_n = q.len() - 32;
                q.drain(0..drop_n);
            }
        }
        *self.latest_snap.lock().unwrap() = Some(authoritative_snap);
        self.ui_sync_queued
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    /// Serialized refresh for background disk-SHA completion (`M2A-F1-R1`):
    /// Reads the freshest runtime snapshot **inside** `sync_order_lock` (the exact same lock that
    /// serializes `push_snapshot`), refreshes MobileSync with that latest state, and schedules UI sync
    /// without ever letting a stale snapshot overwrite a newer workflow state.
    fn refresh_mobile_projection_serialized(
        &self,
        snap_provider: impl FnOnce() -> RuntimeSnapshot,
        mc: Option<&Arc<mobile_sync::MobileSyncController>>,
    ) -> RuntimeSnapshot {
        let _order = self.sync_order_lock.lock().unwrap();
        let fresh_snap = snap_provider();
        if let Some(ctrl) = mc {
            ctrl.on_runtime_snapshot(fresh_snap.clone(), &[]);
        }
        fresh_snap
    }

    /// Drains the latest coalesced snapshot and all queued notification events on the UI thread.
    fn drain_frame(&self) -> (Option<RuntimeSnapshot>, Vec<AppNotificationEvent>) {
        self.ui_sync_queued.store(false, Ordering::SeqCst);
        let mut snap = self.latest_snap.lock().unwrap().take();
        // If another thread pushed right after `take()` and saw `ui_sync_queued == false` -> `true` (or before `store(false)`),
        // re-check once if a snapshot is still sitting with `ui_sync_queued == false` so no trailing frame can ever strand!
        if snap.is_none() {
            snap = self.latest_snap.lock().unwrap().take();
        }
        let notifs = std::mem::take(&mut *self.pending_notifications.lock().unwrap());
        (snap, notifs)
    }
}

fn localized_cached_workspace_status(raw: &str, vi: bool) -> &'static str {
    if !vi {
        return match raw {
            "Git Repo" => "Git Repo",
            "Local Dir" => "Local Dir",
            _ => "Missing",
        };
    }
    match raw {
        "Git Repo" => "Kho Git",
        "Local Dir" => "Thư mục",
        _ => "Thiếu đường dẫn",
    }
}

fn snapshot_workspace_is_git(snap: &RuntimeSnapshot, workspace_path: &str) -> bool {
    let ws_trim = workspace_path.trim();
    if ws_trim.is_empty() {
        return false;
    }
    let norm = crate::governance::normalize_workspace_path(ws_trim);
    let active_ws = snap
        .registered_projects
        .iter()
        .find(|p| p.is_selected)
        .or_else(|| snap.registered_projects.first())
        .map(|p| p.workspace_path.as_str())
        .unwrap_or("");
    let active_norm = crate::governance::normalize_workspace_path(active_ws);
    if !active_norm.is_empty() && norm == active_norm {
        return snap.cached_fs.active_is_git_repo || snap.cached_fs.git_workspaces.contains(&norm);
    }
    snap.cached_fs.git_workspaces.contains(&norm)
}

fn map_inline_runs(runs: &[ParsedInlineRun]) -> ModelRc<MdInlineRun> {
    let items: Vec<MdInlineRun> = runs
        .iter()
        .map(|r| MdInlineRun {
            text: SharedString::from(r.text.as_str()),
            is_bold: r.is_bold,
            is_italic: r.is_italic,
            is_code: r.is_code,
        })
        .collect();
    ModelRc::new(VecModel::from(items))
}

fn map_md_blocks(blocks: &[ParsedMdBlock]) -> ModelRc<MdBlockModel> {
    let items: Vec<MdBlockModel> = blocks
        .iter()
        .map(|b| MdBlockModel {
            kind: SharedString::from(b.kind.as_str()),
            text: SharedString::from(b.text.as_str()),
            lead_bold: SharedString::from(b.lead_bold.as_str()),
            runs: map_inline_runs(&b.runs),
            prefix: SharedString::from(b.prefix.as_str()),
            indent_level: b.indent_level,
            code_lang: SharedString::from(b.code_lang.as_str()),
            raw_code: SharedString::from(b.raw_code.as_str()),
            link_label: SharedString::from(b.link_label.as_str()),
            link_target: SharedString::from(b.link_target.as_str()),
            col1: SharedString::from(b.col1.as_str()),
            col2: SharedString::from(b.col2.as_str()),
            col3: SharedString::from(b.col3.as_str()),
            col4: SharedString::from(b.col4.as_str()),
            col1_runs: map_inline_runs(&b.col1_runs),
            col2_runs: map_inline_runs(&b.col2_runs),
            col3_runs: map_inline_runs(&b.col3_runs),
            col4_runs: map_inline_runs(&b.col4_runs),
            col_count: b.col_count,
        })
        .collect();
    ModelRc::new(VecModel::from(items))
}

/// Tracks conversation identity and message-list deltas for Interaction scroll anchoring (DEF-04):
/// - Increments `conversation_gen` whenever the active Agent Slot or bound session changes (cancels stale anchors).
/// - Increments `prepend_ready_seq` ONLY when older messages are prepended above the previous first message.
/// - Increments `append_seq` when new messages or streaming deltas arrive at the tail of the same conversation.
/// - Computes a fast fingerprint so unchanged snapshots skip redundant `set_chat_messages` rebuilds.
const CHAT_INITIAL_VISIBLE_WINDOW: usize = 40;
const CHAT_LOAD_OLDER_STEP: usize = 40;

fn slice_visible_chat_window<'a>(
    msgs: &'a [runtime::LiveMessage],
    window_limit: usize,
) -> (&'a [runtime::LiveMessage], usize) {
    let limit = window_limit.max(CHAT_INITIAL_VISIBLE_WINDOW);
    if msgs.len() <= limit {
        (msgs, 0)
    } else {
        let start = msgs.len() - limit;
        (&msgs[start..], start)
    }
}

#[derive(Debug, Clone)]
struct InteractionScrollTrack {
    last_slot_id: Option<SlotId>,
    last_session_id: String,
    last_msg_count: usize,
    last_first_msg_id: Option<u64>,
    last_last_msg_id: Option<u64>,
    last_last_body_len: usize,
    last_messages_fingerprint: u64,
    conversation_gen: i32,
    prepend_ready_seq: i32,
    append_seq: i32,
    visible_window_limit: usize,
    /// Preserves an explicit expanded window (e.g. Plan Card notification deep-link outside latest 40 messages)
    /// across a channel/tab switch until `observe()` commits `(slot_id, session_id)` (`M3-R1-F2a`).
    pending_window_override: Option<(SlotId, String, usize)>,
}

impl Default for InteractionScrollTrack {
    fn default() -> Self {
        Self {
            last_slot_id: None,
            last_session_id: String::new(),
            last_msg_count: 0,
            last_first_msg_id: None,
            last_last_msg_id: None,
            last_last_body_len: 0,
            last_messages_fingerprint: 0,
            conversation_gen: 0,
            prepend_ready_seq: 0,
            append_seq: 0,
            visible_window_limit: CHAT_INITIAL_VISIBLE_WINDOW,
            pending_window_override: None,
        }
    }
}

impl InteractionScrollTrack {
    fn current_window_limit(&mut self, slot_id: SlotId, session_id: &str) -> usize {
        if let Some((ov_slot, ref ov_sid, ov_limit)) = self.pending_window_override {
            if ov_slot == slot_id && ov_sid == session_id {
                self.visible_window_limit = ov_limit.max(CHAT_INITIAL_VISIBLE_WINDOW);
                return self.visible_window_limit;
            }
        }
        if self.last_slot_id != Some(slot_id) || self.last_session_id != session_id {
            self.visible_window_limit = CHAT_INITIAL_VISIBLE_WINDOW;
        }
        self.visible_window_limit.max(CHAT_INITIAL_VISIBLE_WINDOW)
    }

    fn prepare_window_for_session(&mut self, slot_id: SlotId, session_id: &str, min_limit: usize) -> usize {
        let target_limit = min_limit.max(CHAT_INITIAL_VISIBLE_WINDOW);
        self.pending_window_override = Some((slot_id, session_id.to_string(), target_limit));
        if self.last_slot_id == Some(slot_id) && self.last_session_id == session_id {
            self.visible_window_limit = self.visible_window_limit.max(target_limit);
        }
        target_limit
    }

    fn expand_visible_window(&mut self, step: usize) -> usize {
        self.visible_window_limit = self
            .visible_window_limit
            .max(CHAT_INITIAL_VISIBLE_WINDOW)
            .saturating_add(step);
        self.visible_window_limit
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ScrollSyncResult {
    conversation_changed: bool,
    messages_changed: bool,
    prepended: bool,
    appended_or_streamed: bool,
    conversation_gen: i32,
    prepend_ready_seq: i32,
    append_seq: i32,
}

impl InteractionScrollTrack {
    fn observe(
        &mut self,
        slot_id: SlotId,
        session_id: &str,
        msgs: &[runtime::LiveMessage],
        plan_links_count: usize,
        extra_state_hash: u64,
    ) -> ScrollSyncResult {
        let cur_count = msgs.len();
        let cur_first_id = msgs.first().map(|m| m.id);
        let cur_last_id = msgs.last().map(|m| m.id);
        let cur_last_body_len = msgs.last().map(|m| m.body.len()).unwrap_or(0);
        let fingerprint = compute_messages_fingerprint(
            slot_id,
            session_id,
            msgs,
            plan_links_count,
            extra_state_hash,
        );

        let conversation_changed =
            self.last_slot_id != Some(slot_id) || self.last_session_id != session_id;
        let messages_changed = conversation_changed || fingerprint != self.last_messages_fingerprint;

        let mut prepended = false;
        let mut appended_or_streamed = false;

        if conversation_changed {
            self.conversation_gen = self.conversation_gen.wrapping_add(1);
        } else if cur_count >= self.last_msg_count
            && self.last_first_msg_id.is_some()
            && cur_first_id != self.last_first_msg_id
            && msgs
                .iter()
                .position(|m| Some(m.id) == self.last_first_msg_id)
                .is_some_and(|idx| idx > 0)
        {
            self.prepend_ready_seq = self.prepend_ready_seq.wrapping_add(1);
            prepended = true;
        } else if cur_count > self.last_msg_count
            || cur_last_id != self.last_last_msg_id
            || cur_last_body_len != self.last_last_body_len
        {
            self.append_seq = self.append_seq.wrapping_add(1);
            appended_or_streamed = true;
        }

        self.last_slot_id = Some(slot_id);
        self.last_session_id = session_id.to_string();
        self.pending_window_override = None;
        self.last_msg_count = cur_count;
        self.last_first_msg_id = cur_first_id;
        self.last_last_msg_id = cur_last_id;
        self.last_last_body_len = cur_last_body_len;
        self.last_messages_fingerprint = fingerprint;

        ScrollSyncResult {
            conversation_changed,
            messages_changed,
            prepended,
            appended_or_streamed,
            conversation_gen: self.conversation_gen,
            prepend_ready_seq: self.prepend_ready_seq,
            append_seq: self.append_seq,
        }
    }
}

fn compute_messages_fingerprint(
    slot_id: SlotId,
    session_id: &str,
    msgs: &[runtime::LiveMessage],
    plan_links_count: usize,
    extra_state_hash: u64,
) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    let mix = |h: &mut u64, bytes: &[u8]| {
        for &b in bytes {
            *h ^= b as u64;
            *h = h.wrapping_mul(0x100000001b3);
        }
    };
    mix(&mut h, slot_id.id_str().as_bytes());
    mix(&mut h, session_id.as_bytes());
    mix(&mut h, &(msgs.len() as u64).to_le_bytes());
    mix(&mut h, &(plan_links_count as u64).to_le_bytes());
    mix(&mut h, &extra_state_hash.to_le_bytes());
    for m in msgs {
        mix(&mut h, &m.id.to_le_bytes());
        mix(&mut h, &(m.body.len() as u64).to_le_bytes());
        mix(&mut h, &[if m.streaming { 1 } else { 0 }]);
        mix(&mut h, m.meta.as_bytes());
        mix(&mut h, m.status_text.as_bytes());
        // Include tail bytes of body so in-place edits of equal length also invalidate
        let tail_start = m.body.len().saturating_sub(24);
        mix(&mut h, &m.body.as_bytes()[tail_start..]);
    }
    h
}

fn interaction_scroll_track() -> &'static Mutex<InteractionScrollTrack> {
    static TRACK: OnceLock<Mutex<InteractionScrollTrack>> = OnceLock::new();
    TRACK.get_or_init(|| Mutex::new(InteractionScrollTrack::default()))
}

/// Shared per-message cache/copy/translation key (`msg:<slot_id>:<uid>`) that matches 1:1
/// between an individual Agent Slot view and the Unified 5-Agent Group Chat (`Stage 3.5 §2.1.2`).
fn shared_interaction_message_key(m: &runtime::LiveMessage, fallback_slot: SlotId) -> String {
    let msg_slot_str = if m.slot_id.trim().is_empty() {
        fallback_slot.id_str()
    } else {
        m.slot_id.as_str()
    };
    let msg_uid_part = if m.message_uid.is_empty() {
        m.id.to_string()
    } else {
        m.message_uid.clone()
    };
    format!("msg:{}:{}", msg_slot_str, msg_uid_part)
}

/// Builds the 7-option `Slot:` dropdown list on `InteractionPage` (`Stage 3.5 §2.1.3` + `Phần 1 Agent 6`):
/// - Option `0` (`id: "group"`): Unified Group Chat (`Kênh Chung · Nhóm 6 Agent`)
/// - Options `1..=6` (`id: "codex" | "hydrogen" | "neon" | "carbon" | "flexible" | "agent6"`): 6 isolated Agent Slots.
fn build_interaction_slot_options(snap: &RuntimeSnapshot, vi: bool) -> Vec<DropdownOptionModel> {
    let codex_view = snap.slot(SlotId::Codex);
    let codex_state = localized_connection_state(codex_view.connection_state, vi);
    let mut opts = Vec::with_capacity(7);
    opts.push(DropdownOptionModel {
        id: SharedString::from("group"),
        label: SharedString::from(if vi {
            format!("Kênh Chung (Nhóm 6 Agent · Codex: {})", codex_state)
        } else {
            format!("Group Chat (All 6 Agents · Codex: {})", codex_state)
        }),
        subtitle: SharedString::from(if vi {
            "Gộp phản hồi 6 Agent theo thời gian · Nhắn trực tiếp Codex"
        } else {
            "Chronological feed of all 6 Agents · Messages send to Codex"
        }),
        disabled: false,
    });
    for &sid in &SlotId::ALL {
        let sv = snap.slot(sid);
        opts.push(DropdownOptionModel {
            id: SharedString::from(sid.id_str()),
            label: SharedString::from(format!(
                "{} ({} · {})",
                sid.display_name(),
                sid.slot_number(),
                localized_connection_state(sv.connection_state, vi)
            )),
            subtitle: SharedString::from(format!(
                "{} · {}",
                localized_role_label(sv.assigned_role, vi),
                if sv.selected_session_title.is_empty() {
                    if vi { "Chưa gắn phiên" } else { "Unbound" }
                } else {
                    sv.selected_session_title.as_str()
                }
            )),
            disabled: false,
        });
    }
    opts
}

/// Resolves an `Interaction` `Slot:` dropdown option ID (`"group"` or `"codex".."flexible"`)
/// into `(interaction_group_chat, recipient_slot_id)` (`Stage 3.5 §2.1.3`).
fn resolve_interaction_slot_selection(opt_id: &str) -> (bool, SlotId) {
    if opt_id.trim().eq_ignore_ascii_case("group") {
        (true, SlotId::Codex)
    } else {
        (false, slot_id_from_str(opt_id.trim()))
    }
}

/// Merges messages across all 5 Agent Slots (`Codex`, `Hydrogen`, `Neon`, `Carbon`, `Flexible`)
/// into a unified chronological Group Chat timeline (`Stage 3.5 Req 2`):
/// - Includes all human user messages (`sender_kind == "you"`) and all 5 Agents' responses (`"agent"`, `"error"`).
/// - Excludes raw machine governance dispatch prompt blobs (`sender_kind == "bridge"`) so the Group Chat
///   stays clean and human-readable (while individual slot views retain `"bridge"` prompts intact).
/// - Sorts deterministically by `(m.created_at_ms, m.id)` ("ai nói trước thì hiện trước").
fn build_group_chat_messages(snap: &RuntimeSnapshot) -> Vec<runtime::LiveMessage> {
    let total_cap: usize = SlotId::ALL
        .iter()
        .map(|&sid| snap.slot(sid).messages.len())
        .sum();
    let mut merged = Vec::with_capacity(total_cap);
    for &sid in &SlotId::ALL {
        for m in &snap.slot(sid).messages {
            if m.sender_kind == "bridge" {
                continue;
            }
            let mut item = m.clone();
            if item.slot_id.trim().is_empty() {
                item.slot_id = sid.id_str().to_string();
            }
            merged.push(item);
        }
    }
    merged.sort_by_key(|m| (m.created_at_ms, m.id));
    merged
}

#[derive(Debug, Clone)]
struct PickerUiState {
    open: bool,
    slot_id: SlotId,
    tab: i32, // 0 = Favorites, 1 = Recent, 2 = All Sessions
    search_query: String,
    selected_session_id: String,
}

impl Default for PickerUiState {
    fn default() -> Self {
        Self {
            open: false,
            slot_id: SlotId::Codex,
            tab: 1,
            search_query: String::new(),
            selected_session_id: String::new(),
        }
    }
}

fn selected_project_from_snap(snap: &RuntimeSnapshot) -> (usize, RegisteredProjectRecord) {
    if snap.registered_projects.is_empty() {
        let fallback_ws = std::env::current_dir()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| "C:\\".to_string());
        return (
            0,
            RegisteredProjectRecord {
                project_id: "local-workspace".to_string(),
                name: "Local Workspace".to_string(),
                workspace_path: fallback_ws,
                is_selected: true,
                created_at: String::new(),
                updated_at: String::new(),
            },
        );
    }
    let idx = snap
        .registered_projects
        .iter()
        .position(|p| p.is_selected)
        .unwrap_or(0);
    (idx, snap.registered_projects[idx].clone())
}

fn current_workspace_from_snap(snap: &RuntimeSnapshot) -> String {
    selected_project_from_snap(snap).1.workspace_path
}

fn project_dropdown_options(snap: &RuntimeSnapshot) -> Vec<DropdownOptionModel> {
    snap.registered_projects
        .iter()
        .map(|p| DropdownOptionModel {
            id: SharedString::from(p.project_id.as_str()),
            label: SharedString::from(p.name.as_str()),
            subtitle: SharedString::from(p.workspace_path.as_str()),
            disabled: false,
        })
        .collect()
}

fn project_sidebar_models(snap: &RuntimeSnapshot) -> Vec<ProjectModel> {
    let vi = is_vi(snap);
    snap.registered_projects
        .iter()
        .map(|p| {
            let cached_raw = snap
                .cached_fs
                .project_statuses
                .get(&p.project_id)
                .map(String::as_str)
                .unwrap_or("Local Dir");
            ProjectModel {
                id: SharedString::from(p.project_id.as_str()),
                name: SharedString::from(p.name.as_str()),
                workspace_path: SharedString::from(p.workspace_path.as_str()),
                status_label: SharedString::from(localized_cached_workspace_status(cached_raw, vi)),
                is_selected: p.is_selected,
            }
        })
        .collect()
}

fn localized_settings_category(idx: usize, vi: bool) -> (&'static str, &'static str, &'static str) {
    let base = SETTINGS_CATEGORIES[idx.min(SETTINGS_CATEGORIES.len() - 1)];
    if !vi {
        return base;
    }
    match idx {
        0 => (
            base.0,
            "Tổng quan",
            "Thiết lập giao diện Sáng (Light Theme), ngôn ngữ Tiếng Việt / English, hành vi khởi động và thư mục mặc định.",
        ),
        1 => (
            base.0,
            "Kết nối",
            "Tự động phát hiện runtime nhà cung cấp, xác thực gốc, hạn mức và năng lực CLI.",
        ),
        2 => (
            base.0,
            "Agent",
            "Kiểm tra 5 vị trí Agent cố định, định tuyến Model/Effort thích ứng và ranh giới vai trò bắt buộc.",
        ),
        3 => (
            base.0,
            "Quy trình",
            "Cấu hình điều phối quy trình tuần tự, kiểu sơ đồ DAG và thông báo chuyển giao.",
        ),
        4 => (
            base.0,
            "Sản phẩm",
            "Tùy chọn hiển thị lưới/danh sách sản phẩm, thời hạn lưu nhật ký và khung xem trước.",
        ),
        5 => (
            base.0,
            "Không gian làm việc",
            "Danh sách dự án đã đăng ký, kiểm soát phạm vi đường dẫn NTFS và cơ sở dữ liệu SQLite.",
        ),
        6 => (
            base.0,
            "Thực thi",
            "Chế độ chạy tác vụ (đồng bộ 2 chiều với Quy trình), ngân sách dùng chung 5/5/3/3/2 và chính sách xác nhận.",
        ),
        7 => (
            base.0,
            "Bảo mật",
            "Quản lý cấp quyền, khóa ghi Single-Writer, bảo vệ tệp quy tắc hệ thống và bảo toàn mã VCP.",
        ),
        _ => (
            base.0,
            "Nâng cao",
            "Mức độ chẩn đoán, quy tắc đối soát khôi phục an toàn và khôi phục cài đặt gốc.",
        ),
    }
}

fn format_shared_budget_limits_compact(snap: &RuntimeSnapshot) -> String {
    let lim_for = |key: &str, fallback: i32| -> i32 {
        snap.budgets
            .iter()
            .find(|b| b.key == key)
            .map(|b| clamp_shared_budget_limit(b.limit))
            .unwrap_or(fallback)
    };
    format!(
        "{} / {} / {} / {} / {}",
        lim_for("planning_revision", 5),
        lim_for("implementation_revision", 5),
        lim_for("dynamic_replanning", 3),
        lim_for("transport_retry", 3),
        lim_for("reassessment", 2),
    )
}

pub(crate) fn build_tunable_constants_warning(snap: &RuntimeSnapshot, vi: bool) -> String {
    let cfg = &snap.app_settings;
    let mut warnings: Vec<String> = Vec::new();

    if cfg.evidence_handover_max_bytes != DEFAULT_EVIDENCE_HANDOVER_MAX_BYTES {
        let b = cfg.evidence_handover_max_bytes;
        if b < 1_800 {
            warnings.push(if vi {
                format!(
                    "Cảnh báo: Ngưỡng bàn giao bằng chứng ({b} B, mặc định 3600 B): Đặt dưới 1.800 bytes có thể làm cắt bớt chi tiết báo cáo kiểm chứng/thực thi, dễ khiến Codex hoặc bước sau thiếu dữ liệu và yêu cầu sửa đổi (REVISE) thừa."
                )
            } else {
                format!(
                    "Warning: Evidence handover cap ({b} B, default 3600 B): Setting below 1,800 bytes may truncate verification/implementation details and cause redundant REVISE cycles."
                )
            });
        } else if b > 6_000 {
            warnings.push(if vi {
                format!(
                    "Cảnh báo: Ngưỡng bàn giao bằng chứng ({b} B, mặc định 3600 B): Đặt trên 6.000 bytes giúp giữ trọn báo cáo rất dài nhưng sẽ làm tăng lượng token tiêu thụ ở mọi bước bàn giao tiếp theo trong quy trình."
                )
            } else {
                format!(
                    "Warning: Evidence handover cap ({b} B, default 3600 B): Setting above 6,000 bytes preserves very long reports intact but increases token consumption on downstream handovers."
                )
            });
        } else {
            warnings.push(if vi {
                format!(
                    "Lưu ý: Ngưỡng bàn giao bằng chứng ({b} B, đã đổi khỏi mặc định 3.600 bytes): Giá trị cao hơn giữ nhiều chi tiết hơn nhưng tốn thêm token; giá trị thấp hơn tiết kiệm token hơn."
                )
            } else {
                format!(
                    "Note: Evidence handover cap ({b} B, modified from default 3,600 bytes): Higher values preserve more detail at extra token cost; lower values save tokens."
                )
            });
        }
    }

    if cfg.reassessment_failure_threshold != DEFAULT_REASSESSMENT_FAILURE_THRESHOLD {
        let t = cfg.reassessment_failure_threshold;
        if t > 2 {
            warnings.push(if vi {
                format!(
                    "Cảnh báo: Ngưỡng Tái đánh giá ({t} lần, mặc định 2): Tăng ngưỡng trên 2 lần liên tiếp có thể khiến Agent tự chạy lặp lại hướng sửa sai nhiều vòng, gây tốn quota token trước khi tạm dừng báo cho bạn."
                )
            } else {
                format!(
                    "Warning: Reassessment threshold ({t} failures, default 2): Raising above 2 consecutive failures allows more automated retry loops, increasing token burn risk before pausing."
                )
            });
        } else {
            warnings.push(if vi {
                "Lưu ý: Ngưỡng Tái đánh giá (1 lần, mặc định 2): Đặt bằng 1 sẽ bắt buộc dừng chờ bạn xác nhận Tái đánh giá ngay sau lần yêu cầu sửa đầu tiên (an toàn tối đa nhưng giảm tính tự động).".to_string()
            } else {
                "Note: Reassessment threshold (1 failure, default 2): Halts for manual Reassessment confirmation immediately after the first revision request (maximum control, less automation).".to_string()
            });
        }
    }

    let mut any_budget_above = false;
    let mut any_budget_below = false;
    for b in &snap.budgets {
        if let Some(def_lim) = default_shared_budget_limit(&b.key) {
            if b.limit > def_lim {
                any_budget_above = true;
            } else if b.limit < def_lim {
                any_budget_below = true;
            }
        }
    }
    let live_budgets_str = format_shared_budget_limits_compact(snap);
    if any_budget_above {
        warnings.push(if vi {
            format!(
                "Cảnh báo: Ngân sách thực thi dùng chung ({live_budgets_str}, mặc định 5 / 5 / 3 / 3 / 2): Nâng trần ngân sách cao hơn mặc định cho phép chạy nhiều quy trình dài hơi hơn nhưng giảm rào chắn chống đốt cạn quota 5h/tuần nếu quy trình gặp vòng lặp lỗi."
            )
        } else {
            format!(
                "Warning: Shared execution budgets ({live_budgets_str}, default 5 / 5 / 3 / 3 / 2): Raising budget caps permits longer runs but weakens loop protection against 5h/weekly quota burn."
            )
        });
    }
    if any_budget_below {
        warnings.push(if vi {
            format!(
                "Lưu ý: Ngân sách thực thi dùng chung ({live_budgets_str}, mặc định 5 / 5 / 3 / 3 / 2): Hạ trần ngân sách thấp hơn mặc định có thể khiến quy trình dừng sớm do chạm trần trước khi hoàn tất sửa đổi."
            )
        } else {
            format!(
                "Note: Shared execution budgets ({live_budgets_str}, default 5 / 5 / 3 / 3 / 2): Lowering budget caps below defaults may halt workflows early before revisions finish."
            )
        });
    }

    if cfg.translator_idle_timeout_secs != DEFAULT_TRANSLATOR_IDLE_TIMEOUT_SECS {
        let s = cfg.translator_idle_timeout_secs;
        if s > 300 {
            warnings.push(if vi {
                format!(
                    "Cảnh báo: Tự tắt phiên dịch ngầm ({s}s, mặc định 180s): Giữ tiến trình dịch ngầm sống lâu hơn 300 giây giúp bấm Dịch TV tức thì nhưng sẽ chiếm RAM nền lâu hơn khi không sử dụng."
                )
            } else {
                format!(
                    "Warning: Translator idle timeout ({s}s, default 180s): Keeping the translation sidecar alive past 300s enables instant translation but holds background RAM longer."
                )
            });
        } else if s < 60 {
            warnings.push(if vi {
                format!(
                    "Lưu ý: Tự tắt phiên dịch ngầm ({s}s, mặc định 180s): Đặt dưới 60 giây tiết kiệm RAM tối đa nhưng mỗi lần bấm Dịch TV cách quãng sẽ mất thêm vài giây khởi động lại tiến trình ngầm."
                )
            } else {
                format!(
                    "Note: Translator idle timeout ({s}s, default 180s): Setting below 60s minimizes idle RAM but adds cold-start latency on spaced translations."
                )
            });
        } else {
            warnings.push(if vi {
                format!(
                    "Lưu ý: Tự tắt phiên dịch ngầm ({s}s, đã đổi khỏi mặc định 180 giây)."
                )
            } else {
                format!(
                    "Note: Translator idle timeout ({s}s, modified from default 180s)."
                )
            });
        }
    }

    if cfg.toast_duration_secs != DEFAULT_TOAST_DURATION_SECS {
        let t = cfg.toast_duration_secs;
        if t < 4 {
            warnings.push(if vi {
                format!(
                    "Cảnh báo: Thời gian thông báo góc phải ({t}s, mặc định 6s): Thời gian hiện dưới 4 giây khá nhanh, bạn có thể bỏ lỡ thông báo khi quy trình dừng chờ duyệt."
                )
            } else {
                format!(
                    "Warning: Corner toast duration ({t}s, default 6s): Durations under 4s dismiss quickly and may be missed when a workflow pauses at an approval gate."
                )
            });
        } else {
            warnings.push(if vi {
                format!(
                    "Lưu ý: Thời gian thông báo góc phải ({t}s, đã đổi khỏi mặc định 6 giây): Thẻ thông báo góc màn hình sẽ tự đóng sau {t} giây."
                )
            } else {
                format!(
                    "Note: Corner toast duration ({t}s, modified from default 6s): Corner notifications will auto-dismiss after {t}s."
                )
            });
        }
    }

    if cfg.max_retained_journal_rows != DEFAULT_MAX_RETAINED_JOURNAL_ROWS {
        let r = cfg.max_retained_journal_rows;
        if r > 5_000 {
            warnings.push(if vi {
                format!(
                    "Cảnh báo: Giới hạn nhật ký vận hành ({r} dòng, mặc định 2000): Giữ trên 5.000 dòng nhật ký giúp tra cứu lịch sử vận hành rất sâu nhưng sẽ làm tệp SQLite lớn hơn và tăng nhẹ thời gian dọn dẹp."
                )
            } else {
                format!(
                    "Warning: Operational journal cap ({r} rows, default 2000): Retaining above 5,000 rows provides deeper history but increases SQLite file size and cleanup work."
                )
            });
        } else if r < 500 {
            warnings.push(if vi {
                format!(
                    "Cảnh báo: Giới hạn nhật ký vận hành ({r} dòng, mặc định 2000): Giữ dưới 500 dòng nhật ký sẽ xóa nhanh các log vận hành cũ khi chạy chuỗi nhiều tác vụ."
                )
            } else {
                format!(
                    "Warning: Operational journal cap ({r} rows, default 2000): Retaining fewer than 500 rows prunes older operational events quickly across multi-task runs."
                )
            });
        } else {
            warnings.push(if vi {
                format!(
                    "Lưu ý: Giới hạn nhật ký vận hành ({r} dòng, đã đổi khỏi mặc định 2.000 dòng)."
                )
            } else {
                format!(
                    "Note: Operational journal cap ({r} rows, modified from default 2,000 rows)."
                )
            });
        }
    }

    warnings.join("\n")
}

fn sync_settings_tunable_text_inputs(ui: &MainWindow, snap: &RuntimeSnapshot) {
    let cfg = &snap.app_settings;
    ui.set_settings_evidence_handover_bytes_input(SharedString::from(
        cfg.evidence_handover_max_bytes.to_string(),
    ));
    ui.set_settings_reassessment_threshold_input(SharedString::from(
        cfg.reassessment_failure_threshold.to_string(),
    ));
    ui.set_settings_translator_timeout_input(SharedString::from(
        cfg.translator_idle_timeout_secs.to_string(),
    ));
    ui.set_settings_toast_duration_input(SharedString::from(
        cfg.toast_duration_secs.to_string(),
    ));
    ui.set_settings_max_journal_rows_input(SharedString::from(
        cfg.max_retained_journal_rows.to_string(),
    ));
    ui.set_settings_mobile_sync_port_input(SharedString::from(
        cfg.mobile_sync_port.to_string(),
    ));

    let lim_str = |key: &str, fallback: i32| -> SharedString {
        let lim = snap
            .budgets
            .iter()
            .find(|b| b.key == key)
            .map(|b| clamp_shared_budget_limit(b.limit))
            .unwrap_or(fallback);
        SharedString::from(lim.to_string())
    };
    ui.set_settings_budget_planning_rev_input(lim_str("planning_revision", 5));
    ui.set_settings_budget_impl_rev_input(lim_str("implementation_revision", 5));
    ui.set_settings_budget_dyn_replan_input(lim_str("dynamic_replanning", 3));
    ui.set_settings_budget_transport_retry_input(lim_str("transport_retry", 3));
    ui.set_settings_budget_reassessment_input(lim_str("reassessment", 2));
}

fn build_settings_summary_lines(
    cat_idx: usize,
    snap: &RuntimeSnapshot,
    selected_proj: &RegisteredProjectRecord,
) -> Vec<SummaryLineModel> {
    let vi = is_vi(snap);
    let cfg = &snap.app_settings;
    let lang_lbl = if cfg.language == "vi" { "Tiếng Việt" } else { "English" };
    let startup_lbl = match (cfg.startup_behavior.as_str(), vi) {
        ("interaction", true) => "Mở trang Tương tác",
        ("interaction", false) => "Open Interaction page",
        ("workflows", true) => "Mở trang Quy trình",
        ("workflows", false) => "Open Workflows page",
        (_, true) => "Khôi phục phiên trước",
        (_, false) => "Restore last session",
    };
    let mode_lbl = friendly_execution_mode_label_localized(snap.orchestration.control.execution_mode, vi);
    let agy_connected = snap.connected_agy_slots();
    let codex_lbl = localized_connection_state(snap.slot(SlotId::Codex).connection_state, vi);

    let line = |icon: &str, label: &str, val: String, tone: &str| SummaryLineModel {
        icon_kind: SharedString::from(icon),
        label: SharedString::from(label),
        value: SharedString::from(val),
        tone: SharedString::from(tone),
    };

    let on_off = |b: bool| -> String {
        if vi {
            if b { "Bật".into() } else { "Tắt".into() }
        } else if b {
            "On".into()
        } else {
            "Off".into()
        }
    };

    let dynamic_budgets_str = format_shared_budget_limits_compact(snap);
    let budgets_modified = dynamic_budgets_str != "5 / 5 / 3 / 3 / 2";

    match cat_idx {
        0 => vec![
            line("sun", if vi { "Giao diện" } else { "Theme" }, if vi { "Sáng (Light)".into() } else { "Light".into() }, "blue"),
            line("globe", if vi { "Ngôn ngữ" } else { "Language" }, lang_lbl.into(), "gray"),
            line("play", if vi { "Khởi động" } else { "Startup" }, startup_lbl.into(), "gray"),
            line(
                "bell",
                if vi { "Thông báo góc" } else { "Corner Toast" },
                if cfg.notifications_enabled {
                    format!("{} ({}s)", on_off(true), cfg.toast_duration_secs)
                } else {
                    on_off(false)
                },
                if cfg.notifications_enabled {
                    if cfg.toast_duration_secs != DEFAULT_TOAST_DURATION_SECS { "amber" } else { "green" }
                } else {
                    "gray"
                },
            ),
            line(
                "bell",
                if vi { "Âm thanh báo hiệu" } else { "Audio Chime" },
                on_off(cfg.sound_notifications_enabled),
                if cfg.sound_notifications_enabled { "green" } else { "gray" },
            ),
            line(
                "clock",
                if vi { "Tự tắt dịch ngầm" } else { "Translator Idle" },
                format!("{}s", cfg.translator_idle_timeout_secs),
                if cfg.translator_idle_timeout_secs != DEFAULT_TRANSLATOR_IDLE_TIMEOUT_SECS { "amber" } else { "gray" },
            ),
            line("folder", if vi { "Dự án hiện tại" } else { "Active Project" }, selected_proj.name.clone(), "blue"),
            line(
                "artifacts",
                if vi { "Ngân sách chung" } else { "Shared Budgets" },
                dynamic_budgets_str.clone(),
                if budgets_modified { "amber" } else { "gray" },
            ),
        ],
        1 => vec![
            line("codex", "Codex CLI", codex_lbl.into(), snap.slot(SlotId::Codex).connection_state.tone()),
            line(
                "clock",
                "Codex Pro",
                {
                    let s = format_provider_quota_detail_line(snap.codex_env.quota_snapshot.as_ref(), vi);
                    if s.is_empty() {
                        if vi { "Chưa tải hạn mức".into() } else { "Not probed yet".into() }
                    } else {
                        s
                    }
                },
                if snap.codex_env.quota_snapshot.is_some() { "blue" } else { "gray" },
            ),
            line(
                "hydrogen",
                "AGY ACP",
                if vi {
                    format!("{} / 4 Slot đã kết nối", agy_connected)
                } else {
                    format!("{} / 4 Slots Connected", agy_connected)
                },
                if agy_connected > 0 { "green" } else { "gray" },
            ),
            line(
                "clock",
                "AGY Ultra",
                {
                    let s = format_provider_quota_detail_line(snap.agy_env.quota_snapshot.as_ref(), vi);
                    if s.is_empty() {
                        if vi { "Chưa tải hạn mức".into() } else { "Not probed yet".into() }
                    } else {
                        s
                    }
                },
                if snap.agy_env.quota_snapshot.is_some() { "blue" } else { "gray" },
            ),
            line("shield", if vi { "Xác thực gốc" } else { "Native Auth" }, if vi { "Quản lý bởi CLI nhà cung cấp".into() } else { "Managed by provider CLI".into() }, "green"),
            line(
                "globe",
                if vi { "Đồng bộ iPhone" } else { "iPhone Sync" },
                if cfg.mobile_sync_enabled {
                    format!("Tailscale :{}", cfg.mobile_sync_port)
                } else if vi {
                    "Tắt (Mặc định)".into()
                } else {
                    "Off (Default)".into()
                },
                if cfg.mobile_sync_enabled { "green" } else { "gray" },
            ),
        ],
        2 => vec![
            line("codex", "Slot 1 · Codex", if vi { "Điều phối (Cố định)".into() } else { "Coordinator (Locked)".into() }, "blue"),
            line("hydrogen", "Slot 2 · Hydrogen", localized_role_label(snap.slot(SlotId::Hydrogen).assigned_role, vi).into(), "gray"),
            line("neon", "Slot 3 · Neon", localized_role_label(snap.slot(SlotId::Neon).assigned_role, vi).into(), "gray"),
            line("carbon", "Slot 4 · Carbon", localized_role_label(snap.slot(SlotId::Carbon).assigned_role, vi).into(), "gray"),
            line("flexible", "Slot 5 · Flexible", if vi { "AGY (Bắt buộc xóa ngữ cảnh)".into() } else { "AGY (Mandatory Clear Policy)".into() }, "amber"),
        ],
        3 => vec![
            line("codex", if vi { "Điều phối" } else { "Coordinator" }, if vi { "Codex (Thẩm quyền Kỹ thuật)".into() } else { "Codex (Technical Authority)".into() }, "blue"),
            line("play", if vi { "Chu trình" } else { "Execution" }, if vi { "Kế hoạch -> Thực thi -> Kiểm chứng -> Duyệt".into() } else { "Plan -> Execute -> Verify -> Review".into() }, "green"),
            line("lock", if vi { "Đồng thời" } else { "Concurrency" }, if vi { "Single-Writer (1 Slot ghi)".into() } else { "Single-Writer (1 Active Writer)".into() }, "blue"),
            line(
                "sliders",
                if vi { "Bàn giao bằng chứng" } else { "Evidence Handover" },
                format!("{} B", cfg.evidence_handover_max_bytes),
                if cfg.evidence_handover_max_bytes != DEFAULT_EVIDENCE_HANDOVER_MAX_BYTES { "amber" } else { "green" },
            ),
            line(
                "alert",
                if vi { "Ngưỡng tái đánh giá" } else { "Reassessment Gate" },
                if vi {
                    format!("{} lần", cfg.reassessment_failure_threshold)
                } else {
                    format!("{} failure(s)", cfg.reassessment_failure_threshold)
                },
                if cfg.reassessment_failure_threshold != DEFAULT_REASSESSMENT_FAILURE_THRESHOLD { "amber" } else { "green" },
            ),
            line(
                "workflows",
                if vi { "Kiểu sơ đồ" } else { "Canvas Style" },
                if cfg.workflow_layout_style == "compact" {
                    if vi { "Thu gọn".into() } else { "Compact pipeline".into() }
                } else if vi {
                    "Thẻ ngang".into()
                } else {
                    "Horizontal cards".into()
                },
                "gray",
            ),
            line(
                "bell",
                if vi { "Báo chuyển giao" } else { "Notify on Handoff" },
                on_off(cfg.notify_on_handoff),
                "green",
            ),
        ],
        4 => vec![
            line("clock", if vi { "Lưu nhật ký" } else { "Log Retention" }, cfg.keep_logs_days.clone(), "blue"),
            line(
                "folder",
                if vi { "Kho đa kế hoạch" } else { "Multi-Plan Folder" },
                if cfg.bridge_docs_enabled {
                    format!(
                        "{}/ ({})",
                        cfg.bridge_docs_folder, snap.cached_fs.exported_plan_folders_count
                    )
                } else if vi {
                    "Tắt".into()
                } else {
                    "Off".into()
                },
                if cfg.bridge_docs_enabled { "green" } else { "gray" },
            ),
            line("artifacts", if vi { "Nguồn dữ liệu" } else { "Artifact Source" }, if vi { "100% Bản ghi Runtime Thực".into() } else { "Live Runtime Records Only".into() }, "green"),
            line("info", if vi { "Khung xem trước" } else { "Preview Pane" }, if vi { "Thanh chi tiết bên phải".into() } else { "Right Inspector".into() }, "gray"),
        ],
        5 => vec![
            line(
                "folder",
                if vi { "Dự án đăng ký" } else { "Registered Projects" },
                snap.registered_projects.len().to_string(),
                "blue",
            ),
            line("check", if vi { "Dự án hiện tại" } else { "Active Project" }, selected_proj.name.clone(), "green"),
            line(
                "shield",
                if vi { "Giới hạn đường dẫn" } else { "Path Containment" },
                if vi { "Kiểm tra NTFS chuẩn hóa".into() } else { "Canonical NTFS Enforced".into() },
                "green",
            ),
            line("artifacts", "SQLite Schema", "v9 (WAL Enabled)".into(), "blue"),
        ],
        6 => vec![
            line("neon", if vi { "Chế độ chạy" } else { "Run Mode" }, mode_lbl.into(), "blue"),
            line("lock", if vi { "Số Slot ghi tối đa" } else { "Max Active Writers" }, "1 (Single-Writer)".into(), "green"),
            line("shield", if vi { "Duyệt ghi mã nguồn" } else { "Confirm Source Writes" }, if vi { "Bật (Bắt buộc)".into() } else { "On (Mandatory)".into() }, "green"),
            line(
                "shield",
                if vi { "Duyệt lệnh ngoài" } else { "Confirm External Cmds" },
                on_off(cfg.confirm_external_commands),
                if cfg.confirm_external_commands { "green" } else { "amber" },
            ),
            line(
                "alert",
                if vi { "Ngưỡng tái đánh giá" } else { "Reassessment Gate" },
                if vi {
                    format!("{} lần", cfg.reassessment_failure_threshold)
                } else {
                    format!("{} failure(s)", cfg.reassessment_failure_threshold)
                },
                if cfg.reassessment_failure_threshold != DEFAULT_REASSESSMENT_FAILURE_THRESHOLD { "amber" } else { "green" },
            ),
            line(
                "artifacts",
                if vi { "Ngân sách chung" } else { "Shared Budgets" },
                dynamic_budgets_str,
                if budgets_modified { "amber" } else { "gray" },
            ),
        ],
        7 => vec![
            line("check", if vi { "Nhật ký thao tác" } else { "Operation Logging" }, on_off(true), "green"),
            line("check", if vi { "Kiểm chứng độc lập" } else { "Independent Verifier" }, if vi { "Bắt buộc".into() } else { "Enforced".into() }, "green"),
            line("check", if vi { "Cô lập quy tắc (DEC-144)" } else { "Rule Isolation (DEC-144)" }, if vi { "Được bảo vệ".into() } else { "Protected".into() }, "green"),
            line(
                "shield",
                if vi { "Commit cục bộ VCP" } else { "VCP Boundary Commit" },
                if cfg.vcp_local_commit_enabled {
                    if vi { "Đã bật".into() } else { "Enabled".into() }
                } else if vi {
                    "Tắt (Mặc định an toàn)".into()
                } else {
                    "Off (Safe Default)".into()
                },
                if cfg.vcp_local_commit_enabled { "blue" } else { "gray" },
            ),
            line("clock", if vi { "Thời hạn lưu" } else { "Retention Period" }, cfg.keep_logs_days.clone(), "gray"),
        ],
        _ => vec![
            line("sliders", if vi { "Mức chẩn đoán" } else { "Diagnostics Level" }, cfg.diagnostics_level.clone(), "blue"),
            line(
                "sliders",
                if vi { "Bàn giao bằng chứng" } else { "Evidence Handover" },
                format!("{} B", cfg.evidence_handover_max_bytes),
                if cfg.evidence_handover_max_bytes != DEFAULT_EVIDENCE_HANDOVER_MAX_BYTES { "amber" } else { "green" },
            ),
            line(
                "clock",
                if vi { "Tự tắt dịch ngầm" } else { "Translator Idle" },
                format!("{}s", cfg.translator_idle_timeout_secs),
                if cfg.translator_idle_timeout_secs != DEFAULT_TRANSLATOR_IDLE_TIMEOUT_SECS { "amber" } else { "gray" },
            ),
            line(
                "artifacts",
                if vi { "Giới hạn nhật ký" } else { "Journal Row Cap" },
                if vi {
                    format!("{} dòng", cfg.max_retained_journal_rows)
                } else {
                    format!("{} rows", cfg.max_retained_journal_rows)
                },
                if cfg.max_retained_journal_rows != DEFAULT_MAX_RETAINED_JOURNAL_ROWS { "amber" } else { "blue" },
            ),
            line("shield", if vi { "Khôi phục sự cố" } else { "Crash Recovery" }, if vi { "OUTCOME_UNKNOWN (Không tự chạy lại)".into() } else { "OUTCOME_UNKNOWN (No Blind Replay)".into() }, "green"),
            line("check", if vi { "Trạng thái khôi phục" } else { "Recovery Status" }, localized_recovery_label(snap, vi).into(), "green"),
        ],
    }
}

#[allow(dead_code)]
fn friendly_execution_mode_label(mode: ExecutionMode) -> &'static str {
    friendly_execution_mode_label_localized(mode, false)
}

fn friendly_execution_mode_label_localized(mode: ExecutionMode, vi: bool) -> &'static str {
    if vi {
        match mode {
            ExecutionMode::ReviewOnly => "Chỉ Đọc & Lập Kế hoạch",
            ExecutionMode::ManualTaskExecution => "Chạy Từng Bước (Thủ công)",
            ExecutionMode::SelectedTaskExecution => "Tự động: Tác vụ Hiện tại",
            ExecutionMode::BoundedAutonomousExecution => "Tự động: Hàng đợi Giới hạn",
        }
    } else {
        match mode {
            ExecutionMode::ReviewOnly => "Read & Plan Only",
            ExecutionMode::ManualTaskExecution => "Step-by-Step (Manual)",
            ExecutionMode::SelectedTaskExecution => "Auto: Current Task",
            ExecutionMode::BoundedAutonomousExecution => "Auto: All Queued Tasks",
        }
    }
}

fn friendly_execution_mode_subtitle_localized(mode: ExecutionMode, vi: bool) -> &'static str {
    if vi {
        match mode {
            ExecutionMode::ReviewOnly => "Chỉ đọc khảo sát & lập kế hoạch; chặn mọi thao tác ghi",
            ExecutionMode::ManualTaskExecution => "Chạy từng bước khi nhấn nút (Mặc định an toàn)",
            ExecutionMode::SelectedTaskExecution => "Tự động chuyển tiếp tác vụ hiện tại đến cổng duyệt",
            ExecutionMode::BoundedAutonomousExecution => "Tự động chạy hàng đợi trong giới hạn 5/5/3/3/2",
        }
    } else {
        match mode {
            ExecutionMode::ReviewOnly => "Read-only research & framing; blocks writes",
            ExecutionMode::ManualTaskExecution => "Run 1 step at a time on click (Safe Default)",
            ExecutionMode::SelectedTaskExecution => "Auto-advance current task until gate/acceptance",
            ExecutionMode::BoundedAutonomousExecution => "Auto-advance queued tasks within 5/5/3/3/2 limits",
        }
    }
}

fn execution_mode_from_id(id: &str) -> ExecutionMode {
    match id {
        "APM01" | "review_only" => ExecutionMode::ReviewOnly,
        "APM03" | "selected_task_execution" => ExecutionMode::SelectedTaskExecution,
        "APM04" | "bounded_autonomous_execution" => ExecutionMode::BoundedAutonomousExecution,
        _ => ExecutionMode::ManualTaskExecution,
    }
}

#[allow(dead_code)]
fn execution_mode_dropdown_options() -> Vec<DropdownOptionModel> {
    execution_mode_dropdown_options_localized(false)
}

fn execution_mode_dropdown_options_localized(vi: bool) -> Vec<DropdownOptionModel> {
    [
        ExecutionMode::ReviewOnly,
        ExecutionMode::ManualTaskExecution,
        ExecutionMode::SelectedTaskExecution,
        ExecutionMode::BoundedAutonomousExecution,
    ]
    .iter()
    .map(|&m| DropdownOptionModel {
        id: SharedString::from(m.code()),
        label: SharedString::from(friendly_execution_mode_label_localized(m, vi)),
        subtitle: SharedString::from(friendly_execution_mode_subtitle_localized(m, vi)),
        disabled: false,
    })
    .collect()
}

fn slot_provider_dropdown_options(slot_id: SlotId, snap: &RuntimeSnapshot) -> (Vec<DropdownOptionModel>, usize) {
    let slot = snap.slot(slot_id);
    if !slot_id.allows_provider_switch() {
        let label = match slot.provider {
            ProviderKind::Codex => "OpenAI Codex (Native CLI)",
            ProviderKind::Agy => "AGY (Antigravity ACP)",
        };
        return (
            vec![DropdownOptionModel {
                id: SharedString::from(slot.provider.as_str()),
                label: SharedString::from(label),
                subtitle: SharedString::from("Fixed runtime provider for this slot"),
                disabled: false,
            }],
            0,
        );
    }
    let opts = vec![
        DropdownOptionModel {
            id: SharedString::from("agy"),
            label: SharedString::from("AGY (Antigravity ACP)"),
            subtitle: SharedString::from("Antigravity ACP runtime"),
            disabled: false,
        },
        DropdownOptionModel {
            id: SharedString::from("codex"),
            label: SharedString::from("OpenAI Codex (Native CLI)"),
            subtitle: SharedString::from("OpenAI Codex native CLI runtime"),
            disabled: false,
        },
    ];
    let idx = if slot.provider == ProviderKind::Codex { 1 } else { 0 };
    (opts, idx)
}

fn slot_model_dropdown_options(slot_id: SlotId, snap: &RuntimeSnapshot) -> (Vec<DropdownOptionModel>, usize) {
    let slot = snap.slot(slot_id);
    if let Some(fixed) = slot_id.expected_fixed_model() {
        return (
            vec![DropdownOptionModel {
                id: SharedString::from(fixed),
                label: SharedString::from(format_model_display(fixed, snap, slot.provider)),
                subtitle: SharedString::from("Fixed slot model policy"),
                disabled: false,
            }],
            0,
        );
    }
    let mut opts = vec![DropdownOptionModel {
        id: SharedString::from(""),
        label: SharedString::from(if slot.provider == ProviderKind::Codex {
            "Runtime Default"
        } else {
            "AGY Default"
        }),
        subtitle: SharedString::from("Use provider native default model"),
        disabled: false,
    }];
    let native_models = snap.provider_models(slot.provider);
    if !native_models.is_empty() {
        for m in native_models {
            if slot_id.allows_model(&m.id) {
                opts.push(DropdownOptionModel {
                    id: SharedString::from(m.id.as_str()),
                    label: SharedString::from(m.display_name.as_str()),
                    subtitle: SharedString::from(m.id.as_str()),
                    disabled: false,
                });
            }
        }
    } else if slot.provider == ProviderKind::Agy {
        for id in ["gemini-4-hydrogen", "gemini-4-neon", "gemini-4-carbon"] {
            if slot_id.allows_model(id) {
                opts.push(DropdownOptionModel {
                    id: SharedString::from(id),
                    label: SharedString::from(format_model_display(id, snap, ProviderKind::Agy)),
                    subtitle: SharedString::from(id),
                    disabled: false,
                });
            }
        }
    }
    let idx = opts
        .iter()
        .position(|o| o.id.as_str() == slot.requested_model.as_str())
        .unwrap_or(0);
    (opts, idx)
}

fn slot_effort_dropdown_options(slot_id: SlotId, snap: &RuntimeSnapshot) -> (Vec<DropdownOptionModel>, usize) {
    let slot = snap.slot(slot_id);
    let mut ids: Vec<String> = vec![String::new()];
    if !slot.available_efforts.is_empty() {
        for e in &slot.available_efforts {
            ids.push(e.clone());
        }
    } else {
        let model_id = if !slot.requested_model.is_empty() {
            slot.requested_model.as_str()
        } else {
            slot.observed_model.as_deref().unwrap_or("")
        };
        if let Some(m) = snap
            .provider_models(slot.provider)
            .iter()
            .find(|m| m.id == model_id)
        {
            for e in &m.supported_efforts {
                ids.push(e.clone());
            }
        }
        if ids.len() == 1 {
            let defaults: &[&str] = if slot.provider == ProviderKind::Codex {
                &["low", "medium", "high", "xhigh"]
            } else if model_id == "gemini-4-carbon" {
                &["low", "medium", "high"]
            } else {
                &["low", "medium", "high", "xhigh"]
            };
            for d in defaults {
                ids.push((*d).to_string());
            }
        }
    }
    let opts: Vec<DropdownOptionModel> = ids
        .iter()
        .map(|id| DropdownOptionModel {
            id: SharedString::from(id.as_str()),
            label: SharedString::from(format_effort_display(id)),
            subtitle: SharedString::new(),
            disabled: false,
        })
        .collect();
    let idx = ids
        .iter()
        .position(|id| id == &slot.requested_effort)
        .unwrap_or(0);
    (opts, idx)
}

fn slot_role_dropdown_options(slot_id: SlotId, snap: &RuntimeSnapshot) -> (Vec<DropdownOptionModel>, usize) {
    let cur_role = snap.slot(slot_id).assigned_role;
    let valid_roles = AgentRole::selectable_roles_for_slot(slot_id);
    let opts: Vec<DropdownOptionModel> = valid_roles
        .iter()
        .map(|r| DropdownOptionModel {
            id: SharedString::from(r.as_str()),
            label: SharedString::from(r.label()),
            subtitle: SharedString::from(if r.is_read_only_role() {
                "Read-only / verification role"
            } else {
                "Write-capable when explicitly approved"
            }),
            disabled: false,
        })
        .collect();
    let idx = valid_roles.iter().position(|r| *r == cur_role).unwrap_or(0);
    (opts, idx)
}

#[allow(dead_code)]
fn slot_short_badge_live(slot_id: SlotId, snap: &RuntimeSnapshot) -> String {
    let conn = snap.slot(slot_id).connection_state.as_label();
    format!("{} (Slot {} · {})", slot_id.display_name(), slot_id.as_index() + 1, conn)
}

#[allow(dead_code)]
fn new_task_executor_dropdown_options(
    selected: SlotId,
    snap: &RuntimeSnapshot,
) -> (Vec<DropdownOptionModel>, usize) {
    let order = [
        SlotId::Hydrogen,
        SlotId::Neon,
        SlotId::Carbon,
        SlotId::Flexible,
        SlotId::Codex,
    ];
    let opts: Vec<DropdownOptionModel> = order
        .iter()
        .map(|&s| DropdownOptionModel {
            id: SharedString::from(s.id_str()),
            label: SharedString::from(slot_short_badge_live(s, snap)),
            subtitle: SharedString::from(if s == SlotId::Codex {
                "Supervisor / bounded write only"
            } else {
                "Implementation & bounded execution"
            }),
            disabled: false,
        })
        .collect();
    let idx = order.iter().position(|s| *s == selected).unwrap_or(0);
    (opts, idx)
}

#[allow(dead_code)]
fn new_task_verifier_dropdown_options(
    executor: SlotId,
    selected: SlotId,
    snap: &RuntimeSnapshot,
) -> (Vec<DropdownOptionModel>, usize) {
    let order = [
        SlotId::Carbon,
        SlotId::Neon,
        SlotId::Hydrogen,
        SlotId::Flexible,
    ];
    let opts: Vec<DropdownOptionModel> = order
        .iter()
        .map(|&s| {
            let is_conflict = s == executor;
            DropdownOptionModel {
                id: SharedString::from(s.id_str()),
                label: SharedString::from(slot_short_badge_live(s, snap)),
                subtitle: SharedString::from(if is_conflict {
                    "Disabled — cannot verify own code"
                } else {
                    "Independent verification slot"
                }),
                disabled: is_conflict,
            }
        })
        .collect();
    let idx = order.iter().position(|s| *s == selected).unwrap_or(0);
    (opts, idx)
}

#[allow(dead_code)]
fn pick_non_conflicting_verifier(executor: SlotId, current_verifier: SlotId) -> SlotId {
    if current_verifier != executor {
        return current_verifier;
    }
    [
        SlotId::Carbon,
        SlotId::Neon,
        SlotId::Hydrogen,
        SlotId::Flexible,
    ]
    .into_iter()
    .find(|&s| s != executor)
    .unwrap_or(SlotId::Carbon)
}

fn slot_id_from_str(id: &str) -> SlotId {
    match id {
        "codex" => SlotId::Codex,
        "hydrogen" => SlotId::Hydrogen,
        "neon" => SlotId::Neon,
        "carbon" => SlotId::Carbon,
        "flexible" => SlotId::Flexible,
        "agent6" | "agent_6" | "agent-6" => SlotId::Agent6,
        _ => SlotId::Hydrogen,
    }
}

fn agent_role_from_str(id: &str) -> AgentRole {
    AgentRole::from_str(id)
}

fn map_budgets(snap: &RuntimeSnapshot) -> ModelRc<BudgetModel> {
    let vi = is_vi(snap);
    let items: Vec<BudgetModel> = snap
        .budgets
        .iter()
        .map(|b| {
            let lbl = if vi {
                match b.key.as_str() {
                    "planning_revision" => "Sửa đổi Kế hoạch",
                    "implementation_revision" => "Sửa đổi Thực thi",
                    "dynamic_replanning" => "Tái lập Kế hoạch",
                    "transport_retry" => "Thử lại Kết nối",
                    "reassessment" => "Tái đánh giá",
                    _ => b.label.as_str(),
                }
            } else {
                b.label.as_str()
            };
            BudgetModel {
                label: SharedString::from(lbl),
                used: b.used,
                limit: b.limit,
            }
        })
        .collect();
    ModelRc::new(VecModel::from(items))
}

fn map_settings_categories(vi: bool) -> ModelRc<SettingsCategoryModel> {
    let items: Vec<SettingsCategoryModel> = (0..SETTINGS_CATEGORIES.len())
        .map(|idx| {
            let (id, label, sub) = localized_settings_category(idx, vi);
            SettingsCategoryModel {
                id: SharedString::from(id),
                label: SharedString::from(label),
                subtitle: SharedString::from(sub),
            }
        })
        .collect();
    ModelRc::new(VecModel::from(items))
}

fn map_aux_rows(tab: &str, vi: bool) -> ModelRc<AuxRowModel> {
    let items: Vec<AuxRowModel> = DEMO_AUX_ROWS
        .iter()
        .filter(|r| r.tab == tab)
        .map(|r| {
            if !vi {
                return AuxRowModel {
                    code: SharedString::from(r.code),
                    category: SharedString::from(r.category),
                    message: SharedString::from(r.message),
                    status: SharedString::from(r.status),
                };
            }
            let (cat, msg, st) = match r.code {
                "RUNTIME" => (
                    "Chờ lệnh",
                    "Không có lượt chạy đang hoạt động; adapter Codex & AGY sẵn sàng trong Kết nối",
                    "Sẵn sàng",
                ),
                "WORKFLOWS" => (
                    "Điều phối",
                    "Điều phối quy trình đa Agent tuần tự theo kế hoạch Codex",
                    "Hoạt động",
                ),
                "SLINT-INIT" => (
                    "Giao diện",
                    "Ứng dụng desktop gốc Rust + Slint khởi chạy với Giao diện Sáng (Light Theme) đồng nhất",
                    "Sẵn sàng",
                ),
                "EVIDENCE-GATE" => (
                    "Kiểm chứng",
                    "Sản phẩm được trích xuất 100% từ dữ liệu vận hành thực tế",
                    "Bảo vệ",
                ),
                "RECOVERY" => (
                    "Ổn định",
                    "0 thao tác chưa rõ kết quả, 0 khóa ghi treo, 0 yêu cầu cấp quyền cũ",
                    "Sạch",
                ),
                "BUDGETS" => (
                    "5/5/3/3/2",
                    "Kế hoạch 5 | Thực thi 5 | Tái lập 3 | Thử lại 3 | Tái đánh giá 2",
                    "Khóa cứng",
                ),
                _ => (r.category, r.message, r.status),
            };
            AuxRowModel {
                code: SharedString::from(r.code),
                category: SharedString::from(cat),
                message: SharedString::from(msg),
                status: SharedString::from(st),
            }
        })
        .collect();
    ModelRc::new(VecModel::from(items))
}

fn truncate_single_line_aux(raw: &str, max_chars: usize) -> String {
    let flat: String = raw
        .replace('\r', " ")
        .replace('\n', " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if flat.chars().count() <= max_chars {
        flat
    } else {
        let mut out: String = flat.chars().take(max_chars).collect();
        out.push_str("…");
        out
    }
}

fn map_runtime_event_rows(snap: &RuntimeSnapshot) -> ModelRc<AuxRowModel> {
    if snap.events.is_empty() {
        return map_aux_rows("events", is_vi(snap));
    }
    let items: Vec<AuxRowModel> = snap
        .events
        .iter()
        .map(|ev| AuxRowModel {
            code: SharedString::from(ev.code.as_str()),
            category: SharedString::from(ev.category.as_str()),
            message: SharedString::from(truncate_single_line_aux(&ev.message, 200)),
            status: SharedString::from(ev.status.as_str()),
        })
        .collect();
    ModelRc::new(VecModel::from(items))
}

fn format_effort_display(eff: &str) -> String {
    format_effort_display_localized(eff, false)
}

fn format_effort_display_localized(eff: &str, vi: bool) -> String {
    match eff.trim().to_ascii_lowercase().as_str() {
        "" => if vi { "Mặc định Runtime".to_string() } else { "Runtime Default".to_string() },
        "low" => if vi { "Thấp (Low)".to_string() } else { "Low".to_string() },
        "medium" => if vi { "Trung bình (Medium)".to_string() } else { "Medium".to_string() },
        "high" => if vi { "Cao (High)".to_string() } else { "High".to_string() },
        "xhigh" => if vi { "Rất cao (Extra High)".to_string() } else { "Extra High".to_string() },
        "max" => "Max".to_string(),
        "ultra" => "Ultra".to_string(),
        other => other.to_string(),
    }
}

fn format_model_display(model_id: &str, snap: &RuntimeSnapshot, provider: ProviderKind) -> String {
    let vi = is_vi(snap);
    let trimmed = model_id.trim();
    if trimmed.is_empty() {
        return match (provider, vi) {
            (ProviderKind::Codex, true) => "Mặc định Codex".to_string(),
            (ProviderKind::Codex, false) => "Runtime Default".to_string(),
            (ProviderKind::Agy, true) => "Mặc định AGY".to_string(),
            (ProviderKind::Agy, false) => "AGY Default".to_string(),
        };
    }
    if let Some(m) = snap
        .provider_models(provider)
        .iter()
        .find(|m| m.id == trimmed)
    {
        return m.display_name.clone();
    }
    match trimmed {
        "gemini-4-hydrogen" => "Gemini 4 Hydrogen".to_string(),
        "gemini-4-neon" => "Gemini 4 Neon".to_string(),
        "gemini-4-carbon" => "Gemini 4 Carbon".to_string(),
        "standard" => if vi { "Tầng Tiêu chuẩn (AGY)".to_string() } else { "Standard Tier (AGY)".to_string() },
        "strong" => if vi { "Tầng Mạnh (AGY)".to_string() } else { "Strong Tier (AGY)".to_string() },
        "fast" => if vi { "Tầng Nhanh (AGY)".to_string() } else { "Fast Tier (AGY)".to_string() },
        "codex-native" => if vi { "Codex Gốc (Cố định)".to_string() } else { "Codex Native (Locked)".to_string() },
        _ => trimmed.to_string(),
    }
}

fn build_slot_model(slot_view: &AgentSlotRuntimeView, snap: &RuntimeSnapshot) -> AgentSlotModel {
    let vi = is_vi(snap);
    let idx = slot_view.slot_id.as_index();
    let spec = &APPROVED_AGENT_SLOTS[idx];

    let provider_avail = match slot_view.provider {
        ProviderKind::Codex => snap
            .codex_env
            .availability
            .as_ref()
            .is_some_and(|a| a.available),
        ProviderKind::Agy => snap
            .agy_env
            .availability
            .as_ref()
            .is_some_and(|a| a.available),
    };

    let is_connected = slot_view.connection_state == SlotConnectionState::Connected;
    let is_connecting = matches!(
        slot_view.connection_state,
        SlotConnectionState::Connecting | SlotConnectionState::Reconnecting
    );
    let is_busy = is_connecting
        || matches!(
            slot_view.operation_state,
            SlotOperationState::Sending | SlotOperationState::Cancelling
        );
    let is_unknown = slot_view.operation_state == SlotOperationState::Unknown
        || slot_view.connection_state == SlotConnectionState::UnknownOperation;

    let has_bound = !slot_view.selected_session_id.is_empty();
    let can_connect = provider_avail && has_bound && !is_connected && !is_busy && !is_unknown;
    let can_reconnect = provider_avail && has_bound && !is_busy && !is_unknown;
    let can_unbind = has_bound && !is_connected && !is_busy && !is_unknown;
    let can_clear_flexible = slot_view.slot_id == SlotId::Flexible
        && !is_busy
        && !is_unknown
        && (has_bound || is_connected || !slot_view.messages.is_empty());
    let can_switch_provider =
        slot_view.slot_id.allows_provider_switch() && !is_connected && !is_busy && !is_unknown;

    let effective_model_id = slot_view
        .observed_model
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(slot_view.requested_model.as_str());
    let model_label = format_model_display(effective_model_id, snap, slot_view.provider);

    let model_detail = match (
        slot_view.requested_model.as_str(),
        slot_view.observed_model.as_deref(),
    ) {
        (req, Some(obs)) if !req.is_empty() && req != obs => {
            if vi {
                format!("Yêu cầu: {} · Thực tế: {}", req, obs)
            } else {
                format!("Requested: {} · Observed: {}", req, obs)
            }
        }
        (_, Some(obs)) if !obs.is_empty() => {
            if vi { format!("Thực tế: {}", obs) } else { format!("Observed: {}", obs) }
        }
        (req, None) if !req.is_empty() => {
            if vi {
                format!("Định tuyến: {} (chờ kết nối)", req)
            } else {
                format!("Routed: {} (not yet connected)", req)
            }
        }
        _ => String::new(),
    };

    let eff_str = slot_view
        .observed_effort
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(slot_view.requested_effort.as_str());
    let effort_label = format_effort_display_localized(eff_str, vi);

    let active_or_selected_sid = if !slot_view.active_session_id.is_empty() {
        slot_view.active_session_id.as_str()
    } else {
        slot_view.selected_session_id.as_str()
    };
    let slot_session_label = if active_or_selected_sid.is_empty() {
        None
    } else {
        snap.session_labels.get(&(
            slot_view.provider.as_str().to_string(),
            active_or_selected_sid.to_string(),
        ))
    };
    let session_title = if !slot_view.selected_session_title.is_empty() {
        format_session_title_with_label(
            Some(slot_view.selected_session_title.as_str()),
            active_or_selected_sid,
            slot_session_label,
        )
    } else if !active_or_selected_sid.is_empty() {
        match slot_session_label {
            Some(lbl) => format_session_title_with_label(None, active_or_selected_sid, Some(lbl)),
            None => short_id(active_or_selected_sid),
        }
    } else {
        String::new()
    };

    let session_status = if is_connected {
        if vi {
            format!("Đã kết nối ({})", short_id(&slot_view.active_session_id))
        } else {
            format!("Connected ({})", short_id(&slot_view.active_session_id))
        }
    } else if has_bound {
        if vi {
            format!("Đã gắn phiên ({})", short_id(&slot_view.selected_session_id))
        } else {
            format!("Bound ({})", short_id(&slot_view.selected_session_id))
        }
    } else if vi {
        "Chưa gắn phiên".to_string()
    } else {
        "Unbound".to_string()
    };

    let (quota_badge, quota_exhausted) = if slot_view.provider == ProviderKind::Codex {
        if let Some(q) = &snap.codex_env.quota_snapshot {
            if q.is_quota_exhausted() {
                let sec = q
                    .secondary
                    .as_ref()
                    .map(|s| format!("weekly {}%", s.used_percent))
                    .unwrap_or_else(|| "exhausted".into());
                let reset = q
                    .reset_summary()
                    .map(|r| format!(" · {}", r))
                    .unwrap_or_default();
                let msg = if vi {
                    format!("Hết hạn mức ({}{})", sec, reset)
                } else {
                    format!("Quota Exhausted ({}{})", sec, reset)
                };
                (msg, true)
            } else {
                (String::new(), false)
            }
        } else {
            (String::new(), false)
        }
    } else {
        (String::new(), false)
    };

    let provider_label = match (slot_view.provider, vi) {
        (ProviderKind::Codex, true) => "OpenAI Codex (Native CLI · Cố định)",
        (ProviderKind::Codex, false) => "OpenAI Codex (Native CLI)",
        (ProviderKind::Agy, true) => "Antigravity AGY (ACP · Cố định)",
        (ProviderKind::Agy, false) => "AGY (Antigravity ACP)",
    };

    let pending_approval_count = snap
        .governance
        .approvals
        .iter()
        .filter(|a| {
            a.status == ApprovalStatus::Pending && a.target_slot_id == slot_view.slot_id.id_str()
        })
        .count() as i32;

    let short_role_str = if vi {
        match slot_view.slot_id {
            SlotId::Codex => "Điều phối",
            SlotId::Hydrogen => "Khảo sát / Thực thi",
            SlotId::Neon => "Thực thi",
            SlotId::Carbon => "Kiểm chứng",
            SlotId::Flexible => "Linh hoạt (AGY)",
            SlotId::Agent6 => "Phụ trợ Agent 6",
        }
    } else {
        spec.short_role
    };

    let approved_role_str = localized_role_label(slot_view.assigned_role, vi);
    let authority_summary_str = if vi {
        match slot_view.slot_id {
            SlotId::Codex => "Giám sát Kỹ thuật Chính — lập kế hoạch, đánh giá độc lập & phê duyệt kỹ thuật (không sửa thẳng mã trừ ngoại lệ được duyệt)",
            SlotId::Hydrogen => "Khảo sát / Thực thi AGY — chỉ đọc khi khảo sát; ghi mã nguồn trong phạm vi được cấp quyền Single-Writer",
            SlotId::Neon => "Thực thi AGY — thực hiện & sửa đổi thay đổi trong phạm vi đường dẫn mục tiêu được phê duyệt",
            SlotId::Carbon => "Kiểm chứng Độc lập AGY — chỉ đọc xác minh chất lượng (tách biệt bắt buộc Tác giả ≠ Kiểm chứng)",
            SlotId::Flexible => "Slot Linh hoạt AGY (PAS05) — hỗ trợ khảo sát/thực thi/kiểm chứng; bắt buộc xóa ngữ cảnh trước khi tái phân công",
            SlotId::Agent6 => "Phiên Hydrogen tách riêng cho User/Codex (không tham gia slot quy trình; mặc định chỉ đọc)",
        }
    } else {
        spec.authority_summary
    };

    let model_policy_str = if vi {
        match slot_view.slot_id {
            SlotId::Codex => "Giữ nguyên cấu hình Codex CLI gốc (AAH-R10 — không ghi đè model/effort)",
            _ => "Tự động chọn Model & Mức suy luận tối thiểu đủ dùng (CX1 -> low, CX2 -> medium, CX3/CX4 -> high; nâng +1 bậc khi sửa đổi thất bại từ lần 2)",
        }
    } else {
        match slot_view.slot_id {
            SlotId::Codex => "Preserves user's native Codex CLI config (AAH-R10 — zero model/effort override)",
            _ => "Adaptive Minimum Sufficient Effort (CX1 -> low, CX2 -> medium, CX3/CX4 -> high; +1 step escalation on 2nd+ failed revision)",
        }
    };

    let settings_role_str = if vi {
        match slot_view.slot_id {
            SlotId::Codex => "Điều phối & Phê duyệt Kỹ thuật (Khóa cố định)",
            SlotId::Hydrogen => "Khảo sát & Thực thi (AGY)",
            SlotId::Neon => "Thực thi & Sửa đổi (AGY)",
            SlotId::Carbon => "Kiểm chứng Độc lập (AGY)",
            SlotId::Flexible => "Chuyên trách Linh hoạt (AGY · Bắt buộc xóa ngữ cảnh)",
            SlotId::Agent6 => "Agent 6 Phụ trợ Độc lập (Hydrogen · Chỉ đọc mặc định)",
        }
    } else {
        spec.settings_role_label
    };

    // Inspect active operation routing rationale for this slot if any exists
    let active_op_for_slot = snap
        .orchestration
        .operations
        .iter()
        .rev()
        .find(|o| {
            o.slot_id == slot_view.slot_id
                && !matches!(o.state, OperationState::Cancelled)
                && !o.routing_rationale.is_empty()
        });

    let adaptive_posture = if slot_view.slot_id == SlotId::Codex {
        if vi {
            "Cố định · Codex Gốc (AAH-R10)".to_string()
        } else {
            "Fixed · Native Codex (AAH-R10)".to_string()
        }
    } else if let Some(op) = active_op_for_slot {
        if vi {
            format!(
                "Tự động ({} · Suy luận: {})",
                op.complexity_level,
                if op.target_effort.is_empty() { "medium" } else { op.target_effort.as_str() }
            )
        } else {
            format!(
                "Adaptive ({} · Effort: {})",
                op.complexity_level,
                if op.target_effort.is_empty() { "medium" } else { op.target_effort.as_str() }
            )
        }
    } else if vi {
        "Tự động điều phối (CX1–CX4 · II.7)".to_string()
    } else {
        "Adaptive Resolver (CX1–CX4 · II.7)".to_string()
    };

    let adaptive_rationale = if let Some(op) = active_op_for_slot {
        op.routing_rationale.clone()
    } else {
        model_policy_str.to_string()
    };

    AgentSlotModel {
        id: SharedString::from(spec.id),
        slot_number: SharedString::from(spec.slot_number),
        name: SharedString::from(spec.name),
        short_role: SharedString::from(short_role_str),
        approved_role: SharedString::from(approved_role_str),
        provider_kind: SharedString::from(slot_view.provider.as_str()),
        provider_label: SharedString::from(provider_label),
        connection_status: SharedString::from(localized_connection_state(slot_view.connection_state, vi)),
        connection_tone: SharedString::from(slot_view.connection_state.tone()),
        is_connected,
        is_connecting,
        is_busy,
        is_unknown,
        can_connect,
        can_reconnect,
        can_unbind,
        can_clear_flexible,
        can_switch_provider,
        model_label: SharedString::from(model_label),
        model_detail: SharedString::from(model_detail),
        effort_label: SharedString::from(effort_label),
        session_id: SharedString::from(slot_view.selected_session_id.as_str()),
        session_title: SharedString::from(session_title),
        session_status: SharedString::from(session_status),
        operation_label: SharedString::from(localized_slot_operation_state(slot_view.operation_state, vi)),
        quota_badge: SharedString::from(quota_badge),
        quota_exhausted,
        error_text: SharedString::from(slot_view.error.as_deref().unwrap_or("")),
        warning_text: SharedString::from(slot_view.config_warning.as_deref().unwrap_or("")),
        session_generation: slot_view.session_generation as i32,
        connected_age: SharedString::from(format_connected_age(
            slot_view.connected_at_unix,
            is_connected,
            vi,
        )),
        current_assignment: SharedString::from(if slot_view.current_assignment.is_empty() {
            if vi { "Sẵn sàng chờ điều phối" } else { "Ready for assignment" }
        } else {
            slot_view.current_assignment.as_str()
        }),
        authority_summary: SharedString::from(authority_summary_str),
        model_policy: SharedString::from(model_policy_str),
        settings_role_label: SharedString::from(settings_role_str),
        role_locked: true,
        model_locked: true,
        pending_approval_count,
        adaptive_posture_label: SharedString::from(adaptive_posture),
        adaptive_rationale: SharedString::from(adaptive_rationale),
    }
}

fn build_picker_projection(
    snap: &RuntimeSnapshot,
    picker: &PickerUiState,
) -> (
    Vec<SessionPickerRowModel>,
    i32,
    i32,
    i32,
    bool,
    String,
) {
    let slot_view = snap.slot(picker.slot_id);
    let provider = slot_view.provider;
    let prov_str = provider.as_str();

    let discovered: &[SessionSummary] = match provider {
        ProviderKind::Codex => &snap.codex_env.discovered_sessions,
        ProviderKind::Agy => &snap.agy_env.discovered_sessions,
    };

    let fav_ids: HashSet<&str> = snap
        .favorites
        .iter()
        .filter(|f| f.provider == prov_str)
        .map(|f| f.session_id.as_str())
        .collect();

    let make_row_from_summary = |s: &SessionSummary| -> SessionPickerRowModel {
        let assigned = snap.assigned_slot_for(provider, &s.id);
        let assigned_to_other = assigned.is_some_and(|owner| owner != picker.slot_id);
        let assigned_label = assigned.map(|o| o.badge_label()).unwrap_or_default();
        let lbl = snap
            .session_labels
            .get(&(prov_str.to_string(), s.id.clone()));
        let title = format_session_title_with_label(s.name.as_deref(), &s.id, lbl);

        let (is_selectable, blocked_reason) = if assigned_to_other {
            (
                false,
                format!(
                    "Assigned to {} — disconnect and unbind that slot first.",
                    assigned_label
                ),
            )
        } else if s.busy_in_other_client || s.availability == SessionAvailability::Busy {
            (
                false,
                "Active in another client process — refusing overlapping connection.".to_string(),
            )
        } else if s.availability == SessionAvailability::Unavailable {
            (
                false,
                "Session is no longer available in native runtime.".to_string(),
            )
        } else {
            (true, String::new())
        };

        SessionPickerRowModel {
            session_id: SharedString::from(s.id.as_str()),
            short_id: SharedString::from(short_id(&s.id)),
            title: SharedString::from(title),
            last_used: SharedString::from(s.updated_at.as_deref().unwrap_or("Unknown")),
            availability_label: SharedString::from(s.availability.as_label()),
            availability_tone: SharedString::from(s.availability.tone()),
            assigned_slot_label: SharedString::from(assigned_label),
            assigned_to_other,
            is_favorite: fav_ids.contains(s.id.as_str()),
            is_selectable,
            blocked_reason: SharedString::from(blocked_reason),
        }
    };

    // Favorites tab preserves unavailable favorites cleanly so user can see/unstar them!
    let mut fav_rows = Vec::new();
    for fav in snap.favorites.iter().filter(|f| f.provider == prov_str) {
        if let Some(found) = discovered.iter().find(|s| s.id == fav.session_id) {
            fav_rows.push(make_row_from_summary(found));
        } else {
            let assigned = snap.assigned_slot_for(provider, &fav.session_id);
            let assigned_to_other = assigned.is_some_and(|owner| owner != picker.slot_id);
            let assigned_label = assigned.map(|o| o.badge_label()).unwrap_or_default();
            let lbl = snap
                .session_labels
                .get(&(prov_str.to_string(), fav.session_id.clone()));
            let title = if fav.title.trim().is_empty() {
                match lbl {
                    Some(l) => format_session_title_with_label(None, &fav.session_id, Some(l)),
                    None => format!("Unavailable ({})", short_id(&fav.session_id)),
                }
            } else {
                format_session_title_with_label(Some(fav.title.as_str()), &fav.session_id, lbl)
            };
            fav_rows.push(SessionPickerRowModel {
                session_id: SharedString::from(fav.session_id.as_str()),
                short_id: SharedString::from(short_id(&fav.session_id)),
                title: SharedString::from(title),
                last_used: SharedString::from(if fav.last_updated_at.is_empty() {
                    "Unknown"
                } else {
                    fav.last_updated_at.as_str()
                }),
                availability_label: SharedString::from("Unavailable"),
                availability_tone: SharedString::from("red"),
                assigned_slot_label: SharedString::from(assigned_label),
                assigned_to_other,
                is_favorite: true,
                is_selectable: false,
                blocked_reason: SharedString::from(
                    "Favorite session was not found in native enumeration; remove star or click Refresh.",
                ),
            });
        }
    }

    let all_rows: Vec<SessionPickerRowModel> =
        discovered.iter().map(make_row_from_summary).collect();
    let recent_count = all_rows.len().min(20) as i32;
    let favorites_count = fav_rows.len() as i32;
    let all_count = all_rows.len() as i32;

    let base_rows: Vec<SessionPickerRowModel> = match picker.tab {
        0 => fav_rows,
        1 => all_rows.into_iter().take(20).collect(),
        _ => all_rows,
    };

    let q = picker.search_query.trim().to_ascii_lowercase();
    let filtered: Vec<SessionPickerRowModel> = if q.is_empty() {
        base_rows
    } else {
        base_rows
            .into_iter()
            .filter(|r| {
                r.title.as_str().to_ascii_lowercase().contains(&q)
                    || r.session_id.as_str().to_ascii_lowercase().contains(&q)
                    || r.assigned_slot_label.as_str().to_ascii_lowercase().contains(&q)
            })
            .collect()
    };

    let mut can_confirm = false;
    let mut selection_hint = String::new();
    if !picker.selected_session_id.is_empty() {
        if let Some(sel) = filtered
            .iter()
            .find(|r| r.session_id.as_str() == picker.selected_session_id)
        {
            if sel.is_selectable {
                can_confirm = true;
            } else {
                selection_hint = sel.blocked_reason.to_string();
            }
        }
    }

    (
        filtered,
        favorites_count,
        recent_count,
        all_count,
        can_confirm,
        selection_hint,
    )
}

static INTERACTION_TASK_DETACHED: AtomicBool = AtomicBool::new(false);

const VIEW_ALL_PROJECT_STEPS_ID: &str = "__ALL_PROJECT_STEPS__";

#[derive(Debug, Clone, Default)]
struct WorkflowTreeUiState {
    /// Whether the user explicitly chose "Xem tất cả nhóm bước trong dự án" in the Workflows dropdown.
    /// Defaults to `false` so 3-step and 4-step groups are NEVER conflated into 7 unless viewing all groups!
    view_all_project_steps: bool,
    /// `task_id` of the Original Step currently expanded on the Horizontal Tree canvas.
    expanded_step_task_id: String,
    /// `turn_id` (`att:...` / `op:...` / `reassess:...`) if a specific Activity Turn card is selected; empty when inspecting the Original Step itself.
    selected_turn_id: String,
    /// Whether the user explicitly clicked empty canvas (`select-node(-1)`) to dismiss Inspector selection.
    explicitly_deselected: bool,
    /// Remember last active_task_id so initial task switch auto-expands the blocked/active step once without overriding user reading position later.
    last_context_key: String,
    /// Latest rendered node `(id, task_id, state_kind, y)` table for click resolution without mutating orchestration on read-only inspection.
    rendered_nodes_meta: Vec<(String, String, String, f32)>,
    /// `task_id` of the first attention/reverify step in the current group for `-2` warning banner jump.
    attention_task_id: String,
    /// Mục 3: Preserves explicit step/turn deep-link (`Mở bước`, `Mở lượt Flowcard`, or notification tap)
    /// across workflow group switches even when another step in the target group has an active warning.
    pending_deep_link_step: bool,
}

static WORKFLOW_TREE_UI_STATE: std::sync::OnceLock<Mutex<WorkflowTreeUiState>> =
    std::sync::OnceLock::new();

fn workflow_tree_ui_state() -> &'static Mutex<WorkflowTreeUiState> {
    WORKFLOW_TREE_UI_STATE.get_or_init(|| Mutex::new(WorkflowTreeUiState::default()))
}

/// Clears aggregate "View All Project Groups" mode and focuses the requested workflow step/turn
/// so deep links (`bridge://flowcard/`, notification taps, and plan workflow links) always
/// resolve the full group even when the target step was completed & omitted from pending dropdowns.
fn focus_workflow_task_for_deep_link(tid: &str, turn_id: &str) {
    if let Ok(mut tree_st) = workflow_tree_ui_state().lock() {
        tree_st.view_all_project_steps = false;
        tree_st.expanded_step_task_id = tid.to_string();
        tree_st.selected_turn_id = turn_id.to_string();
        tree_st.explicitly_deselected = false;
        tree_st.pending_deep_link_step = true;
    }
}

/// Checks whether `pending_tasks` spans more than one distinct workflow group by resolving
/// the anchor group against unfiltered `&project_tasks` (avoiding false positives on partial legacy plans).
fn has_multiple_pending_groups(
    snap: &RuntimeSnapshot,
    project_tasks: &[&orchestration::OrchestratedTask],
    pending_tasks: &[&orchestration::OrchestratedTask],
    active_task: Option<&orchestration::OrchestratedTask>,
    vi: bool,
) -> bool {
    let Some(anchor) = active_task
        .filter(|at| pending_tasks.iter().any(|p| p.task_id == at.task_id))
        .or_else(|| pending_tasks.first().copied())
    else {
        return false;
    };
    let grp = mobile_sync::dto::project_shared_workflow_group(
        snap,
        project_tasks,
        Some(anchor),
        false,
        vi,
    );
    let pending_in_anchor_group = grp
        .steps
        .iter()
        .filter(|s| pending_tasks.iter().any(|p| p.task_id == s.task_id))
        .count();
    pending_tasks.len() > pending_in_anchor_group && pending_in_anchor_group > 0
}

fn extract_fix_proposal_for_turn(step_needs_attention: bool, is_current_diagnostic_turn: bool, text: &str) -> String {
    if !step_needs_attention || !is_current_diagnostic_turn {
        return String::new();
    }
    mobile_sync::dto::extract_concrete_fix_proposal(text).unwrap_or_default()
}

fn apply_warning_banner_jump_in_tree_state(
    tree_st: &mut WorkflowTreeUiState,
    zoom_percent: i32,
) -> Option<(String, f32)> {
    if tree_st.attention_task_id.is_empty() {
        return None;
    }
    let target_tid = tree_st.attention_task_id.clone();
    tree_st.expanded_step_task_id = target_tid.clone();
    tree_st.selected_turn_id.clear();
    tree_st.explicitly_deselected = false;
    let jump_pan_y = if let Some((_, _, _, y)) = tree_st
        .rendered_nodes_meta
        .iter()
        .find(|(nid, _, _, _)| *nid == format!("step:{}", target_tid))
    {
        let zoom = (zoom_percent.max(70) as f32) / 100.0;
        let scaled_y = (*y) * zoom;
        if scaled_y > 140.0 {
            -(scaled_y - 84.0)
        } else {
            0.0
        }
    } else {
        0.0
    };
    Some((target_tid, jump_pan_y))
}

fn compute_tree_pan_y_for_step_or_turn(
    tree_st: &WorkflowTreeUiState,
    task_id: &str,
    turn_id: &str,
    zoom_percent: i32,
) -> f32 {
    let hit_y = if !turn_id.is_empty() {
        tree_st
            .rendered_nodes_meta
            .iter()
            .find(|(nid, _, _, _)| nid == turn_id)
            .map(|(_, _, _, y)| *y)
    } else {
        None
    }
    .or_else(|| {
        let step_nid = format!("step:{}", task_id);
        tree_st
            .rendered_nodes_meta
            .iter()
            .find(|(nid, _, _, _)| *nid == step_nid)
            .map(|(_, _, _, y)| *y)
    });
    if let Some(y) = hit_y {
        let zoom = (zoom_percent.max(70) as f32) / 100.0;
        let scaled_y = y * zoom;
        if scaled_y > 140.0 {
            -(scaled_y - 84.0)
        } else {
            0.0
        }
    } else {
        0.0
    }
}

/// Ensures the Codex chat window includes the message carrying `plan_uid` (expanding beyond 40 messages if needed),
/// or returns a clear localized error notice when the plan card is no longer present in the current session history.
fn prepare_plan_focus_in_codex_slot(
    snap: &RuntimeSnapshot,
    plan_uid: &str,
    vi: bool,
) -> Result<usize, String> {
    let target = plan_uid.trim();
    if target.is_empty() {
        return Err(String::new());
    }
    let codex_view = snap.slot(SlotId::Codex);
    let total = codex_view.messages.len();
    let hit_idx = codex_view.messages.iter().enumerate().rev().find_map(|(idx, m)| {
        if !m.streaming && m.sender_kind == "agent" {
            if let Some(p) = extract_plan_from_markdown(&m.body, "").1 {
                if p.plan_uid == target {
                    return Some(idx);
                }
            }
        }
        None
    });
    let Some(idx) = hit_idx else {
        return Err(if vi {
            "Không tìm thấy thẻ kế hoạch vừa thông báo trong lịch sử phiên hiện tại.".to_string()
        } else {
            "Could not find the notified plan card in the current session history.".to_string()
        });
    };
    let needed = (total - idx + 4).max(CHAT_INITIAL_VISIBLE_WINDOW);
    let codex_sid = slot_bound_session_key(codex_view);
    if let Ok(mut track) = interaction_scroll_track().lock() {
        track.prepare_window_for_session(SlotId::Codex, codex_sid, needed);
    }
    Ok(needed)
}

fn is_interaction_task_detached() -> bool {
    INTERACTION_TASK_DETACHED.load(Ordering::Relaxed)
}

fn set_interaction_task_detached(detached: bool) {
    INTERACTION_TASK_DETACHED.store(detached, Ordering::Relaxed);
}

fn project_matches(record_project: &str, selected_project: &str) -> bool {
    selected_project.is_empty() || record_project.eq_ignore_ascii_case(selected_project)
}

fn localize_handover_blocker(raw: &str, vi: bool) -> String {
    let trimmed = raw.trim();
    if !vi || trimmed.is_empty() {
        return trimmed.to_string();
    }
    if trimmed.contains("Waiting for Approval")
        || trimmed.contains("ApprovalRequired")
        || trimmed.contains("No active scoped approval")
        || trimmed.contains("Request approval")
    {
        return "Cổng HG-07 (Quản trị): Cần bạn phê duyệt quyền ghi không gian làm việc trước khi thực thi bước chỉnh sửa mã.".to_string();
    }
    if trimmed.contains("Governance Denied") || trimmed.contains("approval scope/conditions violated") {
        return format!(
            "Cổng HG-07 (Từ chối quyền): Phạm vi hoặc điều kiện cấp quyền bị vi phạm — {}",
            trimmed
        );
    }
    if trimmed.starts_with("HG-01:") {
        let rest = trimmed.trim_start_matches("HG-01:").trim();
        return format!("Cổng HG-01 (Thứ tự phụ thuộc): {}", rest);
    }
    if trimmed.starts_with("HG-02:") {
        let rest = trimmed.trim_start_matches("HG-02:").trim();
        return format!("Cổng HG-02 (Khóa ghi an toàn): {}", rest);
    }
    if trimmed.starts_with("HG-03:") {
        if trimmed.contains("RT-R31") {
            let rest = trimmed.trim_start_matches("HG-03:").trim();
            return format!(
                "Cổng HG-03 (Khóa thực thi tuần tự toàn cục): Đang có lượt AI trực tiếp đang chạy — vui lòng chờ lượt hiện tại kết thúc trước khi chạy bước quy trình ({}).",
                rest
            );
        }
        return "Cổng HG-03 (Thực thi tuần tự): Đang có bước điều phối khác đang chạy; các bước thực thi tuần tự từng bước một.".to_string();
    }
    if trimmed.starts_with("HG-04:") {
        let rest = trimmed.trim_start_matches("HG-04:").trim();
        return format!("Cổng HG-04 (Phân tách nhiệm vụ / Bối cảnh Slot): {}", rest);
    }
    if trimmed.starts_with("HG-05:") {
        let rest = trimmed.trim_start_matches("HG-05:").trim();
        return format!("Cổng HG-05 (Kết nối Slot & Trạng thái phiên): {}", rest);
    }
    if trimmed.starts_with("HG-06:") {
        let rest = trimmed.trim_start_matches("HG-06:").trim();
        return format!("Cổng HG-06 (Ngân sách & Chế độ chạy): {}", rest);
    }
    if trimmed.starts_with("Awaiting Product Authority User Acceptance") {
        return "Đang chờ Nghiệm thu Cuối của bạn (Codex đã duyệt kỹ thuật; cần bạn nghiệm thu để hoàn tất tác vụ).".to_string();
    }
    if trimmed.starts_with("Orchestration idle") {
        return "Điều phối đang ở trạng thái Nghỉ — nhấn Chạy Bước Tiếp hoặc Bắt đầu Quy trình để thực thi.".to_string();
    }
    if let Some(rest) = trimmed.strip_prefix("Completed ") {
        return format!("Đã hoàn tất bước {}.", rest.replace(" on ", " trên "));
    }
    if let Some(rest) = trimmed.strip_prefix("Dispatched ") {
        return format!("Đã giao bước {}.", rest.replace(" to ", " tới "));
    }
    if let Some(rest) = trimmed.strip_prefix("Approved Codex plan -> ") {
        return format!("Đã phê duyệt kế hoạch Codex -> {}", rest);
    }
    if let Some(rest) = trimmed.strip_prefix("Created planned workflow ") {
        return format!("Đã tạo quy trình theo kế hoạch {}", rest);
    }
    trimmed.to_string()
}

#[allow(dead_code)]
fn extract_preceding_revision_trigger(
    op_idx: usize,
    task_ops: &[&orchestration::RuntimeOperation],
    vi: bool,
) -> Option<(String, String)> {
    for idx in (0..op_idx).rev() {
        let prev = task_ops[idx];
        if !matches!(
            prev.kind,
            OperationKind::TechnicalReview | OperationKind::IndependentVerification
        ) || prev.state != OperationState::Completed
        {
            continue;
        }
        if let Some(raw_verdict) =
            orchestration::plan::response_requests_revision(&prev.evidence_summary)
        {
            let clean = orchestration::plan::extract_clean_verdict_reason(&raw_verdict);
            let source_label = if vi {
                format!("Bước {} · {}", idx + 1, prev.slot_id.display_name())
            } else {
                format!("Step {} · {}", idx + 1, prev.slot_id.display_name())
            };
            return Some((source_label, truncate_single_line_aux(&clean, 280)));
        }
    }
    None
}

pub(crate) fn extract_task_latest_revision_or_halt_reason(
    task: &orchestration::OrchestratedTask,
    task_ops: &[&orchestration::RuntimeOperation],
    vi: bool,
) -> Option<(String, String)> {
    for (idx, op) in task_ops.iter().enumerate().rev() {
        if matches!(
            op.kind,
            OperationKind::TechnicalReview | OperationKind::IndependentVerification
        ) && op.state == OperationState::Completed
        {
            if let Some(raw_verdict) =
                orchestration::plan::response_requests_revision(&op.evidence_summary)
            {
                let clean = orchestration::plan::extract_clean_verdict_reason(&raw_verdict);
                let source_label = if vi {
                    format!("Bước {} · {}", idx + 1, op.slot_id.display_name())
                } else {
                    format!("Step {} · {}", idx + 1, op.slot_id.display_name())
                };
                return Some((source_label, truncate_single_line_aux(&clean, 300)));
            }
        }
    }

    let raw_blk = task.blocker_reason.trim();
    if !raw_blk.is_empty() {
        let inner = if let (Some(lp), Some(rp)) = (raw_blk.find('('), raw_blk.rfind(')')) {
            if rp > lp + 1 {
                &raw_blk[lp + 1..rp]
            } else {
                raw_blk
            }
        } else {
            raw_blk
        };
        let cleaned = if let Some(colon_idx) = inner.find("requested revision:") {
            orchestration::plan::extract_clean_verdict_reason(
                &inner[colon_idx + "requested revision:".len()..],
            )
        } else {
            orchestration::plan::extract_clean_verdict_reason(inner)
        };
        if !cleaned.is_empty() {
            let src = if vi {
                "Bước kiểm chứng/duyệt trước".to_string()
            } else {
                "Prior review/verification".to_string()
            };
            return Some((src, truncate_single_line_aux(&cleaned, 300)));
        }
    }
    None
}

#[allow(dead_code)]
fn derive_localized_step_objective(
    op_idx: usize,
    op: &orchestration::RuntimeOperation,
    task: &orchestration::OrchestratedTask,
    task_ops: &[&orchestration::RuntimeOperation],
    vi: bool,
) -> String {
    if op.kind == OperationKind::ReviseImplementation {
        if let Some((src_lbl, clean_reason)) =
            extract_preceding_revision_trigger(op_idx, task_ops, vi)
        {
            return if vi {
                format!(
                    "Yêu cầu sửa từ {}: {}",
                    src_lbl, clean_reason
                )
            } else {
                format!(
                    "Revision requested by {}: {}",
                    src_lbl, clean_reason
                )
            };
        }
    }
    let stored = op.step_objective.trim();
    if !stored.is_empty() && vi {
        return stored.to_string();
    }
    let targets = if task.target_paths.is_empty() {
        if vi {
            "phạm vi được phê duyệt".to_string()
        } else {
            "approved scope".to_string()
        }
    } else {
        task.target_paths.join(", ")
    };
    if !stored.is_empty() && !vi {
        // If `stored` was created under an English custom `steps_summary`, return it as-is when ASCII;
        // otherwise provide a clean concise English summary.
        if stored.is_ascii() {
            return stored.to_string();
        }
    }
    match op.kind {
        OperationKind::FrameTaskPrompt => {
            if vi {
                format!(
                    "Phân tích yêu cầu '{}' và đóng khung phạm vi thực thi an toàn trên {}.",
                    task.title, targets
                )
            } else {
                format!(
                    "Frame objective '{}' and define bounded execution scope on {}.",
                    task.title, targets
                )
            }
        }
        OperationKind::SurveyOrResearch => {
            if vi {
                format!(
                    "Khảo sát chỉ đọc (Read-only) hiện trạng mã nguồn liên quan tới {} trước khi chỉnh sửa.",
                    targets
                )
            } else {
                format!(
                    "Perform read-only codebase survey around {} before implementation.",
                    targets
                )
            }
        }
        OperationKind::ImplementChange => {
            if vi {
                format!(
                    "Thực thi chỉnh sửa mã nguồn trong phạm vi được cấp quyền ({}) để hoàn thành mục tiêu tác vụ.",
                    targets
                )
            } else {
                format!(
                    "Implement scoped source changes on ({}) to satisfy the approved task objective.",
                    targets
                )
            }
        }
        OperationKind::ReviseImplementation => {
            if vi {
                format!(
                    "Sửa đổi có trọng tâm trên ({}) để khắc phục các điểm chưa đạt từ bước kiểm chứng/duyệt trước.",
                    targets
                )
            } else {
                format!(
                    "Apply targeted revisions on ({}) addressing prior verification or review findings.",
                    targets
                )
            }
        }
        OperationKind::IndependentVerification => {
            if vi {
                format!(
                    "Kiểm chứng độc lập theo chế độ Mù trước (Blind-First) trên ({}) đối chiếu trực tiếp tệp trên đĩa với mục tiêu.",
                    targets
                )
            } else {
                format!(
                    "Run Blind-First independent verification on ({}) against objective and observed disk diffs.",
                    targets
                )
            }
        }
        OperationKind::TechnicalReview => {
            if vi {
                format!(
                    "Codex thẩm định kỹ thuật cuối cùng kết quả thực thi và bằng chứng kiểm chứng trên ({}).",
                    targets
                )
            } else {
                format!(
                    "Perform final Codex technical review of implementation and independent verification on ({}).",
                    targets
                )
            }
        }
    }
}

#[allow(dead_code)]
fn localize_routing_rationale(op: &orchestration::RuntimeOperation, vi: bool) -> String {
    let raw = op.routing_rationale.trim();
    if raw.is_empty() || !vi {
        return raw.to_string();
    }
    let model = if op.target_model.is_empty() {
        "tiêu chuẩn"
    } else {
        op.target_model.as_str()
    };
    let eff = format_effort_display_localized(&op.target_effort, true);
    if raw.starts_with("Codex DA2 Final Technical Review")
        || raw.starts_with("Codex Chief Supervisor")
        || op.slot_id == SlotId::Codex
    {
        return format!(
            "Codex Giám sát trưởng duyệt kỹ thuật cuối ({}): giữ nguyên cấu hình phiên Codex gốc.",
            op.complexity_level
        );
    }
    if raw.starts_with("Separation of Duties") {
        return format!(
            "Tách biệt nhiệm vụ ({}): {} kiểm chứng độc lập không trùng Slot thực thi (model: {}, suy luận: {}).",
            op.complexity_level,
            op.slot_id.display_name(),
            model,
            eff
        );
    }
    if raw.starts_with("Cause-driven escalation") {
        return format!(
            "Nâng bậc suy luận có nguyên nhân ({}): tăng mức suy luận lên {} trên {} sau lỗi lặp lại.",
            op.complexity_level,
            eff,
            op.slot_id.display_name()
        );
    }
    if raw.starts_with("Cause-driven revision") {
        return format!(
            "Sửa đổi có nguyên nhân lần 1 ({}): giữ mức suy luận {} kèm bằng chứng lỗi cụ thể cho {}.",
            op.complexity_level,
            eff,
            op.slot_id.display_name()
        );
    }
    if raw.starts_with("Re-verification on") {
        return format!(
            "Kiểm chứng độc lập lại trên {} sau bước sửa đổi (model: {}, suy luận: {}).",
            op.slot_id.display_name(),
            model,
            eff
        );
    }
    if raw.starts_with("Minimum Sufficient Effort") {
        let role_lbl = localized_role_label(op.role, true);
        return format!(
            "Mức suy luận tối thiểu đủ dùng ({}): giao {} thực thi với vai trò {} (model: {}, suy luận: {}).",
            op.complexity_level,
            op.slot_id.display_name(),
            role_lbl,
            model,
            eff
        );
    }
    raw.to_string()
}

#[allow(dead_code)]
fn localize_operation_outcome_display(
    op_idx: usize,
    op: &orchestration::RuntimeOperation,
    task_ops: &[&orchestration::RuntimeOperation],
    vi: bool,
) -> (bool, String) {
    if !op.blocker_reason.trim().is_empty() {
        return (true, localize_handover_blocker(&op.blocker_reason, vi));
    }
    let ev = op.evidence_summary.trim();
    if !ev.is_empty() {
        // Clean up any legacy pre-Stage-3 raw debug strings like:
        // `OP-9085DE0E ended with Completed. [head_changed=false | changed_targets=0 | new_dirty_entries=0]`
        if ev.contains("ended with Completed.") && ev.contains("changed_targets=") {
            let zero_changed = ev.contains("changed_targets=0");
            let clean = if zero_changed {
                if vi {
                    "Agent đã kết thúc lượt nhưng chưa ghi thay đổi nào lên tệp mục tiêu (0 tệp mục tiêu thay đổi trên đĩa).".to_string()
                } else {
                    "Agent finished turn without modifying any target file on disk (0 target files changed).".to_string()
                }
            } else if vi {
                "Bước thực thi đã hoàn tất và ghi nhận tệp mục tiêu thay đổi trên đĩa.".to_string()
            } else {
                "Step completed with target file modifications recorded on disk.".to_string()
            };
            return (true, clean);
        }
        return (true, ev.to_string());
    }
    if op.kind == OperationKind::ReviseImplementation {
        if let Some((src_lbl, clean_reason)) =
            extract_preceding_revision_trigger(op_idx, task_ops, vi)
        {
            return (
                false,
                if vi {
                    format!(
                        "Đang chờ thực thi sửa đổi theo yêu cầu từ {}: {}",
                        src_lbl, clean_reason
                    )
                } else {
                    format!(
                        "Waiting in queue to address revision requested by {}: {}",
                        src_lbl, clean_reason
                    )
                },
            );
        }
    }
    (
        false,
        if vi {
            "Chưa có kết quả — bước này đang chờ tới lượt thực thi.".to_string()
        } else {
            "No outcome yet — this step is waiting in queue.".to_string()
        },
    )
}

fn sync_runtime_projection(
    ui: &MainWindow,
    snap: &RuntimeSnapshot,
    picker_state: &Arc<Mutex<PickerUiState>>,
    md_cache: &Arc<Mutex<MarkdownRenderCache>>,
    db_path_str: &str,
) {
    let vi = is_vi(snap);
    let active_page = ui.get_active_page();
    let any_streaming = SlotId::ALL
        .iter()
        .any(|&s| snap.slot(s).operation_state == SlotOperationState::Sending);
    ui.global::<I18n>().set_vi(vi);
    if !any_streaming || active_page == 4 {
        ui.set_settings_categories(map_settings_categories(vi));
    }

    let codex_slot = snap.slot(SlotId::Codex);
    let agy_connected_count = snap.connected_agy_slots();
    let codex_connected = codex_slot.connection_state == SlotConnectionState::Connected;
    let total_connected_slots = (if codex_connected { 1 } else { 0 }) + agy_connected_count;
    let agy_avail = snap
        .agy_env
        .availability
        .as_ref()
        .is_some_and(|a| a.available);

    let total_pending_approvals = snap
        .governance
        .approvals
        .iter()
        .filter(|a| a.status == ApprovalStatus::Pending)
        .count() as i32;

    ui.set_connected_slots_count(total_connected_slots as i32);
    ui.set_total_pending_approvals(total_pending_approvals);
    ui.set_recovery_summary(SharedString::from(localized_recovery_label(snap, vi)));
    ui.set_runtime_detecting(snap.detecting);
    ui.set_quota_refreshing(snap.quota_refreshing);
    ui.set_sqlite_db_path(SharedString::from(db_path_str));

    // Codex provider diagnostics
    let (codex_status_label, codex_tone) = (
        localized_connection_state(codex_slot.connection_state, vi),
        codex_slot.connection_state.tone(),
    );
    ui.set_codex_status_label(SharedString::from(codex_status_label));
    ui.set_codex_tone(SharedString::from(codex_tone));
    ui.set_codex_exe_label(SharedString::from(
        snap.codex_env
            .availability
            .as_ref()
            .filter(|a| !a.executable.is_empty())
            .map(|a| a.executable.as_str())
            .unwrap_or(if snap.detecting {
                if vi { "Đang phát hiện..." } else { "Detecting..." }
            } else if vi {
                "Chưa phát hiện"
            } else {
                "Not detected"
            }),
    ));
    ui.set_codex_version_label(SharedString::from(
        snap.codex_env
            .availability
            .as_ref()
            .and_then(|a| a.version.as_deref())
            .unwrap_or(""),
    ));
    ui.set_codex_quota_summary(SharedString::from(format_provider_quota_detail_line(
        snap.codex_env.quota_snapshot.as_ref(),
        vi,
    )));
    ui.set_agy_quota_summary(SharedString::from(format_provider_quota_detail_line(
        snap.agy_env.quota_snapshot.as_ref(),
        vi,
    )));

    // Compact NavSidebar Dual-Arc `5h` + `Weekly` Quota Gauges (`Codex Pro` & `AGY Ultra`)
    let (c5_pct, c5_arc, c5_tone, c5_pill) = project_quota_window_cell(
        "Codex Pro",
        true,
        snap.codex_env
            .quota_snapshot
            .as_ref()
            .and_then(|q| q.primary.as_ref()),
        vi,
    );
    let (cw_pct, cw_arc, cw_tone, cw_pill) = project_quota_window_cell(
        "Codex Pro",
        false,
        snap.codex_env
            .quota_snapshot
            .as_ref()
            .and_then(|q| q.secondary.as_ref()),
        vi,
    );
    ui.set_codex_5h_pct(SharedString::from(c5_pct));
    ui.set_codex_5h_val(
        snap.codex_env
            .quota_snapshot
            .as_ref()
            .and_then(|q| q.primary.as_ref())
            .map(|w| w.remaining_percent.clamp(0, 100))
            .unwrap_or(-1),
    );
    ui.set_codex_5h_arc(SharedString::from(c5_arc));
    ui.set_codex_5h_tone(SharedString::from(c5_tone));
    ui.set_codex_5h_pill(SharedString::from(c5_pill));
    ui.set_codex_wk_pct(SharedString::from(cw_pct));
    ui.set_codex_wk_val(
        snap.codex_env
            .quota_snapshot
            .as_ref()
            .and_then(|q| q.secondary.as_ref())
            .map(|w| w.remaining_percent.clamp(0, 100))
            .unwrap_or(-1),
    );
    ui.set_codex_wk_arc(SharedString::from(cw_arc));
    ui.set_codex_wk_tone(SharedString::from(cw_tone));
    ui.set_codex_wk_pill(SharedString::from(cw_pill));

    let (a5_pct, a5_arc, a5_tone, a5_pill) = project_quota_window_cell(
        "AGY Ultra",
        true,
        snap.agy_env
            .quota_snapshot
            .as_ref()
            .and_then(|q| q.primary.as_ref()),
        vi,
    );
    let (aw_pct, aw_arc, aw_tone, aw_pill) = project_quota_window_cell(
        "AGY Ultra",
        false,
        snap.agy_env
            .quota_snapshot
            .as_ref()
            .and_then(|q| q.secondary.as_ref()),
        vi,
    );
    ui.set_agy_5h_pct(SharedString::from(a5_pct));
    ui.set_agy_5h_val(
        snap.agy_env
            .quota_snapshot
            .as_ref()
            .and_then(|q| q.primary.as_ref())
            .map(|w| w.remaining_percent.clamp(0, 100))
            .unwrap_or(-1),
    );
    ui.set_agy_5h_arc(SharedString::from(a5_arc));
    ui.set_agy_5h_tone(SharedString::from(a5_tone));
    ui.set_agy_5h_pill(SharedString::from(a5_pill));
    ui.set_agy_wk_pct(SharedString::from(aw_pct));
    ui.set_agy_wk_val(
        snap.agy_env
            .quota_snapshot
            .as_ref()
            .and_then(|q| q.secondary.as_ref())
            .map(|w| w.remaining_percent.clamp(0, 100))
            .unwrap_or(-1),
    );
    ui.set_agy_wk_arc(SharedString::from(aw_arc));
    ui.set_agy_wk_tone(SharedString::from(aw_tone));
    ui.set_agy_wk_pill(SharedString::from(aw_pill));

    // AGY provider diagnostics
    let (agy_status_label, agy_tone) = if !agy_avail && snap.agy_env.availability.is_some() {
        (if vi { "Không khả dụng".to_string() } else { "Unavailable".to_string() }, "red")
    } else if agy_connected_count > 0 {
        (
            if vi {
                format!("{} Đã kết nối", agy_connected_count)
            } else {
                format!("{} Connected", agy_connected_count)
            },
            "green",
        )
    } else if agy_avail {
        (if vi { "Sẵn sàng".to_string() } else { "Ready".to_string() }, "gray")
    } else {
        (if vi { "Ngắt kết nối".to_string() } else { "Disconnected".to_string() }, "gray")
    };
    ui.set_agy_status_label(SharedString::from(agy_status_label.as_str()));
    ui.set_agy_tone(SharedString::from(agy_tone));
    ui.set_agy_exe_label(SharedString::from(
        snap.agy_env
            .availability
            .as_ref()
            .filter(|a| !a.executable.is_empty())
            .map(|a| a.executable.as_str())
            .unwrap_or(if snap.detecting {
                if vi { "Đang phát hiện..." } else { "Detecting..." }
            } else if vi {
                "Chưa phát hiện"
            } else {
                "Not detected"
            }),
    ));
    ui.set_agy_version_label(SharedString::from(
        snap.agy_env
            .availability
            .as_ref()
            .and_then(|a| a.version.as_deref())
            .unwrap_or(""),
    ));

    // Budgets + 5 Agent Slots
    ui.set_shared_budgets(map_budgets(snap));
    let slot_models: Vec<AgentSlotModel> = SlotId::ALL
        .iter()
        .map(|sid| build_slot_model(snap.slot(*sid), snap))
        .collect();
    let sel_agent_idx =
        (ui.get_selected_agent_index().max(0) as usize).min(SlotId::ALL.len().saturating_sub(1));
    ui.set_selected_agent(slot_models[sel_agent_idx].clone());
    ui.set_agent_slots(ModelRc::new(VecModel::from(slot_models.clone())));

    // Stage 4B (`AUD-13`): Skip heavy `AgentsPage` dropdown, 15-row governance rule, and approval `VecModel`
    // rebuilds on every streaming `TextDelta` when `AgentsPage` (`active_page == 2`) is not currently visible!
    let sel_slot_id = SlotId::from_index(sel_agent_idx as i32);
    if !any_streaming || active_page == 2 {
        let (prov_opts, prov_idx) = slot_provider_dropdown_options(sel_slot_id, snap);
        ui.set_agent_provider_options(ModelRc::new(VecModel::from(prov_opts)));
        ui.set_agent_selected_provider_index(prov_idx as i32);

        let (model_opts, model_idx) = slot_model_dropdown_options(sel_slot_id, snap);
        ui.set_agent_model_options(ModelRc::new(VecModel::from(model_opts)));
        ui.set_agent_selected_model_index(model_idx as i32);

        let (eff_opts, eff_idx) = slot_effort_dropdown_options(sel_slot_id, snap);
        ui.set_agent_effort_options(ModelRc::new(VecModel::from(eff_opts)));
        ui.set_agent_selected_effort_index(eff_idx as i32);

        let (role_opts, role_idx) = slot_role_dropdown_options(sel_slot_id, snap);
        ui.set_agent_role_options(ModelRc::new(VecModel::from(role_opts)));
        ui.set_agent_selected_role_index(role_idx as i32);

        // Phase 4 Governance Engine projection for selected Agent Slot
        let sel_role = snap.slot(sel_slot_id).assigned_role;
        let sel_auth = AuthorityTier::default_for_slot(sel_slot_id);
        ui.set_gov_slot_assigned_role_label(SharedString::from(localized_role_label(sel_role, vi)));
        ui.set_gov_slot_authority_label(SharedString::from(localized_authority_label(sel_auth, vi)));

        // Active / Uncertain / Suspended workspace ownership projection for selected slot
        let active_own = snap.governance.ownerships.iter().find(|o| {
            o.holder_slot == sel_slot_id.id_str()
                && matches!(
                    o.state,
                    OwnershipState::Active
                        | OwnershipState::Suspended
                        | OwnershipState::UncertainReconciliationRequired
                )
        });
        match active_own {
            Some(own) => {
                let mode_lbl = match (own.mode, vi) {
                    (OwnershipMode::ExclusiveWriter, true) => "Khóa ghi độc quyền",
                    (OwnershipMode::ExclusiveWriter, false) => "ExclusiveWriter",
                    (OwnershipMode::ReadOnly, true) => "Chỉ đọc",
                    (OwnershipMode::ReadOnly, false) => "ReadOnly",
                };
                let tone = match own.state {
                    OwnershipState::Active => "blue",
                    OwnershipState::Suspended | OwnershipState::UncertainReconciliationRequired => {
                        "amber"
                    }
                    OwnershipState::Released => "gray",
                };
                let needs_reconcile = matches!(
                    own.state,
                    OwnershipState::Suspended | OwnershipState::UncertainReconciliationRequired
                );
                ui.set_gov_slot_ownership_label(SharedString::from(format!(
                    "{} · {}",
                    mode_lbl,
                    own.state.label()
                )));
                ui.set_gov_slot_ownership_tone(SharedString::from(tone));
                ui.set_gov_slot_needs_ownership_reconcile(needs_reconcile);
            }
            None => {
                ui.set_gov_slot_ownership_label(SharedString::from(if vi {
                    "Rảnh (Không có khóa ghi đang giữ)"
                } else {
                    "Idle (No active write lock)"
                }));
                ui.set_gov_slot_ownership_tone(SharedString::from("gray"));
                ui.set_gov_slot_needs_ownership_reconcile(false);
            }
        }

        // Resolve applicable rules in strict L1 -> L5 precedence order for selected slot
        let temp_engine = GovernanceEngine::new(
            snap.governance.rules.clone(),
            snap.governance.approvals.clone(),
            snap.governance.ownerships.clone(),
            vec![],
            vec![],
        );
        let resolved_rules = temp_engine.resolve_rules_for(sel_slot_id, sel_role, None, None);
        let rule_models: Vec<GovernanceRuleModel> = resolved_rules
            .into_iter()
            .map(|r| {
                let tone = match r.effect {
                    RuleEffect::Deny => "red",
                    RuleEffect::RequireApproval => "amber",
                    RuleEffect::AllowWithinScope => "green",
                    RuleEffect::Advisory => "blue",
                };
                GovernanceRuleModel {
                    rule_id: SharedString::from(r.rule_id),
                    version: SharedString::from(r.version),
                    layer_label: SharedString::from(r.layer.label()),
                    effect_label: SharedString::from(r.effect.label()),
                    effect_tone: SharedString::from(tone),
                    source_decisions: SharedString::from(r.source_decisions),
                    summary: SharedString::from(r.summary),
                }
            })
            .collect();
        ui.set_gov_applicable_rules(ModelRc::new(VecModel::from(rule_models)));

        // Project persisted approval requests (prioritize selected slot, then recent)
        let approval_models: Vec<GovernanceApprovalModel> = snap
            .governance
            .approvals
            .iter()
            .take(15)
            .map(|ap| {
                let can_decide = ap.status == ApprovalStatus::Pending;
                let can_revoke = ap.is_active_grant() || ap.status == ApprovalStatus::Pending;
                GovernanceApprovalModel {
                    approval_id: SharedString::from(ap.approval_id.as_str()),
                    action_kind: SharedString::from(ap.action_kind.as_str()),
                    target_slot: SharedString::from(ap.target_slot_id.as_str()),
                    scope_label: SharedString::from(ap.scope.label()),
                    status_label: SharedString::from(ap.status.label()),
                    status_tone: SharedString::from(ap.status.tone()),
                    granted_by: SharedString::from(ap.granted_by.as_str()),
                    reason: SharedString::from(ap.requested_reason.as_str()),
                    conditions_summary: SharedString::from(ap.conditions_summary()),
                    can_decide,
                    can_revoke,
                }
            })
            .collect();
        ui.set_gov_approvals(ModelRc::new(VecModel::from(approval_models)));
    }

    // Interaction projection: Unified 5-Agent Group Chat (`id: "group"`, index 0) + 6 Agent Slots (`01..05` + `06 Agent 6`)
    let interaction_slot_opts = build_interaction_slot_options(snap, vi);
    ui.set_interaction_slot_options(ModelRc::new(VecModel::from(interaction_slot_opts)));

    let is_group_chat = ui.get_interaction_is_group_chat();
    let target_slot_id = if is_group_chat {
        SlotId::Codex
    } else {
        SlotId::from_index(ui.get_interaction_target_index())
    };

    let mut conv_channels = Vec::with_capacity(SlotId::ALL.len() + 1);
    let codex_conn = snap.slot(SlotId::Codex).connection_state;
    conv_channels.push(ConversationChannelModel {
        id: SharedString::from("group"),
        index_badge: SharedString::from("ALL"),
        title: SharedString::from(if vi { "Kênh Chung (Nhóm 6)" } else { "Group Chat (6)" }),
        subtitle: SharedString::from(localized_connection_state(codex_conn, vi)),
        provider_label: SharedString::from("Codex Hub"),
        connection_tone: SharedString::from(codex_conn.tone()),
        unread_count: 0,
        has_draft: false,
        is_active: is_group_chat,
        is_agent6: false,
    });
    let connected_slots = SlotId::ALL
        .iter()
        .filter(|&&s| snap.slot(s).connection_state == SlotConnectionState::Connected)
        .count();
    ui.set_header_slot_summary_label(SharedString::from(format!(
        "{}/{} Slot",
        connected_slots,
        SlotId::ALL.len()
    )));
    for (idx, &sid) in SlotId::ALL.iter().enumerate() {
        let sview = snap.slot(sid);
        conv_channels.push(ConversationChannelModel {
            id: SharedString::from(sid.id_str()),
            index_badge: SharedString::from(format!("{:02}", idx + 1)),
            title: SharedString::from(sid.display_name()),
            subtitle: SharedString::from(localized_connection_state(sview.connection_state, vi)),
            provider_label: SharedString::from(sview.provider.display_name()),
            connection_tone: SharedString::from(sview.connection_state.tone()),
            unread_count: 0,
            has_draft: false,
            is_active: !is_group_chat && target_slot_id == sid,
            is_agent6: sid == SlotId::Agent6,
        });
    }
    ui.set_conversation_channels(ModelRc::new(VecModel::from(conv_channels)));
    let dropdown_idx = if is_group_chat {
        0
    } else {
        target_slot_id.as_index() as i32 + 1
    };
    let is_codex_recipient = is_group_chat || target_slot_id == SlotId::Codex;
    ui.set_interaction_slot_dropdown_index(dropdown_idx);
    ui.set_interaction_is_codex_recipient(is_codex_recipient);

    let target_view = snap.slot(target_slot_id);
    let target_model = &slot_models[target_slot_id.as_index()];
    let bound_or_active_sid = slot_bound_session_key(target_view);
    ui.set_interaction_target_name(SharedString::from(target_slot_id.display_name()));
    if is_group_chat {
        ui.set_interaction_target_label(SharedString::from(if vi {
            format!(
                "Kênh Chung (Nhóm 6 Agent · Codex: {})",
                localized_connection_state(target_view.connection_state, true)
            )
        } else {
            format!(
                "Group Chat (All 6 Agents · Codex: {})",
                localized_connection_state(target_view.connection_state, false)
            )
        }));
        ui.set_interaction_target_icon(SharedString::from("agents"));
    } else {
        ui.set_interaction_target_label(SharedString::from(format!(
            "{} ({} · {})",
            target_slot_id.display_name(),
            target_slot_id.slot_number(),
            localized_connection_state(target_view.connection_state, vi)
        )));
        ui.set_interaction_target_icon(SharedString::from(target_slot_id.id_str()));
    }
    ui.set_interaction_status_badge(SharedString::from(format!(
        "{}: {}",
        target_slot_id.display_name(),
        localized_connection_state(target_view.connection_state, vi)
    )));
    ui.set_interaction_status_tone(SharedString::from(target_view.connection_state.tone()));
    ui.set_interaction_target_connected(
        target_view.connection_state == SlotConnectionState::Connected,
    );
    let target_sending = matches!(
        target_view.operation_state,
        SlotOperationState::Sending | SlotOperationState::Cancelling
    );
    let target_cancelling = target_view.operation_state == SlotOperationState::Cancelling;
    let target_connecting = matches!(
        target_view.connection_state,
        SlotConnectionState::Connecting | SlotConnectionState::Reconnecting
    );
    let any_other_slot_sending = SlotId::ALL
        .iter()
        .any(|&sid| sid != target_slot_id && snap.slot(sid).operation_state.blocks_mutation());
    let global_turn_locked =
        !target_sending && (snap.has_any_orchestration_busy() || any_other_slot_sending);
    ui.set_interaction_target_sending(target_sending);
    ui.set_interaction_target_cancelling(target_cancelling);
    ui.set_interaction_target_connecting(target_connecting);
    ui.set_interaction_global_turn_locked(global_turn_locked);
    ui.set_interaction_session_id(SharedString::from(bound_or_active_sid));
    ui.set_interaction_session_short(SharedString::from(if bound_or_active_sid.is_empty() {
        String::new()
    } else {
        short_id(bound_or_active_sid)
    }));
    ui.set_interaction_session_title(target_model.session_title.clone());
    ui.set_interaction_history_has_more(target_view.history_has_more);
    ui.set_interaction_history_notice(SharedString::from(target_view.history_notice.as_str()));
    ui.set_interaction_model_label(SharedString::from(format!(
        "{} · {}",
        target_model.model_label, target_model.effort_label
    )));
    ui.set_interaction_quota_warning(target_model.quota_badge.clone());
    ui.set_interaction_error_text(SharedString::from(target_view.error.as_deref().unwrap_or("")));

    let (_, sel_proj_for_plan) = selected_project_from_snap(snap);
    let extra_msg_hash = {
        let mut eh: u64 = if vi { 0x1111_2222 } else { 0x3333_4444 };
        if is_group_chat {
            eh ^= 0x7777_8888_9999_aaaa;
        }
        eh ^= (snap.translations.len() as u64).wrapping_mul(0x9e3779b97f4a7c15);
        eh ^= (snap.translating_keys.len() as u64).wrapping_mul(0x517cc1b727220a95);
        eh ^= (snap.hidden_translation_keys.len() as u64).wrapping_mul(0x94d049bb133111eb);
        eh ^= (snap.translation_errors.len() as u64).wrapping_mul(0xbf58476d1ce4e5b9);
        eh ^= (snap.approving_plan_uids.len() as u64).wrapping_mul(0xd6e8feb86659fd93);
        for k in &snap.translating_keys {
            for b in k.as_bytes() {
                eh = eh.wrapping_mul(131).wrapping_add(*b as u64);
            }
        }
        for k in &snap.hidden_translation_keys {
            for b in k.as_bytes() {
                eh = eh.wrapping_mul(257).wrapping_add(*b as u64);
            }
        }
        for k in &snap.approving_plan_uids {
            for b in k.as_bytes() {
                eh = eh.wrapping_mul(521).wrapping_add(*b as u64);
            }
        }
        eh
    };
    let on_interaction_page = ui.get_active_page() == 0;
    if on_interaction_page {
        let group_merged_storage: Vec<runtime::LiveMessage>;
        let (all_active_messages, scroll_session_key): (&[runtime::LiveMessage], String) =
            if is_group_chat {
                group_merged_storage = build_group_chat_messages(snap);
                (
                    group_merged_storage.as_slice(),
                    format!("group_all:{}", bound_or_active_sid),
                )
            } else {
                (
                    target_view.messages.as_slice(),
                    bound_or_active_sid.to_string(),
                )
            };
        let window_limit = interaction_scroll_track()
            .lock()
            .unwrap()
            .current_window_limit(target_slot_id, &scroll_session_key);
        let (active_messages, hidden_older_count) =
            slice_visible_chat_window(all_active_messages, window_limit);

        ui.set_interaction_history_has_more(
            hidden_older_count > 0 || (!is_group_chat && target_view.history_has_more),
        );
        if hidden_older_count > 0 {
            let notice = if vi {
                format!(
                    "Đang hiển thị {}/{} tin gần nhất — bấm 'Tải tin nhắn cũ hơn' để xem thêm {} tin trước đó.",
                    active_messages.len(),
                    all_active_messages.len(),
                    hidden_older_count
                )
            } else {
                format!(
                    "Showing latest {}/{} messages — click 'Load Older Messages' for {} earlier messages.",
                    active_messages.len(),
                    all_active_messages.len(),
                    hidden_older_count
                )
            };
            ui.set_interaction_history_notice(SharedString::from(notice));
        } else {
            ui.set_interaction_history_notice(SharedString::from(target_view.history_notice.as_str()));
        }

        let scroll_sync = interaction_scroll_track().lock().unwrap().observe(
            target_slot_id,
            &scroll_session_key,
            active_messages,
            snap.plan_task_links.len(),
            extra_msg_hash,
        );

        if scroll_sync.conversation_changed {
            ui.set_interaction_scroll_conversation_gen(scroll_sync.conversation_gen);
        }

        if scroll_sync.messages_changed {
            let next_ids: Vec<u64> = active_messages.iter().map(|m| m.id).collect();
            let update_plan = CHAT_RENDERED_META.with(|meta_cell| {
                let (prev_gen, prev_eh, ref prev_ids) = *meta_cell.borrow();
                let has_model = CHAT_MESSAGES_MODEL.with(|mc| mc.borrow().is_some());
                if !has_model {
                    ChatModelUpdatePlan::FullRebuild
                } else {
                    plan_chat_model_update(
                        prev_gen,
                        scroll_sync.conversation_gen,
                        prev_eh,
                        extra_msg_hash,
                        prev_ids,
                        &next_ids,
                    )
                }
            });

            let build_one_msg_model =
                |m: &runtime::LiveMessage, cache: &mut MarkdownRenderCache| -> ChatMessageModel {
                    // Detect `bridge-plan` (or `json` with title + target_paths) on completed Codex assistant messages,
                    // cached per `(m.id, m.body.len(), workspace_path)` (`Stage 4B AUD-13`) so completed messages
                    // never re-parse or touch NTFS canonicalization on subsequent streaming token deltas!
                    let (prose_body, plan_opt) =
                        if !m.streaming && m.sender_kind == "agent" && m.slot_id == "codex" {
                            cache.get_or_extract_plan(
                                m.id,
                                &m.body,
                                &sel_proj_for_plan.workspace_path,
                            )
                        } else {
                            (m.body.clone(), None)
                        };

                    let blocks = if m.sender_kind == "you" {
                        ModelRc::new(VecModel::from(Vec::<MdBlockModel>::new()))
                    } else {
                        map_md_blocks(cache.get_or_parse(m.id, &prose_body, m.streaming))
                    };
                    let sent_time_lbl = mobile_sync::dto::format_chat_message_time(
                        m.created_at_ms,
                        &m.provenance,
                        &m.meta,
                        vi,
                    );
                    let fc_link = mobile_sync::dto::resolve_message_flowcard_link(m, snap, vi);
                    let report_sum = mobile_sync::dto::summarize_long_chat_report(
                        &m.sender_kind,
                        &m.author,
                        &m.meta,
                        &prose_body,
                        m.streaming,
                        vi,
                    );

                    // Layer 3 on-demand Vietnamese translation lookup (`message_translations` cache + live state)
                    // Shared key `msg:<slot_id>:<uid>` ensures translations & copy keys match 1:1 between Group Chat and individual Slot views!
                    let msg_key = shared_interaction_message_key(m, target_slot_id);
                    let can_translate =
                        !m.streaming && m.sender_kind != "you" && !prose_body.trim().is_empty();
                    let is_translating = snap.translating_keys.contains(&msg_key);
                    let show_translation = !snap.hidden_translation_keys.contains(&msg_key);
                    let src_hash = translation_source_hash(&prose_body);
                    let translated_vi = snap
                        .translations
                        .get(&msg_key)
                        .filter(|rec| rec.source_hash == src_hash && !rec.translated_vi.trim().is_empty())
                        .map(|rec| rec.translated_vi.clone())
                        .unwrap_or_default();
                    let translation_err = snap
                        .translation_errors
                        .get(&msg_key)
                        .cloned()
                        .unwrap_or_default();
                    let translated_blocks = if show_translation && !translated_vi.is_empty() {
                        let tr_cache_id = m.id.wrapping_add(5_000_000_000);
                        map_md_blocks(cache.get_or_parse(tr_cache_id, &translated_vi, false))
                    } else {
                        ModelRc::new(VecModel::from(Vec::<MdBlockModel>::new()))
                    };

                    if let Some(plan) = plan_opt {
                            let pipeline = if !plan.tasks.is_empty() {
                                let chain_labels: Vec<String> = plan
                                    .tasks
                                    .iter()
                                    .map(|st| {
                                        format!(
                                            "{} ({} -> {})",
                                            st.symbolic_id,
                                            st.executor_slot.display_name(),
                                            st.verifier_slot.display_name()
                                        )
                                    })
                                    .collect();
                                if vi {
                                    format!(
                                        "Chuỗi {} tác vụ tuần tự: {}  ->  Codex duyệt kỹ thuật",
                                        plan.tasks.len(),
                                        chain_labels.join("  ->  ")
                                    )
                                } else {
                                    format!(
                                        "{}-Task Sequential Chain: {}  ->  Codex Tech Review",
                                        plan.tasks.len(),
                                        chain_labels.join("  ->  ")
                                    )
                                }
                            } else if plan.include_survey {
                                if vi {
                                    format!(
                                        "1. Khảo sát ({})  ->  2. Thực thi ({})  ->  3. Kiểm chứng Độc lập ({})  ->  4. Duyệt Kỹ thuật (Codex)",
                                        plan.executor_slot.display_name(),
                                        plan.executor_slot.display_name(),
                                        plan.verifier_slot.display_name()
                                    )
                                } else {
                                    format!(
                                        "1. Survey ({})  ->  2. Implement ({})  ->  3. Independent Verify ({})  ->  4. Final Tech Review (Codex)",
                                        plan.executor_slot.display_name(),
                                        plan.executor_slot.display_name(),
                                        plan.verifier_slot.display_name()
                                    )
                                }
                            } else if vi {
                                format!(
                                    "1. Thực thi ({})  ->  2. Kiểm chứng Độc lập ({})  ->  3. Duyệt Kỹ thuật (Codex)",
                                    plan.executor_slot.display_name(),
                                    plan.verifier_slot.display_name()
                                )
                            } else {
                                format!(
                                    "1. Implement ({})  ->  2. Independent Verify ({})  ->  3. Final Tech Review (Codex)",
                                    plan.executor_slot.display_name(),
                                    plan.verifier_slot.display_name()
                                )
                            };
                            let steps_txt = plan
                                .steps_summary
                                .iter()
                                .enumerate()
                                .map(|(i, s)| format!("{}. {}", i + 1, s))
                                .collect::<Vec<_>>()
                                .join("\n");
                            let linked_tid = snap
                                .plan_task_links
                                .get(&plan.plan_uid)
                                .filter(|tid| snap.orchestration.tasks.iter().any(|t| &t.task_id == *tid))
                                .cloned()
                                .unwrap_or_default();
                            let cx_badge = if !plan.tasks.is_empty() {
                                if vi {
                                    format!(
                                        "{} Tác vụ · {} · {} · Suy luận: {}",
                                        plan.tasks.len(),
                                        plan.complexity,
                                        plan.risk_level,
                                        plan.executor_effort
                                    )
                                } else {
                                    format!(
                                        "{} Tasks · {} · {} · Effort: {}",
                                        plan.tasks.len(),
                                        plan.complexity,
                                        plan.risk_level,
                                        plan.executor_effort
                                    )
                                }
                            } else if vi {
                                format!(
                                    "{} · {} · Suy luận: {}",
                                    plan.complexity, plan.risk_level, plan.executor_effort
                                )
                            } else {
                                format!(
                                    "{} · {} · Effort: {}",
                                    plan.complexity, plan.risk_level, plan.executor_effort
                                )
                            };
                            let plan_rationale = if vi {
                                format!(
                                    "Định tuyến tối ưu (II.7): {} thực thi ({}, suy luận: {}) -> {} kiểm chứng độc lập (suy luận: {}) -> Codex duyệt kỹ thuật cuối.",
                                    plan.executor_slot.display_name(),
                                    plan.executor_model_tier,
                                    plan.executor_effort,
                                    plan.verifier_slot.display_name(),
                                    plan.verifier_effort
                                )
                            } else {
                                format!(
                                    "Adaptive Routing (II.7): {} executes ({}, effort: {}) -> {} verifies independently (effort: {}) -> Codex final tech review.",
                                    plan.executor_slot.display_name(),
                                    plan.executor_model_tier,
                                    plan.executor_effort,
                                    plan.verifier_slot.display_name(),
                                    plan.verifier_effort
                                )
                            };

                            let is_plan_approving = snap.approving_plan_uids.contains(&plan.plan_uid);
                            ChatMessageModel {
                                slot_id: SharedString::from(m.slot_id.as_str()),
                                sender_kind: SharedString::from(m.sender_kind.as_str()),
                                author: SharedString::from(m.author.as_str()),
                                model_badge: SharedString::from(m.model_badge.as_str()),
                                timestamp: SharedString::from(sent_time_lbl),
                                body: SharedString::from(prose_body),
                                status_text: SharedString::from(m.status_text.as_str()),
                                provenance: SharedString::from(m.provenance.as_str()),
                                streaming: m.streaming,
                                blocks,
                                has_plan: true,
                                plan_approving: is_plan_approving,
                                plan_uid: SharedString::from(plan.plan_uid),
                                plan_title: SharedString::from(plan.title),
                                plan_objective: SharedString::from(plan.objective),
                                plan_targets_label: SharedString::from(if plan.target_paths.is_empty() {
                                    if vi { "Chưa chỉ định".to_string() } else { "None specified".to_string() }
                                } else {
                                    plan.target_paths.join(", ")
                                }),
                                plan_pipeline_label: SharedString::from(pipeline),
                                plan_steps_text: SharedString::from(steps_txt),
                                plan_is_valid: plan.is_valid,
                                plan_warning: SharedString::from(plan.validation_warning),
                                plan_linked_task_id: SharedString::from(linked_tid),
                                plan_complexity_badge: SharedString::from(cx_badge),
                                plan_routing_rationale: SharedString::from(plan_rationale),
                                message_key: SharedString::from(msg_key),
                                can_translate,
                                is_translating,
                                show_translation,
                                translated_vi: SharedString::from(translated_vi),
                                translation_error: SharedString::from(translation_err),
                                translated_blocks,
                                flowcard_code: SharedString::from(fc_link.code),
                                flowcard_step_title: SharedString::from(fc_link.step_title),
                                flowcard_turn_label: SharedString::from(fc_link.turn_label),
                                flowcard_executed_at: SharedString::from(fc_link.executed_at),
                                flowcard_result_at: SharedString::from(fc_link.result_at),
                                flowcard_task_id: SharedString::from(fc_link.task_id),
                                flowcard_turn_id: SharedString::from(fc_link.turn_id),
                                flowcard_status_label: SharedString::from(fc_link.status_label),
                                flowcard_status_tone: SharedString::from(fc_link.status_tone),
                                flowcard_missing_note: SharedString::from(fc_link.missing_note),
                                is_long_report: report_sum.is_long_report,
                                report_headline: SharedString::from(report_sum.headline),
                                report_impact: SharedString::from(report_sum.impact),
                                report_action: SharedString::from(report_sum.action),
                                report_verdict_label: SharedString::from(report_sum.verdict_label),
                                report_verdict_tone: SharedString::from(report_sum.verdict_tone),
                            }
                        } else {
                            ChatMessageModel {
                                slot_id: SharedString::from(m.slot_id.as_str()),
                                sender_kind: SharedString::from(m.sender_kind.as_str()),
                                author: SharedString::from(m.author.as_str()),
                                model_badge: SharedString::from(m.model_badge.as_str()),
                                timestamp: SharedString::from(sent_time_lbl),
                                body: SharedString::from(prose_body),
                                status_text: SharedString::from(m.status_text.as_str()),
                                provenance: SharedString::from(m.provenance.as_str()),
                                streaming: m.streaming,
                                blocks,
                                has_plan: false,
                                plan_approving: false,
                                plan_uid: SharedString::new(),
                                plan_title: SharedString::new(),
                                plan_objective: SharedString::new(),
                                plan_targets_label: SharedString::new(),
                                plan_pipeline_label: SharedString::new(),
                                plan_steps_text: SharedString::new(),
                                plan_is_valid: false,
                                plan_warning: SharedString::new(),
                                plan_linked_task_id: SharedString::new(),
                                plan_complexity_badge: SharedString::new(),
                                plan_routing_rationale: SharedString::new(),
                                message_key: SharedString::from(msg_key),
                                can_translate,
                                is_translating,
                                show_translation,
                                translated_vi: SharedString::from(translated_vi),
                                translation_error: SharedString::from(translation_err),
                                translated_blocks,
                                flowcard_code: SharedString::from(fc_link.code),
                                flowcard_step_title: SharedString::from(fc_link.step_title),
                                flowcard_turn_label: SharedString::from(fc_link.turn_label),
                                flowcard_executed_at: SharedString::from(fc_link.executed_at),
                                flowcard_result_at: SharedString::from(fc_link.result_at),
                                flowcard_task_id: SharedString::from(fc_link.task_id),
                                flowcard_turn_id: SharedString::from(fc_link.turn_id),
                                flowcard_status_label: SharedString::from(fc_link.status_label),
                                flowcard_status_tone: SharedString::from(fc_link.status_tone),
                                flowcard_missing_note: SharedString::from(fc_link.missing_note),
                                is_long_report: report_sum.is_long_report,
                                report_headline: SharedString::from(report_sum.headline),
                                report_impact: SharedString::from(report_sum.impact),
                                report_action: SharedString::from(report_sum.action),
                                report_verdict_label: SharedString::from(report_sum.verdict_label),
                                report_verdict_tone: SharedString::from(report_sum.verdict_tone),
                            }
                        }
                };

            let mut cache = md_cache.lock().unwrap();
            match update_plan {
                ChatModelUpdatePlan::UpdateTailInPlace(tail_idx) => {
                    let tail_model = build_one_msg_model(&active_messages[tail_idx], &mut cache);
                    CHAT_MESSAGES_MODEL.with(|mc| {
                        if let Some(ref vec_model) = *mc.borrow() {
                            if tail_idx < vec_model.row_count() {
                                vec_model.set_row_data(tail_idx, tail_model);
                            }
                        }
                    });
                }
                ChatModelUpdatePlan::AppendTail(start_idx) => {
                    let appended: Vec<ChatMessageModel> = active_messages[start_idx..]
                        .iter()
                        .map(|m| build_one_msg_model(m, &mut cache))
                        .collect();
                    CHAT_MESSAGES_MODEL.with(|mc| {
                        if let Some(ref vec_model) = *mc.borrow() {
                            for item in appended {
                                vec_model.push(item);
                            }
                        }
                    });
                }
                ChatModelUpdatePlan::FullRebuild => {
                    let msg_models: Vec<ChatMessageModel> = active_messages
                        .iter()
                        .map(|m| build_one_msg_model(m, &mut cache))
                        .collect();
                    let new_vec_model = Rc::new(VecModel::from(msg_models));
                    ui.set_chat_messages(ModelRc::from(Rc::clone(&new_vec_model)));
                    CHAT_MESSAGES_MODEL.with(|mc| {
                        *mc.borrow_mut() = Some(new_vec_model);
                    });
                }
            }
            CHAT_RENDERED_META.with(|meta_cell| {
                *meta_cell.borrow_mut() = (scroll_sync.conversation_gen, extra_msg_hash, next_ids);
            });
        }

        if scroll_sync.prepended {
            ui.set_interaction_prepend_ready_seq(scroll_sync.prepend_ready_seq);
        }
        if scroll_sync.appended_or_streamed {
            ui.set_interaction_append_seq(scroll_sync.append_seq);
        }
    }
    ui.set_interaction_history_loading(target_view.history_loading);

    // Session Picker projection
    let picker_guard = picker_state.lock().unwrap().clone();
    ui.set_picker_open(picker_guard.open);
    if picker_guard.open {
        let p_slot = snap.slot(picker_guard.slot_id);
        let p_env = match p_slot.provider {
            ProviderKind::Codex => &snap.codex_env,
            ProviderKind::Agy => &snap.agy_env,
        };
        let (rows, fav_c, rec_c, all_c, can_confirm, hint) =
            build_picker_projection(snap, &picker_guard);

        ui.set_picker_provider_kind(SharedString::from(p_slot.provider.as_str()));
        ui.set_picker_slot_label(SharedString::from(picker_guard.slot_id.badge_label()));
        ui.set_picker_tab(picker_guard.tab);
        ui.set_picker_favorites_count(fav_c);
        ui.set_picker_recent_count(rec_c);
        ui.set_picker_all_count(all_c);
        ui.set_picker_rows(ModelRc::new(VecModel::from(rows)));
        ui.set_picker_selected_session_id(SharedString::from(
            picker_guard.selected_session_id.as_str(),
        ));
        ui.set_picker_can_confirm(can_confirm);
        ui.set_picker_selection_hint(SharedString::from(hint));
        ui.set_picker_loading(p_env.refreshing_sessions || snap.detecting);
        ui.set_picker_slot_busy(
            matches!(
                p_slot.connection_state,
                SlotConnectionState::Connecting | SlotConnectionState::Reconnecting
            ) || p_slot.operation_state.blocks_mutation()
                || snap.has_any_orchestration_busy(),
        );
        ui.set_picker_error_text(SharedString::from(
            p_env.sessions_error.as_deref().unwrap_or(""),
        ));
    } else {
        ui.set_picker_slot_busy(false);
    }

    // AddProject & Settings async busy projection (`Stage 4A AUD-27`)
    ui.set_add_project_browsing(snap.add_project_browsing);
    ui.set_add_project_registering(snap.settings_busy_action == "registering_project");
    ui.set_settings_default_workspace_browsing(snap.default_workspace_browsing);
    ui.set_settings_busy(
        !snap.settings_busy_action.is_empty() || snap.has_any_orchestration_busy(),
    );
    ui.set_settings_busy_kind(SharedString::from(snap.settings_busy_action.as_str()));

    // Real Project Registry (`X.7`) & Durable Settings (`X.14`) Projection
    let (sel_proj_idx, sel_proj) = selected_project_from_snap(snap);
    ui.set_registered_projects(ModelRc::new(VecModel::from(project_sidebar_models(snap))));
    ui.set_project_options(ModelRc::new(VecModel::from(project_dropdown_options(snap))));
    ui.set_selected_project_index(sel_proj_idx as i32);
    ui.set_selected_project_name(SharedString::from(sel_proj.name.as_str()));
    ui.set_selected_project_path(SharedString::from(sel_proj.workspace_path.as_str()));

    let cfg: &AppSettingsRecord = &snap.app_settings;
    ui.set_wf_layout_style(SharedString::from(cfg.workflow_layout_style.as_str()));

    // Stage 4B (`AUD-06` + `AUD-13`): Zero live `std::fs` calls (read from `snap.cached_fs`!),
    // and skip `SettingsPage` summary/warning `VecModel` rebuilds during active streaming when `active_page != 4`!
    if !any_streaming || active_page == 4 {
        ui.set_settings_language_index(if cfg.language == "vi" { 1 } else { 0 });
        ui.set_settings_startup_index(match cfg.startup_behavior.as_str() {
            "interaction" => 1,
            "workflows" => 2,
            _ => 0,
        });
        ui.set_settings_auto_save_layout(cfg.auto_save_layout);
        ui.set_settings_notifications(cfg.notifications_enabled);
        ui.set_settings_sound_notifications(cfg.sound_notifications_enabled);
        ui.set_settings_desktop_banner_enabled(cfg.desktop_banner_enabled);
        ui.set_settings_quiet_hours_enabled(cfg.quiet_hours_enabled);
        if ui.get_settings_quiet_hours_start().as_str() != cfg.quiet_hours_start.as_str() {
            ui.set_settings_quiet_hours_start(SharedString::from(cfg.quiet_hours_start.as_str()));
        }
        if ui.get_settings_quiet_hours_end().as_str() != cfg.quiet_hours_end.as_str() {
            ui.set_settings_quiet_hours_end(SharedString::from(cfg.quiet_hours_end.as_str()));
        }
        ui.set_settings_quiet_hours_allow_n4(cfg.quiet_hours_allow_n4);
        ui.set_settings_notify_agent_reply(cfg.notify_agent_reply);
        ui.set_settings_notify_plan_ready(cfg.notify_plan_ready);
        ui.set_settings_notify_permission_wait(cfg.notify_permission_wait);
        ui.set_settings_notify_scope_expansion(cfg.notify_scope_expansion);
        ui.set_settings_notify_user_acceptance(cfg.notify_user_acceptance);
        ui.set_settings_notify_workflow_done_or_blocked(cfg.notify_workflow_done_or_blocked);
        ui.set_settings_notify_connection_issue(cfg.notify_connection_issue);
        ui.set_settings_notify_internal_n0(cfg.notify_internal_n0);
        if ui.get_settings_default_workspace_path().as_str() != cfg.default_workspace_path.as_str() {
            ui.set_settings_default_workspace_path(SharedString::from(
                cfg.default_workspace_path.as_str(),
            ));
        }
        ui.set_settings_keep_logs_index(match cfg.keep_logs_days.as_str() {
            "7d" => 0,
            "90d" => 2,
            _ => 1,
        });
        ui.set_settings_wf_style_index(if cfg.workflow_layout_style == "compact" { 1 } else { 0 });
        ui.set_settings_auto_sequence(cfg.auto_sequence_highlight);
        ui.set_settings_notify_handoff(cfg.notify_on_handoff);
        ui.set_settings_confirm_commands(cfg.confirm_external_commands);
        ui.set_settings_confirm_deps(cfg.confirm_dependency_changes);
        ui.set_settings_vcp_local_commit(cfg.vcp_local_commit_enabled);
        ui.set_settings_diag_level_index(match cfg.diagnostics_level.as_str() {
            "minimal" => 0,
            "verbose" => 2,
            _ => 1,
        });
        ui.set_settings_bridge_docs_enabled(cfg.bridge_docs_enabled);
        if ui.get_settings_bridge_docs_folder().as_str() != cfg.bridge_docs_folder.as_str() {
            ui.set_settings_bridge_docs_folder(SharedString::from(cfg.bridge_docs_folder.as_str()));
        }
        ui.set_settings_bridge_docs_auto_gitignore(cfg.bridge_docs_auto_gitignore);

        // Stage M1 Mobile Sync, QR Pairing & < 0.5s ntfy Push projection (cached SVG -> Image!)
        ui.set_settings_mobile_sync_enabled(cfg.mobile_sync_enabled);
        ui.set_settings_mobile_ntfy_enabled(cfg.mobile_ntfy_enabled);
        if ui.get_settings_mobile_ntfy_server().as_str() != cfg.mobile_ntfy_server.as_str() {
            ui.set_settings_mobile_ntfy_server(SharedString::from(cfg.mobile_ntfy_server.as_str()));
        }
        if ui.get_settings_mobile_ntfy_topic().as_str() != cfg.mobile_ntfy_topic.as_str() {
            ui.set_settings_mobile_ntfy_topic(SharedString::from(cfg.mobile_ntfy_topic.as_str()));
        }
        if let Some(mc) = MOBILE_SYNC_CTRL.get() {
            let mproj = mc.ui_projection(vi);
            let tone = if !cfg.mobile_sync_enabled || !mproj.listening {
                if !mproj.bind_error.is_empty() {
                    "red"
                } else {
                    "gray"
                }
            } else if !mproj.tailscale_ip.is_empty() {
                "green"
            } else {
                "amber"
            };
            ui.set_settings_mobile_sync_status_label(SharedString::from(
                mproj.endpoint_display.as_str(),
            ));
            ui.set_settings_mobile_sync_status_tone(SharedString::from(tone));
            let pin_lbl = if mproj.pairing_locked {
                if vi {
                    format!("{} (Đã khóa — bấm Tạo mới)", mproj.pin_display)
                } else {
                    format!("{} (Locked — click New QR/PIN)", mproj.pin_display)
                }
            } else {
                mproj.pin_display.clone()
            };
            ui.set_settings_mobile_pin_display(SharedString::from(pin_lbl.as_str()));
            ui.set_settings_mobile_pairing_uri(SharedString::from(mproj.pairing_uri.as_str()));
            ui.set_settings_mobile_paired_summary(SharedString::from(
                mproj.paired_summary.as_str(),
            ));
            ui.set_settings_mobile_paired_count(mproj.paired_count as i32);
            if cfg.mobile_sync_enabled && !mproj.qr_svg.is_empty() {
                let img = CACHED_MOBILE_QR_IMAGE.with(|cell| {
                    let mut c = cell.borrow_mut();
                    if c.0 != mproj.pairing_uri {
                        if let Ok(loaded) = slint::Image::load_from_svg_data(mproj.qr_svg.as_bytes())
                        {
                            *c = (mproj.pairing_uri.clone(), loaded);
                        }
                    }
                    c.1.clone()
                });
                ui.set_settings_mobile_qr_image(img);
            }
        } else {
            ui.set_settings_mobile_sync_status_label(SharedString::from(if vi {
                "Đang tắt (Mặc định)"
            } else {
                "Off (Default)"
            }));
            ui.set_settings_mobile_sync_status_tone(SharedString::from("gray"));
        }

        let git_status = snap.cached_fs.gitignore_status;
        let (git_lbl, git_tone) = match (git_status, vi) {
            (GitignoreBridgeStatus::Ignored, true) => ("Đã ẩn trong .gitignore", "green"),
            (GitignoreBridgeStatus::Ignored, false) => ("Ignored in .gitignore", "green"),
            (GitignoreBridgeStatus::NotIgnored, true) => ("Chưa có trong .gitignore", "amber"),
            (GitignoreBridgeStatus::NotIgnored, false) => ("Not in .gitignore", "amber"),
            (GitignoreBridgeStatus::NotGitRepo, true) => ("Thư mục chưa khởi tạo Git", "gray"),
            (GitignoreBridgeStatus::NotGitRepo, false) => ("Non-Git Folder", "gray"),
            (GitignoreBridgeStatus::MissingWorkspace, true) => ("Thư mục không tồn tại", "red"),
            (GitignoreBridgeStatus::MissingWorkspace, false) => ("Workspace Missing", "red"),
        };
        let exported_count = snap.cached_fs.exported_plan_folders_count;
        let exported_lbl = if vi {
            format!(
                "Đang lưu {} thư mục kế hoạch tại {}\\{}\\plans\\",
                exported_count, sel_proj.workspace_path, cfg.bridge_docs_folder
            )
        } else {
            format!(
                "{} exported plan folder(s) under {}\\{}\\plans\\",
                exported_count, sel_proj.workspace_path, cfg.bridge_docs_folder
            )
        };
        ui.set_settings_bridge_gitignore_status_label(SharedString::from(git_lbl));
        ui.set_settings_bridge_gitignore_status_tone(SharedString::from(git_tone));
        ui.set_settings_bridge_exported_plans_label(SharedString::from(exported_lbl));

        let cat_idx = (ui.get_selected_settings_category().max(0) as usize)
            .min(SETTINGS_CATEGORIES.len() - 1);
        let (_, cat_title, cat_desc) = localized_settings_category(cat_idx, vi);
        ui.set_settings_category_title(SharedString::from(cat_title));
        ui.set_settings_category_description(SharedString::from(cat_desc));
        ui.set_settings_summary_lines(ModelRc::new(VecModel::from(build_settings_summary_lines(
            cat_idx, snap, &sel_proj,
        ))));

        let has_reserved_budget = snap
            .orchestration
            .budget_reservations
            .iter()
            .any(|r| r.state == BudgetReservationState::Reserved);
        let any_budget_used = snap.budgets.iter().any(|b| b.used > 0);
        let is_idle_for_budget_reset = snap.active_operations() == 0
            && snap.orchestration.control.active_execution_op_id.is_none()
            && !snap
                .orchestration
                .operations
                .iter()
                .any(|o| o.state.is_in_flight())
            && !has_reserved_budget;
        ui.set_settings_can_reset_budgets_used(is_idle_for_budget_reset && any_budget_used);

        let base_warning = build_tunable_constants_warning(snap, vi);
        let clamp_notice = get_last_settings_clamp_notice();
        let combined_warning =
            match (clamp_notice.trim().is_empty(), base_warning.trim().is_empty()) {
                (true, true) => String::new(),
                (false, true) => clamp_notice,
                (true, false) => base_warning,
                (false, false) => format!("{}\n{}", clamp_notice, base_warning),
            };
        ui.set_settings_warning_text(SharedString::from(combined_warning));
    }

    if ui.get_auxiliary_tab().as_str() == "events" {
        ui.set_aux_rows(map_runtime_event_rows(snap));
    }

    // Phase 5 / 5.5 / Batch A / Stage 1 Runtime Orchestration & Cross-Page Sync Projection
    sync_orchestration_projection(ui, snap, &sel_proj.name, is_interaction_task_detached());
}

#[allow(dead_code)]
fn friendly_step_title(idx: usize, kind: OperationKind, vi: bool) -> String {
    let label = if vi {
        match kind {
            OperationKind::FrameTaskPrompt => "Định khung",
            OperationKind::SurveyOrResearch => "Khảo sát",
            OperationKind::ImplementChange => "Thực thi",
            OperationKind::ReviseImplementation => "Sửa đổi",
            OperationKind::IndependentVerification => "Kiểm chứng",
            OperationKind::TechnicalReview => "Duyệt kỹ thuật",
        }
    } else {
        match kind {
            OperationKind::FrameTaskPrompt => "Frame Task",
            OperationKind::SurveyOrResearch => "Survey",
            OperationKind::ImplementChange => "Implement",
            OperationKind::ReviseImplementation => "Revise",
            OperationKind::IndependentVerification => "Verify",
            OperationKind::TechnicalReview => "Tech Review",
        }
    };
    format!("{}. {}", idx + 1, label)
}

#[allow(dead_code)]
fn step_status_tone(op: &orchestration::RuntimeOperation) -> &'static str {
    if op.state == OperationState::Completed {
        "green"
    } else if op.state == OperationState::Running || op.state == OperationState::Dispatching {
        "blue"
    } else if op.state == OperationState::Waiting
        || op.state == OperationState::Unknown
        || op.state == OperationState::Interrupted
        || op.state == OperationState::Failed
    {
        if op.state == OperationState::Failed || op.state == OperationState::Unknown {
            "red"
        } else {
            "amber"
        }
    } else {
        "gray"
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HeaderOrchControls {
    controls_active: bool,
    can_pause: bool,
    is_paused: bool,
    pause_requested: bool,
    can_cancel: bool,
    is_cancelling: bool,
}

/// Truthful Header Orchestration Control flags (`Batch B P0-A` + `Stage 4A AUD-10 / AUD-24`):
/// - `can_pause`: true ONLY when orchestration is actively `Running` or an orchestrated operation is executing.
/// - `can_cancel`: true ONLY when an operation/DA2/busy job is genuinely in-flight or orchestration is `Running`/`Paused`/`PauseRequested`
///   AND cancellation is not already in progress (`!is_cancelling`).
/// - `is_cancelling`: true while `CancelRequested` or any slot is actively `Cancelling`.
/// - Leftover queued tasks sitting in `Idle` (`READY`, never started — e.g. `TASK-BD707F`) MUST have
///   `can_pause == false`, `can_cancel == false`, and `controls_active == false`!
fn compute_header_orch_controls(snap: &RuntimeSnapshot) -> HeaderOrchControls {
    let orch = &snap.orchestration;
    let ctrl = &orch.control;
    let is_paused =
        ctrl.manual_pause_active && ctrl.control_state == OrchestrationControlState::Paused;
    let pause_requested = ctrl.control_state == OrchestrationControlState::PauseRequested;
    let is_cancelling = ctrl.control_state == OrchestrationControlState::CancelRequested
        || SlotId::ALL
            .iter()
            .any(|&sid| snap.slot(sid).operation_state == SlotOperationState::Cancelling);
    let has_inflight = ctrl.active_execution_op_id.is_some()
        || orch.operations.iter().any(|o| o.state.is_in_flight())
        || snap.active_operations() > 0
        || snap.codex_mediating_permission
        || !snap.orch_busy_action.is_empty()
        || snap.retry_backoff_in_flight;
    let active_workflow_non_terminal = if !ctrl.active_task_id.is_empty() {
        orch.tasks
            .iter()
            .find(|t| t.task_id == ctrl.active_task_id)
            .is_some_and(|t| !matches!(t.state, TaskState::Completed | TaskState::Cancelled | TaskState::Failed))
    } else {
        orch.tasks
            .first()
            .is_some_and(|t| !matches!(t.state, TaskState::Completed | TaskState::Cancelled | TaskState::Failed))
    };

    let can_pause = !is_paused
        && !pause_requested
        && !is_cancelling
        && (ctrl.control_state == OrchestrationControlState::Running
            || ctrl.active_execution_op_id.is_some());

    let raw_can_cancel = has_inflight
        || (active_workflow_non_terminal
            && matches!(
                ctrl.control_state,
                OrchestrationControlState::Running
                    | OrchestrationControlState::Paused
                    | OrchestrationControlState::PauseRequested
                    | OrchestrationControlState::CancelRequested
            ));
    let can_cancel = raw_can_cancel && !is_cancelling;

    let controls_active = can_pause
        || is_paused
        || pause_requested
        || raw_can_cancel
        || is_cancelling;

    HeaderOrchControls {
        controls_active,
        can_pause,
        is_paused,
        pause_requested,
        can_cancel,
        is_cancelling,
    }
}

/// Pure Stage 4A (`AUD-24`) Workflow primary button & busy-lock evaluator.
/// Returns `(wf_can_run_primary, wf_action_busy, wf_action_busy_label)`.
fn compute_workflow_run_controls(
    snap: &RuntimeSnapshot,
    selected_project_name: &str,
) -> (bool, bool, String) {
    let vi = is_vi(snap);
    let orch = &snap.orchestration;
    let ctrl = &orch.control;
    let is_cancelling = ctrl.control_state == OrchestrationControlState::CancelRequested
        || SlotId::ALL
            .iter()
            .any(|&sid| snap.slot(sid).operation_state == SlotOperationState::Cancelling);
    let wf_action_busy = snap.has_any_orchestration_busy() || is_cancelling;
    let wf_action_busy_label = if is_cancelling {
        if vi { "Đang hủy…".into() } else { "Cancelling…".into() }
    } else if snap.codex_mediating_permission {
        if vi {
            "Codex đang duyệt...".into()
        } else {
            "Codex mediating...".into()
        }
    } else if !snap.orch_busy_action.is_empty() {
        if vi {
            "Đang xử lý...".into()
        } else {
            "Working...".into()
        }
    } else if wf_action_busy {
        if vi {
            "Đang chạy...".into()
        } else {
            "Running...".into()
        }
    } else {
        String::new()
    };

    if wf_action_busy {
        return (false, true, wf_action_busy_label);
    }

    let project_tasks: Vec<&orchestration::OrchestratedTask> = orch
        .tasks
        .iter()
        .filter(|t| project_matches(&t.project_id, selected_project_name))
        .collect();
    let active_task: Option<&orchestration::OrchestratedTask> = if !ctrl.active_task_id.is_empty() {
        project_tasks
            .iter()
            .copied()
            .find(|t| t.task_id == ctrl.active_task_id)
            .or_else(|| project_tasks.first().copied())
    } else {
        project_tasks.first().copied()
    };
    let Some(task) = active_task else {
        return (false, false, String::new());
    };
    if matches!(task.state, TaskState::Completed | TaskState::Cancelled) {
        return (false, false, String::new());
    }
    let needs_reassessment = task.reassessment_required && !task.reassessment_completed;
    if needs_reassessment {
        return (false, false, String::new());
    }
    let has_unresolved_unknown_or_hold = orch.operations.iter().any(|o| {
        o.state == OperationState::Unknown
            || (o.state == OperationState::Interrupting && !o.stop_confirmed)
    }) || snap.governance.ownerships.iter().any(|own| {
        matches!(
            own.state,
            OwnershipState::UncertainReconciliationRequired | OwnershipState::Suspended
        )
    });
    if has_unresolved_unknown_or_hold {
        return (false, false, String::new());
    }

    let mut task_ops: Vec<&orchestration::RuntimeOperation> = orch
        .operations
        .iter()
        .filter(|o| o.task_id == task.task_id)
        .collect();
    task_ops.sort_by_key(|o| o.sequence_order);

    let hg07_missing_approval = orch.last_handover_eval.as_ref().is_some_and(|ev| {
        ev.gates.iter().any(|g| {
            g.gate_id == "HG-07"
                && !g.passed
                && (g.detail.contains("Waiting for Approval")
                    || g.detail.contains("ApprovalRequired")
                    || g.detail.contains("No active scoped approval")
                    || g.detail.contains("Request approval"))
        })
    });
    let has_active_task_write_grant = snap.governance.approvals.iter().any(|ap| {
        ap.is_active_grant()
            && ap.action_kind == "write_workspace_source"
            && ap.target_slot_id == task.executor_slot.id_str()
            && (ap.task_id.is_empty() || ap.task_id == task.task_id)
    });
    let recoverable_head_op = find_recoverable_head_operation(&task_ops);
    let next_pending_op = task_ops
        .iter()
        .copied()
        .find(|o| !matches!(o.state, OperationState::Completed | OperationState::Cancelled));
    let target_op = recoverable_head_op.map(|(_, o)| o).or(next_pending_op);
    let Some(op) = target_op else {
        return (false, false, String::new());
    };
    if hg07_missing_approval && op.kind.is_write_capable() && !has_active_task_write_grant {
        return (false, false, String::new());
    }
    if ctrl.execution_mode == ExecutionMode::ReviewOnly && op.kind.is_write_capable() {
        return (false, false, String::new());
    }
    // Check upstream task-level dependency (`Stage 2 Deliverable 2`)
    let upstream_blocked = task.depends_on.iter().any(|dep_tid| {
        orch.tasks
            .iter()
            .find(|t| &t.task_id == dep_tid)
            .is_some_and(|dep| !matches!(dep.state, TaskState::Accepted | TaskState::Completed))
    });
    if upstream_blocked {
        return (false, false, String::new());
    }

    (true, false, String::new())
}

fn find_plan_proposal_by_uid(
    snap: &RuntimeSnapshot,
    plan_uid: &str,
    workspace_path: &str,
) -> Option<WorkflowPlanProposal> {
    for msg in snap.slot(SlotId::Codex).messages.iter().rev() {
        if !msg.streaming && msg.sender_kind == "agent" {
            if let (_, Some(plan)) = extract_plan_from_markdown(&msg.body, workspace_path) {
                if plan.plan_uid == plan_uid {
                    return Some(plan);
                }
            }
        }
    }
    None
}

fn sync_orchestration_projection(
    ui: &MainWindow,
    snap: &RuntimeSnapshot,
    selected_project_name: &str,
    interaction_detached: bool,
) {
    let vi = is_vi(snap);
    let orch = &snap.orchestration;
    let ctrl = &orch.control;
    let hdr_ctrl = compute_header_orch_controls(snap);
    let is_paused = hdr_ctrl.is_paused;
    let pause_requested = hdr_ctrl.pause_requested;

    let control_label = if hdr_ctrl.is_cancelling {
        if vi { "ĐANG HỦY" } else { "CANCELLING" }
    } else if snap.codex_mediating_permission {
        if vi { "CODEX ĐANG DUYỆT" } else { "CODEX DA2" }
    } else if is_paused {
        if vi { "TẠM DỪNG" } else { "PAUSED" }
    } else if pause_requested {
        if vi { "ĐANG DỪNG" } else { "PAUSING" }
    } else if ctrl.control_state == OrchestrationControlState::Running
        || !snap.orch_busy_action.is_empty()
        || snap.retry_backoff_in_flight
    {
        if vi { "ĐANG CHẠY" } else { "RUNNING" }
    } else if ctrl.control_state == OrchestrationControlState::Idle {
        if vi { "SẴN SÀNG" } else { "READY" }
    } else if ctrl.control_state == OrchestrationControlState::CancelRequested {
        if vi { "ĐANG HỦY" } else { "CANCELLING" }
    } else if ctrl.control_state == OrchestrationControlState::Cancelled {
        if vi { "ĐÃ HỦY" } else { "CANCELLED" }
    } else {
        ctrl.control_state.label()
    };
    let active_task_user_accepted = snap
        .orchestration
        .tasks
        .iter()
        .find(|t| t.task_id == ctrl.active_task_id)
        .map(|t| t.user_accepted)
        .unwrap_or(false);
    let any_user_wait = snap
        .orchestration
        .tasks
        .iter()
        .any(|t| detect_task_user_wait_signature(snap, t, vi).is_some());
    let control_tone = if hdr_ctrl.is_cancelling {
        "red"
    } else if snap.codex_mediating_permission
        || ctrl.control_state == OrchestrationControlState::Running
        || !snap.orch_busy_action.is_empty()
        || snap.retry_backoff_in_flight
    {
        "blue"
    } else if is_paused || pause_requested || any_user_wait {
        "amber"
    } else if ctrl.control_state == OrchestrationControlState::Idle {
        // Domain 1 color discipline: Idle NEVER renders Green unless active workflow is user-accepted!
        if active_task_user_accepted {
            "green"
        } else {
            "gray"
        }
    } else {
        ctrl.control_state.tone()
    };

    ui.set_orch_control_label(SharedString::from(control_label));
    ui.set_orch_control_tone(SharedString::from(control_tone));
    ui.set_orch_controls_active(hdr_ctrl.controls_active);
    ui.set_orch_can_pause(hdr_ctrl.can_pause);
    ui.set_orch_is_paused(is_paused);
    ui.set_orch_pause_requested(pause_requested);
    ui.set_orch_can_cancel(hdr_ctrl.can_cancel);
    ui.set_orch_is_cancelling(hdr_ctrl.is_cancelling);
    ui.set_project_switch_locked(
        snap.has_any_orchestration_busy()
            || !snap.settings_busy_action.is_empty()
            || SlotId::ALL.iter().any(|&sid| {
                matches!(
                    snap.slot(sid).connection_state,
                    SlotConnectionState::Connecting | SlotConnectionState::Reconnecting
                )
            }),
    );

    let (wf_can_run_primary, wf_action_busy, wf_action_busy_label) =
        compute_workflow_run_controls(snap, selected_project_name);
    ui.set_wf_can_run_primary(wf_can_run_primary);
    ui.set_wf_action_busy(wf_action_busy);
    ui.set_wf_action_busy_label(SharedString::from(wf_action_busy_label));

    // 2-way synchronized Execution Mode across Workflows & Settings
    ui.set_execution_mode_options(ModelRc::new(VecModel::from(
        execution_mode_dropdown_options_localized(vi),
    )));
    ui.set_exec_mode_index(ctrl.execution_mode.as_index());
    ui.set_exec_mode_label(SharedString::from(friendly_execution_mode_label_localized(
        ctrl.execution_mode,
        vi,
    )));
    ui.set_wf_run_button_label(SharedString::from(match ctrl.execution_mode {
        ExecutionMode::SelectedTaskExecution | ExecutionMode::BoundedAutonomousExecution => {
            if vi { "Chạy Tự động" } else { "Start Auto" }
        }
        _ => if vi { "Chạy Bước" } else { "Run Step" },
    }));

    // ActiveExecutionOwner vs ExclusiveWriter
    let exec_owner_text = match (
        ctrl.active_execution_owner_slot,
        ctrl.active_execution_op_id.as_deref(),
    ) {
        (Some(slot), Some(op_id)) => format!("{} ({})", slot.display_name(), op_id),
        (Some(slot), None) => slot.display_name().to_string(),
        _ => if vi { "Không có".to_string() } else { "None".to_string() },
    };
    ui.set_orch_active_exec_owner(SharedString::from(exec_owner_text));

    let active_writer = snap.governance.ownerships.iter().find(|o| {
        o.mode == OwnershipMode::ExclusiveWriter
            && matches!(
                o.state,
                OwnershipState::Active
                    | OwnershipState::Suspended
                    | OwnershipState::UncertainReconciliationRequired
            )
    });
    let write_owner_text = active_writer
        .map(|o| format!("{} [{}]", o.holder_slot, o.state.label()))
        .unwrap_or_else(|| {
            if vi {
                "Không có (Chỉ đọc)".to_string()
            } else {
                "None (Read-Only)".to_string()
            }
        });
    ui.set_orch_active_write_owner(SharedString::from(write_owner_text));
    ui.set_write_holder_slot_id(SharedString::from(
        active_writer.map(|o| o.holder_slot.as_str()).unwrap_or(""),
    ));

    // StatusBar Workspace Status (`01..10`)
    match active_writer {
        Some(own) => {
            let slot_name = slot_id_from_str(&own.holder_slot).display_name();
            let tone = if own.state == OwnershipState::Active {
                "blue"
            } else {
                "amber"
            };
            ui.set_workspace_status_label(SharedString::from(if vi {
                format!("Đang khóa bởi {}", slot_name)
            } else {
                format!("Locked by {}", slot_name)
            }));
            ui.set_workspace_tone(SharedString::from(tone));
        }
        None => {
            ui.set_workspace_status_label(SharedString::from(if vi {
                "Sẵn sàng"
            } else {
                "Available"
            }));
            ui.set_workspace_tone(SharedString::from("green"));
        }
    }

    // Pending Actions for Interaction Right Inspector (`01 - interaction.png`)
    let mut pending_actions: Vec<PendingActionModel> = Vec::new();
    for ap in snap
        .governance
        .approvals
        .iter()
        .filter(|a| a.status == ApprovalStatus::Pending)
        .take(5)
    {
        let slot_name = slot_id_from_str(&ap.target_slot_id).display_name();
        pending_actions.push(PendingActionModel {
            action_id: SharedString::from(ap.approval_id.as_str()),
            kind: SharedString::from("approval"),
            title: SharedString::from(if vi {
                format!("Cấp quyền ghi: {}", slot_name)
            } else {
                format!("Write approval: {}", slot_name)
            }),
            subtitle: SharedString::from(ap.requested_reason.as_str()),
            cta_label: SharedString::from(if vi { "Xem" } else { "Review" }),
        });
    }
    for t in orch.tasks.iter().filter(|t| project_matches(&t.project_id, selected_project_name)) {
        let verified_done = orch.operations.iter().any(|o| {
            o.task_id == t.task_id
                && o.kind == OperationKind::IndependentVerification
                && o.state == OperationState::Completed
        });
        if verified_done && !t.technical_accepted {
            pending_actions.push(PendingActionModel {
                action_id: SharedString::from(t.task_id.as_str()),
                kind: SharedString::from("tech-accept"),
                title: SharedString::from(if vi {
                    "Chờ Codex phê duyệt kỹ thuật"
                } else {
                    "Awaiting Codex Technical Review"
                }),
                subtitle: SharedString::from(format!("{}: {}", t.task_id, t.title)),
                cta_label: SharedString::from(if vi { "Xem" } else { "Review" }),
            });
        } else if t.technical_accepted && !t.user_accepted {
            pending_actions.push(PendingActionModel {
                action_id: SharedString::from(t.task_id.as_str()),
                kind: SharedString::from("user-accept"),
                title: SharedString::from(if vi {
                    "Chờ bạn nghiệm thu cuối cùng"
                } else {
                    "Awaiting your final acceptance"
                }),
                subtitle: SharedString::from(format!("{}: {}", t.task_id, t.title)),
                cta_label: SharedString::from(if vi { "Nghiệm thu" } else { "Accept" }),
            });
        }
    }
    ui.set_inspector_pending_actions(ModelRc::new(VecModel::from(pending_actions)));

    // Real Task Dropdowns for Workflows & Interaction (filtered by active Project!)
    let project_tasks: Vec<&orchestration::OrchestratedTask> = orch
        .tasks
        .iter()
        .filter(|t| project_matches(&t.project_id, selected_project_name))
        .collect();

    let pending_tasks: Vec<&orchestration::OrchestratedTask> = project_tasks
        .iter()
        .copied()
        .filter(|t| mobile_sync::dto::is_workflow_task_still_pending(snap, &project_tasks, t, vi))
        .collect();

    let mut wf_task_opts: Vec<DropdownOptionModel> = Vec::new();
    let free_chat_label = if vi {
        "Không chọn (Trò chuyện trực tiếp)"
    } else {
        "None (Direct Free Chat)"
    };
    let mut linked_task_opts: Vec<DropdownOptionModel> = vec![DropdownOptionModel {
        id: SharedString::from(""),
        label: SharedString::from(free_chat_label),
        subtitle: SharedString::from(if vi {
            "Trò chuyện trực tiếp với phiên gốc không gắn quy trình"
        } else {
            "Chat directly without task orchestration"
        }),
        disabled: false,
    }];
    let make_task_opt = |t: &orchestration::OrchestratedTask| DropdownOptionModel {
        id: SharedString::from(t.task_id.as_str()),
        label: SharedString::from(format!("{}: {}", t.task_id, t.title)),
        subtitle: SharedString::from(if vi {
            format!(
                "{} · Thực thi {} · Kiểm chứng {}",
                localized_task_state_label(t.state, true),
                t.executor_slot.display_name(),
                t.verifier_slot.display_name()
            )
        } else {
            format!(
                "{} · Exec {} · Verify {}",
                t.state.label(),
                t.executor_slot.display_name(),
                t.verifier_slot.display_name()
            )
        }),
        disabled: false,
    };
    for t in &pending_tasks {
        wf_task_opts.push(make_task_opt(t));
    }
    for t in &project_tasks {
        linked_task_opts.push(make_task_opt(t));
    }

    let active_task: Option<&orchestration::OrchestratedTask> = if !ctrl.active_task_id.is_empty() {
        project_tasks
            .iter()
            .copied()
            .find(|t| t.task_id == ctrl.active_task_id)
            .or_else(|| pending_tasks.first().copied())
    } else {
        pending_tasks.first().copied()
    };

    // Check whether the project has multiple distinct pending plan groups (`3 + 4` steps -> only offer explicit "Xem tất cả nhóm" when >1 pending group exists!)
    let has_multiple_groups =
        has_multiple_pending_groups(snap, &project_tasks, &pending_tasks, active_task, vi);
    let view_all_project_steps = if has_multiple_groups {
        workflow_tree_ui_state()
            .lock()
            .map(|g| g.view_all_project_steps)
            .unwrap_or(false)
    } else {
        if let Ok(mut g) = workflow_tree_ui_state().lock() {
            g.view_all_project_steps = false;
        }
        false
    };
    if has_multiple_groups {
        wf_task_opts.push(DropdownOptionModel {
            id: SharedString::from(VIEW_ALL_PROJECT_STEPS_ID),
            label: SharedString::from(if vi {
                format!("Tất cả nhóm quy trình trong dự án ({} bước gốc)", pending_tasks.len())
            } else {
                format!("All Workflow Groups in Project ({} original steps)", pending_tasks.len())
            }),
            subtitle: SharedString::from(if vi {
                "Xem gộp tiến độ của mọi nhóm bước gốc đang mở"
            } else {
                "View combined original-step progress across all open groups"
            }),
            disabled: false,
        });
    }

    let active_label = active_task
        .map(|at| SharedString::from(format!("{}: {}", at.task_id, at.title)))
        .unwrap_or_else(|| {
            SharedString::from(if !project_tasks.is_empty() {
                if vi {
                    "Không còn quy trình nào chờ xử lý"
                } else {
                    "No workflows awaiting action"
                }
            } else if vi {
                "Chưa có quy trình hoạt động"
            } else {
                "No active workflow"
            })
        });

    if wf_task_opts.is_empty() {
        ui.set_wf_task_options(ModelRc::new(VecModel::from(Vec::<DropdownOptionModel>::new())));
        ui.set_wf_selected_task_index(-1);
        ui.set_wf_selected_task_label(active_label);
    } else if view_all_project_steps && has_multiple_groups {
        let all_idx = wf_task_opts.len() - 1;
        let all_lbl = wf_task_opts[all_idx].label.clone();
        ui.set_wf_task_options(ModelRc::new(VecModel::from(wf_task_opts)));
        ui.set_wf_selected_task_index(all_idx as i32);
        ui.set_wf_selected_task_label(all_lbl);
    } else {
        let active_opt_idx = active_task
            .and_then(|at| wf_task_opts.iter().position(|o| o.id.as_str() == at.task_id))
            .map(|idx| idx as i32)
            .unwrap_or(-1);
        ui.set_wf_task_options(ModelRc::new(VecModel::from(wf_task_opts)));
        ui.set_wf_selected_task_index(active_opt_idx);
        ui.set_wf_selected_task_label(active_label);
    }

    // Active Operations summary & Header Breadcrumb (`01..10`)
    let active_ops_count = snap.active_operations();
    if let Some(at) = active_task {
        ui.set_active_operations_label(SharedString::from(format!(
            "{} ({})",
            active_ops_count, at.task_id
        )));
    } else {
        ui.set_active_operations_label(SharedString::from(active_ops_count.to_string()));
    }
    let page_idx = ui.get_active_page();
    let (bc_prefix, bc_ctx) = match page_idx {
        0 => (
            if vi { "Không gian Chính".to_string() } else { "Main Workspace".to_string() },
            active_task
                .map(|t| format!("{}: {}", t.task_id, t.title))
                .unwrap_or_else(|| {
                    if vi {
                        "Tương tác Phiên Trực tiếp".to_string()
                    } else {
                        "Direct Session Interaction".to_string()
                    }
                }),
        ),
        1 => (
            if vi { "Quy trình".to_string() } else { "Workflow".to_string() },
            active_task
                .map(|t| format!("{}: {}", t.task_id, t.title))
                .unwrap_or_else(|| {
                    if vi {
                        "Trò chuyện với Codex để Lập Kế hoạch".to_string()
                    } else {
                        "Chat with Codex to Plan Workflow".to_string()
                    }
                }),
        ),
        2 => (
            "Agent".to_string(),
            if vi {
                "5 Vị trí Agent Cố định".to_string()
            } else {
                "5 Persistent Agent Slots".to_string()
            },
        ),
        3 => (
            if vi { "Sản phẩm".to_string() } else { "Artifacts".to_string() },
            if vi {
                format!("Sản phẩm · {}", selected_project_name)
            } else {
                format!("{} Work Products", selected_project_name)
            },
        ),
        _ => {
            let cat_i = (ui.get_selected_settings_category().max(0) as usize)
                .min(SETTINGS_CATEGORIES.len() - 1);
            let (_, cat_title, _) = localized_settings_category(cat_i, vi);
            (
                if vi { "Cài đặt".to_string() } else { "Settings".to_string() },
                cat_title.to_string(),
            )
        }
    };
    ui.set_header_breadcrumb_prefix(SharedString::from(bc_prefix));
    ui.set_header_breadcrumb_context(SharedString::from(bc_ctx));

    // Interaction Linked Task Dropdown synced with active_task_id (honors Direct Free Chat detach)
    let linked_idx = if interaction_detached || ctrl.active_task_id.is_empty() {
        0
    } else {
        project_tasks
            .iter()
            .position(|t| t.task_id == ctrl.active_task_id)
            .map(|i| i + 1)
            .unwrap_or(0)
    };
    let linked_label = linked_task_opts
        .get(linked_idx)
        .map(|o| o.label.clone())
        .unwrap_or_else(|| SharedString::from(free_chat_label));
    ui.set_interaction_linked_task_options(ModelRc::new(VecModel::from(linked_task_opts)));
    ui.set_interaction_linked_task_index(linked_idx as i32);
    ui.set_interaction_linked_task_label(linked_label);

    if let Some(task) = active_task {
        let mut task_ops: Vec<&orchestration::RuntimeOperation> = orch
            .operations
            .iter()
            .filter(|o| o.task_id == task.task_id)
            .collect();
        task_ops.sort_by_key(|o| o.sequence_order);

        // Single authoritative original-step & turn-history projection shared 1:1 with iPhone (`dto.rs`)!
        let shared_group = mobile_sync::dto::project_shared_workflow_group(
            snap,
            if view_all_project_steps {
                &pending_tasks
            } else {
                &project_tasks
            },
            Some(task),
            view_all_project_steps,
            vi,
        );

        ui.set_workflow_completed_steps(shared_group.completed_steps as i32);
        ui.set_workflow_total_steps(shared_group.total_steps.max(1) as i32);
        ui.set_orch_has_active_task(true);

        // Reflect truthful original-step status on header badge (`Đạt kiểm tra`, `Cần bạn xử lý`, `Cần kiểm tra lại`, `Đã nghiệm thu`, `Lượt đã hoàn tất`)
        let active_step_proj = shared_group
            .steps
            .iter()
            .find(|s| s.task_id == task.task_id);
        let (hdr_state_lbl, hdr_state_tone) = match active_step_proj {
            Some(sp) => (sp.status_label.clone(), sp.status_tone.clone()),
            None => (
                localized_task_state_label(task.state, vi).to_string(),
                task.state.tone().to_string(),
            ),
        };
        ui.set_orch_task_state_label(SharedString::from(hdr_state_lbl));
        ui.set_orch_task_state_tone(SharedString::from(hdr_state_tone));
        ui.set_orch_task_tech_accepted(task.technical_accepted);
        ui.set_orch_task_user_accepted(task.user_accepted);
        ui.set_active_workflow_title(SharedString::from(format!(
            "{}: {}",
            task.task_id, task.title
        )));

        // Resolve stable UI selection (NEVER jumps or scrolls away when background snapshots arrive!)
        let context_key = format!(
            "{}::{}::{}",
            selected_project_name,
            if view_all_project_steps {
                VIEW_ALL_PROJECT_STEPS_ID
            } else {
                shared_group
                    .steps
                    .first()
                    .map(|s| s.task_id.as_str())
                    .unwrap_or(task.task_id.as_str())
            },
            view_all_project_steps
        );
        let (expanded_step_tid, selected_turn_id, explicitly_deselected) = {
            let mut tree_st = workflow_tree_ui_state()
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            tree_st.attention_task_id = shared_group.attention_task_id.clone();

            let step_exists = |tid: &str| shared_group.steps.iter().any(|s| s.task_id == tid);
            if tree_st.pending_deep_link_step
                && !tree_st.expanded_step_task_id.is_empty()
                && step_exists(&tree_st.expanded_step_task_id)
            {
                tree_st.pending_deep_link_step = false;
                tree_st.last_context_key = context_key;
            } else if tree_st.last_context_key != context_key
                || (!tree_st.expanded_step_task_id.is_empty()
                    && !step_exists(&tree_st.expanded_step_task_id))
            {
                tree_st.pending_deep_link_step = false;
                tree_st.last_context_key = context_key;
                // Preserve an explicit deep-link selection (from `bridge://flowcard/<task_id>/<turn_id>`)
                // when the requested step exists in the newly opened group!
                if !(!tree_st.expanded_step_task_id.is_empty()
                    && step_exists(&tree_st.expanded_step_task_id)
                    && !tree_st.selected_turn_id.is_empty())
                {
                    tree_st.selected_turn_id.clear();
                    tree_st.explicitly_deselected = false;
                    tree_st.expanded_step_task_id = if !shared_group.attention_task_id.is_empty()
                        && step_exists(&shared_group.attention_task_id)
                    {
                        shared_group.attention_task_id.clone()
                    } else if step_exists(&task.task_id) {
                        task.task_id.clone()
                    } else {
                        shared_group
                            .steps
                            .first()
                            .map(|s| s.task_id.clone())
                            .unwrap_or_default()
                    };
                }
            }
            if !tree_st.selected_turn_id.is_empty() {
                let turn_still_exists = shared_group
                    .steps
                    .iter()
                    .find(|s| s.task_id == tree_st.expanded_step_task_id)
                    .is_some_and(|s| s.turns.iter().any(|t| t.turn_id == tree_st.selected_turn_id));
                if !turn_still_exists {
                    tree_st.selected_turn_id.clear();
                }
            }
            (
                tree_st.expanded_step_task_id.clone(),
                tree_st.selected_turn_id.clone(),
                tree_st.explicitly_deselected,
            )
        };

        // Build Horizontal 3-Column Tree Nodes & Edges (`Bridge V2_ Quy trình đối chiếu - window.png`):
        // Column 1 (x = 24): Root Workflow Card (`220 × 98`)
        // Column 2 (x = 294): Original Step Cards (`1..N`, `292 × 68`, vertical stride `82`)
        // Column 3 (x = 640): Activity Turn Branch Cards of `expanded_step_tid` (`268 × 54`, vertical stride `62`)
        let root_x: f32 = 24.0;
        let root_w: f32 = 220.0;
        let root_h: f32 = 98.0;
        let step_x: f32 = 294.0;
        let step_w: f32 = 292.0;
        let step_h: f32 = 68.0;
        let step_stride_y: f32 = 82.0;
        let step_top_y: f32 = 56.0;
        let turn_x: f32 = 640.0;
        let turn_h: f32 = 54.0;
        let turn_stride_y: f32 = 62.0;

        let steps_span_h = if shared_group.steps.is_empty() {
            step_h
        } else {
            ((shared_group.steps.len() - 1) as f32) * step_stride_y + step_h
        };
        let root_y = (step_top_y + (steps_span_h - root_h) * 0.5).max(56.0);

        let mut wf_nodes: Vec<WorkflowNodeModel> = Vec::new();
        let mut wf_edges: Vec<WorkflowEdgeModel> = Vec::new();
        let mut rendered_meta: Vec<(String, String, String, f32)> = Vec::new();

        let root_progress_sub = if vi {
            format!(
                "{}/{} bước đạt kiểm tra",
                shared_group.completed_steps, shared_group.total_steps
            )
        } else {
            format!(
                "{}/{} steps verified",
                shared_group.completed_steps, shared_group.total_steps
            )
        };
        let root_status_lbl = if shared_group.attention_steps_count > 0 {
            if vi {
                format!("{} cần xử lý", shared_group.attention_steps_count)
            } else {
                format!("{} need action", shared_group.attention_steps_count)
            }
        } else if shared_group.reverify_steps_count > 0 {
            if vi {
                format!("{} cần kiểm tra lại", shared_group.reverify_steps_count)
            } else {
                format!("{} need reverify", shared_group.reverify_steps_count)
            }
        } else if shared_group.completed_steps >= shared_group.total_steps && shared_group.total_steps > 0 {
            if vi { "Hoàn tất nhóm".to_string() } else { "All Verified".to_string() }
        } else if vi {
            "Đang triển khai".to_string()
        } else {
            "In Progress".to_string()
        };
        let root_tone = if shared_group.attention_steps_count > 0 || shared_group.reverify_steps_count > 0 {
            "amber"
        } else if shared_group.completed_steps >= shared_group.total_steps && shared_group.total_steps > 0 {
            "green"
        } else {
            "blue"
        };

        wf_nodes.push(WorkflowNodeModel {
            id: SharedString::from("__ROOT__"),
            task_id: SharedString::from(task.task_id.as_str()),
            title: SharedString::from(shared_group.workflow_group_title.as_str()),
            subtitle: SharedString::from(root_progress_sub.as_str()),
            x: root_x,
            y: root_y,
            state_kind: SharedString::from("root"),
            status_label: SharedString::from(root_status_lbl),
            status_tone: SharedString::from(root_tone),
            agent_slot: SharedString::from("0"),
            dependencies: SharedString::new(),
            required_gate: SharedString::new(),
            step_objective: SharedString::from(if !shared_group.attention_callout.is_empty() {
                shared_group.attention_callout.clone()
            } else {
                root_progress_sub.clone()
            }),
            objective: SharedString::new(),
            has_outcome: false,
            routing_badge: SharedString::new(),
            routing_rationale: SharedString::new(),
            evidence_key: SharedString::new(),
            is_translating: false,
            show_translation: false,
            translated_vi: SharedString::new(),
            assembly_badge: SharedString::new(),
            assembly_tone: SharedString::from("gray"),
            is_blind_review: false,
            dispatched_prompt: SharedString::new(),
        });
        rendered_meta.push((
            "__ROOT__".to_string(),
            task.task_id.clone(),
            "root".to_string(),
            root_y,
        ));

        let mut computed_selected_idx: i32 = -1;
        let mut expanded_step_center_y: Option<f32> = None;

        for (s_idx, step) in shared_group.steps.iter().enumerate() {
            let sy = step_top_y + (s_idx as f32) * step_stride_y;
            let is_expanded = !expanded_step_tid.is_empty() && step.task_id == expanded_step_tid;
            let is_step_directly_selected =
                !explicitly_deselected && is_expanded && selected_turn_id.is_empty();

            wf_edges.push(WorkflowEdgeModel {
                from_x: root_x + root_w,
                from_y: root_y + root_h * 0.5,
                to_x: step_x,
                to_y: sy + step_h * 0.5,
            });

            let act_sub = if step.activity_count == 0 {
                if vi { "Chưa chạy lượt nào".to_string() } else { "0 turns".to_string() }
            } else if vi {
                format!("{} lượt hoạt động", step.activity_count)
            } else {
                format!("{} turns", step.activity_count)
            };

            let step_result_box = if step.issue_detail.trim().is_empty() {
                step.issue_headline.clone()
            } else {
                format!("{}\n{}", step.issue_headline, step.issue_detail)
            };

            let latest_turn = step
                .turns
                .iter()
                .find(|t| t.turn_id == step.latest_turn_id)
                .or_else(|| step.turns.last());
            let (step_has_report, step_report_txt, step_ev_key, step_tr_vi, step_is_tr, step_prompt, step_route, step_asm_badge, step_asm_tone, step_blind) =
                if let Some(lt) = latest_turn {
                    let (ab, at) = match lt.assembly_mode.as_str() {
                        "delta" => (
                            if vi { "PAM02 · Tinh gọn Delta".to_string() } else { "PAM02 · Delta Context".to_string() },
                            "green",
                        ),
                        "full" => (
                            if vi { "PAM01 · Ngữ cảnh Đầy đủ".to_string() } else { "PAM01 · Full Context".to_string() },
                            "blue",
                        ),
                        _ => (String::new(), "gray"),
                    };
                    (
                        lt.has_report,
                        if lt.has_report {
                            lt.report_text.clone()
                        } else {
                            lt.missing_report_note.clone()
                        },
                        lt.evidence_key.clone(),
                        lt.translated_report_vi.clone(),
                        lt.is_translating,
                        lt.prompt_text.clone(),
                        lt.routing_badge.clone(),
                        ab,
                        at,
                        lt.is_blind_review,
                    )
                } else {
                    (
                        false,
                        String::new(),
                        String::new(),
                        String::new(),
                        false,
                        String::new(),
                        String::new(),
                        String::new(),
                        "gray",
                        false,
                    )
                };
            let step_actor_time = if !step.latest_time_label.is_empty() && !step.turns.is_empty() {
                if vi {
                    format!("{} · Có kết quả lúc {}", step.latest_actor, step.latest_time_label)
                } else {
                    format!("{} · Recorded at {}", step.latest_actor, step.latest_time_label)
                }
            } else if vi {
                format!("Phụ trách: {} · Chưa có lượt thực thi", step.latest_actor)
            } else {
                format!("Assigned: {} · Not yet executed", step.latest_actor)
            };
            let step_ev_show =
                step_ev_key.is_empty() || !snap.hidden_translation_keys.contains(&step_ev_key);
            let step_kind_str = if is_expanded { "step-expanded" } else { "step" };

            let node_idx = wf_nodes.len() as i32;
            if is_step_directly_selected {
                computed_selected_idx = node_idx;
            }
            if is_expanded {
                expanded_step_center_y = Some(sy + step_h * 0.5);
            }

            wf_nodes.push(WorkflowNodeModel {
                id: SharedString::from(format!("step:{}", step.task_id)),
                task_id: SharedString::from(step.task_id.as_str()),
                title: SharedString::from(step.title.as_str()),
                subtitle: SharedString::from(act_sub.as_str()),
                x: step_x,
                y: sy,
                state_kind: SharedString::from(step_kind_str),
                status_label: SharedString::from(step.status_label.as_str()),
                status_tone: SharedString::from(step.status_tone.as_str()),
                agent_slot: SharedString::from(step.step_number.to_string()),
                dependencies: SharedString::from(step_actor_time),
                required_gate: SharedString::from(if vi {
                    format!("Mã tác vụ: {} · Bước gốc {}/{}", step.task_id, step.step_number, shared_group.total_steps)
                } else {
                    format!("Task ID: {} · Original step {}/{}", step.task_id, step.step_number, shared_group.total_steps)
                }),
                step_objective: SharedString::from(step_result_box),
                objective: SharedString::from(step_report_txt),
                has_outcome: step_has_report,
                routing_badge: SharedString::from(step_route),
                routing_rationale: SharedString::from(if step.has_fix_proposal {
                    step.fix_proposal_text.as_str()
                } else {
                    ""
                }),
                evidence_key: SharedString::from(step_ev_key),
                is_translating: step_is_tr,
                show_translation: step_ev_show,
                translated_vi: SharedString::from(step_tr_vi),
                assembly_badge: SharedString::from(step_asm_badge),
                assembly_tone: SharedString::from(step_asm_tone),
                is_blind_review: step_blind,
                dispatched_prompt: SharedString::from(step_prompt),
            });
            rendered_meta.push((
                format!("step:{}", step.task_id),
                step.task_id.clone(),
                step_kind_str.to_string(),
                sy,
            ));
        }

        // Render Column 3 Activity Turn Branch Cards for the currently expanded Original Step!
        if let (Some(exp_step), Some(anchor_cy)) = (
            shared_group.steps.iter().find(|s| s.task_id == expanded_step_tid),
            expanded_step_center_y,
        ) {
            if !exp_step.turns.is_empty() {
                let turns_span_h =
                    ((exp_step.turns.len() - 1) as f32) * turn_stride_y + turn_h;
                let turn_start_y = (anchor_cy - turns_span_h * 0.5).max(46.0);

                for (t_idx, turn) in exp_step.turns.iter().enumerate() {
                    let ty = turn_start_y + (t_idx as f32) * turn_stride_y;
                    let is_this_turn_sel =
                        !explicitly_deselected && !selected_turn_id.is_empty() && turn.turn_id == selected_turn_id;

                    wf_edges.push(WorkflowEdgeModel {
                        from_x: step_x + step_w,
                        from_y: anchor_cy,
                        to_x: turn_x,
                        to_y: ty + turn_h * 0.5,
                    });

                    let turn_card_title = format!("{} · {}", turn.time_label, turn.action_label);
                    let turn_card_sub = if !turn.operation_id.is_empty() {
                        format!("{} · {}", turn.slot_name, turn.operation_id)
                    } else {
                        turn.slot_name.clone()
                    };
                    let turn_result_box = if turn.summary_line.trim().is_empty() {
                        turn.headline.clone()
                    } else {
                        format!("{}\n{}", turn.headline, turn.summary_line)
                    };
                    let turn_time_meta = if turn.started_time_label != turn.ended_time_label
                        && !turn.started_time_label.is_empty()
                    {
                        if vi {
                            format!(
                                "{} · Bắt đầu {} · Kết quả lúc {}",
                                turn.slot_name, turn.started_time_label, turn.ended_time_label
                            )
                        } else {
                            format!(
                                "{} · Started {} · Result at {}",
                                turn.slot_name, turn.started_time_label, turn.ended_time_label
                            )
                        }
                    } else if vi {
                        format!("{} · Ghi nhận lúc {}", turn.slot_name, turn.time_label)
                    } else {
                        format!("{} · Recorded at {}", turn.slot_name, turn.time_label)
                    };
                    let turn_proposal = extract_fix_proposal_for_turn(
                        exp_step.needs_attention,
                        exp_step.has_fix_proposal && turn.turn_id == exp_step.fix_proposal_turn_id,
                        &turn.report_text,
                    );
                    let turn_op_kind = match turn.kind.as_str() {
                        "frame_task_prompt" => OperationKind::FrameTaskPrompt,
                        "survey_or_research" => OperationKind::SurveyOrResearch,
                        "revise_implementation" => OperationKind::ReviseImplementation,
                        "independent_verification" => OperationKind::IndependentVerification,
                        "technical_review" => OperationKind::TechnicalReview,
                        _ => OperationKind::ImplementChange,
                    };
                    let gate_lbl = localized_required_gate(turn_op_kind, vi);
                    let _canvas_kind = OperationState::Completed.canvas_state_kind();
                    let (ab, at) = match turn.assembly_mode.as_str() {
                        "delta" => (
                            if vi { "PAM02 · Tinh gọn Delta".to_string() } else { "PAM02 · Delta Context".to_string() },
                            "green",
                        ),
                        "full" => (
                            if vi { "PAM01 · Ngữ cảnh Đầy đủ".to_string() } else { "PAM01 · Full Context".to_string() },
                            "blue",
                        ),
                        _ => (String::new(), "gray"),
                    };
                    let turn_ev_show = turn.evidence_key.is_empty()
                        || !snap.hidden_translation_keys.contains(&turn.evidence_key);
                    let turn_state_kind = if is_this_turn_sel {
                        "turn-selected"
                    } else {
                        "turn"
                    };

                    let node_idx = wf_nodes.len() as i32;
                    if is_this_turn_sel {
                        computed_selected_idx = node_idx;
                    }

                    wf_nodes.push(WorkflowNodeModel {
                        id: SharedString::from(turn.turn_id.as_str()),
                        task_id: SharedString::from(turn.task_id.as_str()),
                        title: SharedString::from(turn_card_title),
                        subtitle: SharedString::from(turn_card_sub),
                        x: turn_x,
                        y: ty,
                        state_kind: SharedString::from(turn_state_kind),
                        status_label: SharedString::from(turn.outcome_label.as_str()),
                        status_tone: SharedString::from(turn.outcome_tone.as_str()),
                        agent_slot: SharedString::from(format!(
                            "{} · Lượt {}/{}",
                            turn.slot_name,
                            t_idx + 1,
                            exp_step.turns.len()
                        )),
                        dependencies: SharedString::from(turn_time_meta),
                        required_gate: SharedString::from(if vi {
                            format!(
                                "Bước gốc {} · Mã thao tác: {} · Lần thử #{} · {}",
                                exp_step.step_number,
                                if turn.operation_id.is_empty() { "—" } else { turn.operation_id.as_str() },
                                turn.attempt_index,
                                gate_lbl
                            )
                        } else {
                            format!(
                                "Original step {} · Operation: {} · Attempt #{} · {}",
                                exp_step.step_number,
                                if turn.operation_id.is_empty() { "—" } else { turn.operation_id.as_str() },
                                turn.attempt_index,
                                gate_lbl
                            )
                        }),
                        step_objective: SharedString::from(turn_result_box),
                        objective: SharedString::from(if turn.has_report {
                            turn.report_text.as_str()
                        } else {
                            turn.missing_report_note.as_str()
                        }),
                        has_outcome: turn.has_report,
                        routing_badge: SharedString::from(turn.routing_badge.as_str()),
                        routing_rationale: SharedString::from(turn_proposal),
                        evidence_key: SharedString::from(turn.evidence_key.as_str()),
                        is_translating: turn.is_translating,
                        show_translation: turn_ev_show,
                        translated_vi: SharedString::from(turn.translated_report_vi.as_str()),
                        assembly_badge: SharedString::from(ab),
                        assembly_tone: SharedString::from(at),
                        is_blind_review: turn.is_blind_review,
                        dispatched_prompt: SharedString::from(turn.prompt_text.as_str()),
                    });
                    rendered_meta.push((
                        turn.turn_id.clone(),
                        turn.task_id.clone(),
                        turn_state_kind.to_string(),
                        ty,
                    ));
                }
            }
        }

        if let Ok(mut tree_st) = workflow_tree_ui_state().lock() {
            tree_st.rendered_nodes_meta = rendered_meta;
        }

        let needs_reassessment = task.reassessment_required && !task.reassessment_completed;
        let latest_revision_cause =
            extract_task_latest_revision_or_halt_reason(task, &task_ops, vi);

        // Populate `Bảng thông tin` (`InspectorPanel`) for the currently inspected Original Step or Activity Turn!
        ui.set_selected_node_index(computed_selected_idx);
        let inspected_step = shared_group
            .steps
            .iter()
            .find(|s| s.task_id == expanded_step_tid);
        let inspected_turn = inspected_step.and_then(|s| {
            if selected_turn_id.is_empty() {
                None
            } else {
                s.turns.iter().find(|t| t.turn_id == selected_turn_id)
            }
        });

        let selected_op_ref: Option<&orchestration::RuntimeOperation> = if let Some(it) = inspected_turn {
            if it.task_id == task.task_id && !it.operation_id.is_empty() {
                task_ops
                    .iter()
                    .copied()
                    .find(|o| o.operation_id == it.operation_id)
            } else {
                None
            }
        } else if expanded_step_tid == task.task_id {
            find_recoverable_head_operation(&task_ops).map(|(_, op)| op)
        } else {
            None
        };

        if computed_selected_idx >= 0
            && (computed_selected_idx as usize) < wf_nodes.len()
            && inspected_step.is_some()
        {
            let node = wf_nodes[computed_selected_idx as usize].clone();
            let sp = inspected_step.unwrap();
            ui.set_has_selected_node(true);
            ui.set_selected_node(node);

            if let Some(turn) = inspected_turn {
                ui.set_inspector_step_heading(SharedString::from(if vi {
                    format!(
                        "Bước {} · {} ({})",
                        sp.step_number, turn.action_label, turn.time_label
                    )
                } else {
                    format!(
                        "Step {} · {} ({})",
                        sp.step_number, turn.action_label, turn.time_label
                    )
                }));
                ui.set_inspector_step_agent(SharedString::from(turn.slot_name.as_str()));
            } else {
                ui.set_inspector_step_heading(SharedString::from(if vi {
                    format!("Bước {}: {}", sp.step_number, sp.title)
                } else {
                    format!("Step {}: {}", sp.step_number, sp.title)
                }));
                ui.set_inspector_step_agent(SharedString::from(sp.latest_actor.as_str()));
            }

            ui.set_inspector_step_targets(SharedString::from(if sp.target_paths.is_empty() {
                "—".to_string()
            } else {
                sp.target_paths.join(", ")
            }));

            let impact_with_history = if sp.needs_reverify && !sp.prior_acceptance_note.is_empty() {
                format!("{}\n{}", sp.impact_summary, sp.prior_acceptance_note)
            } else {
                sp.impact_summary.clone()
            };
            ui.set_inspector_readiness_summary(SharedString::from(impact_with_history));
            ui.set_inspector_readiness_tone(SharedString::from(sp.status_tone.as_str()));
            ui.set_inspector_readiness_blocker(SharedString::from(sp.action_needed.as_str()));

            // Flowcard Scope Expansion projection (shared DTO source of truth)
            if let Some(ref se) = sp.scope_expansion {
                let current_items: Vec<ScopePathItemModel> = se
                    .current_paths
                    .iter()
                    .map(|p| ScopePathItemModel {
                        path: SharedString::from(p.as_str()),
                        is_added: false,
                    })
                    .collect();
                let evidence_ref_label = se
                    .evidence_refs
                    .iter()
                    .map(|r| r.display_label.as_str())
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("\n");
                let live_base_csv = se.current_paths.join("\n");
                let modal_open_now = ui.get_scope_modal_open();
                let prev_se = ui.get_scope_expansion();
                let same_modal_target = modal_open_now
                    && prev_se.task_id.as_str() == sp.task_id.as_str()
                    && prev_se.approval_id.as_str() == se.approval_id.as_str();

                if same_modal_target {
                    let frozen_now = ui.get_scope_modal_frozen_base_paths_csv();
                    if !frozen_now.is_empty() && frozen_now.as_str() != live_base_csv.as_str() {
                        // Live scope drift while modal is open: refresh diff in-place & require re-confirm!
                        ui.set_scope_modal_drift_detected(true);
                        ui.set_scope_modal_frozen_base_paths_csv(SharedString::from(
                            live_base_csv.as_str(),
                        ));
                    }
                } else {
                    // Populate candidate toggle list (pre-selected when single/prefilled; selectable when multi-candidate)
                    let cands_src: &[String] = if !se.candidate_paths.is_empty() {
                        &se.candidate_paths
                    } else {
                        &se.proposed_add_paths
                    };
                    let preselect_all = se.selection_mode != "choose_candidates" || cands_src.len() <= 1;
                    let cand_items: Vec<ScopeCandidateItemModel> = cands_src
                        .iter()
                        .map(|p| {
                            let hint = se
                                .evidence_refs
                                .iter()
                                .find(|r| r.path.eq_ignore_ascii_case(p))
                                .and_then(|r| r.line.map(|l| format!("Bằng chứng tại dòng {}", l)))
                                .unwrap_or_default();
                            ScopeCandidateItemModel {
                                path: SharedString::from(p.as_str()),
                                selected: preselect_all,
                                hint: SharedString::from(hint),
                            }
                        })
                        .collect();
                    let sel_cnt = cand_items.iter().filter(|c| c.selected).count() as i32;
                    ui.set_scope_candidate_items(ModelRc::new(VecModel::from(cand_items)));
                    ui.set_scope_selected_candidate_count(sel_cnt);
                }

                // Compute after_items respecting currently selected candidates when modal is open
                let active_selected_paths: Vec<String> = {
                    let model = ui.get_scope_candidate_items();
                    let mut v = Vec::new();
                    for i in 0..model.row_count() {
                        if let Some(row) = model.row_data(i) {
                            if row.selected {
                                v.push(row.path.to_string());
                            }
                        }
                    }
                    if v.is_empty() && !same_modal_target {
                        se.proposed_add_paths.clone()
                    } else {
                        v
                    }
                };
                let mut dynamic_after_items: Vec<ScopePathItemModel> = current_items.clone();
                for p in &active_selected_paths {
                    if !dynamic_after_items
                        .iter()
                        .any(|e| e.path.as_str().eq_ignore_ascii_case(p))
                    {
                        dynamic_after_items.push(ScopePathItemModel {
                            path: SharedString::from(p.as_str()),
                            is_added: true,
                        });
                    }
                }
                ui.set_scope_current_items(ModelRc::new(VecModel::from(current_items)));
                ui.set_scope_after_items(ModelRc::new(VecModel::from(dynamic_after_items)));
                ui.set_scope_expansion(ScopeExpansionUiModel {
                    has_value: true,
                    approval_id: SharedString::from(se.approval_id.as_str()),
                    task_id: SharedString::from(sp.task_id.as_str()),
                    status: SharedString::from(se.status.as_str()),
                    status_label: SharedString::from(se.status_label.as_str()),
                    status_tone: SharedString::from(se.status_tone.as_str()),
                    source_label: SharedString::from(se.source_label.as_str()),
                    proposer_label: SharedString::from(se.proposer_label.as_str()),
                    detected_step_label: SharedString::from(se.detected_step_label.as_str()),
                    score_badge: SharedString::from(se.score_badge.as_str()),
                    summary: SharedString::from(se.summary.as_str()),
                    passed_summary: SharedString::from(se.passed_summary.as_str()),
                    failure_reason: SharedString::from(se.failure_reason.as_str()),
                    reason: SharedString::from(se.reason.as_str()),
                    evidence_excerpt: SharedString::from(se.evidence_excerpt.as_str()),
                    evidence_ref_label: SharedString::from(evidence_ref_label),
                    selection_mode: SharedString::from(se.selection_mode.as_str()),
                    next_step_note: SharedString::from(se.next_step_note.as_str()),
                    current_paths_text: SharedString::from(se.current_paths.join("\n")),
                    proposed_paths_text: SharedString::from(se.proposed_add_paths.join("\n")),
                    after_paths_text: SharedString::from(se.after_paths.join("\n")),
                    current_count: se.current_paths.len() as i32,
                    proposed_count: se.proposed_add_paths.len() as i32,
                    after_count: se.after_paths.len() as i32,
                    can_approve_da3: se.can_approve_da3,
                    can_run_repair: se.can_run_repair_step,
                    updated_at_label: SharedString::from(se.updated_at_label.as_str()),
                    decision_note: SharedString::from(se.decision_note.as_str()),
                    expected_base_paths_csv: SharedString::from(live_base_csv),
                });
            } else {
                ui.set_scope_expansion(empty_scope_expansion_ui());
                ui.set_scope_current_items(ModelRc::new(VecModel::from(Vec::<ScopePathItemModel>::new())));
                ui.set_scope_after_items(ModelRc::new(VecModel::from(Vec::<ScopePathItemModel>::new())));
                ui.set_scope_candidate_items(ModelRc::new(VecModel::from(Vec::<ScopeCandidateItemModel>::new())));
                ui.set_scope_selected_candidate_count(0);
            }
            let can_manual_scope = !snap.has_any_orchestration_busy()
                && orch.control.active_execution_op_id.is_none()
                && !orch.operations.iter().any(|o| o.state.is_in_flight())
                && !sp.task_id.is_empty();
            ui.set_scope_can_request_manual(can_manual_scope);
        } else {
            ui.set_has_selected_node(false);
            ui.set_selected_node(empty_workflow_node());
            ui.set_inspector_readiness_summary(SharedString::new());
            ui.set_inspector_readiness_tone(SharedString::from("gray"));
            ui.set_inspector_readiness_blocker(SharedString::new());
            ui.set_scope_expansion(empty_scope_expansion_ui());
            ui.set_scope_current_items(ModelRc::new(VecModel::from(Vec::<ScopePathItemModel>::new())));
            ui.set_scope_after_items(ModelRc::new(VecModel::from(Vec::<ScopePathItemModel>::new())));
            ui.set_scope_can_request_manual(false);
        }
        ui.set_workflow_nodes(ModelRc::new(VecModel::from(wf_nodes)));
        ui.set_workflow_edges(ModelRc::new(VecModel::from(wf_edges)));

        // Human-readable contextual action banner (replaces raw HG-01..HG-07 pills!)
        let has_unresolved_unknown_or_hold = orch.operations.iter().any(|o| {
            o.state == OperationState::Unknown
                || (o.state == OperationState::Interrupting && !o.stop_confirmed)
        }) || snap.governance.ownerships.iter().any(|own| {
            matches!(
                own.state,
                OwnershipState::UncertainReconciliationRequired | OwnershipState::Suspended
            )
        });
        let has_reconciled_interrupted = task_ops
            .iter()
            .any(|o| o.state == OperationState::Interrupted && o.stop_confirmed);
        let verified_done = task_ops.iter().any(|o| {
            o.kind == OperationKind::IndependentVerification && o.state == OperationState::Completed
        });
        let hg07_missing_approval = orch.last_handover_eval.as_ref().is_some_and(|ev| {
            ev.gates.iter().any(|g| {
                g.gate_id == "HG-07"
                    && !g.passed
                    && (g.detail.contains("Waiting for Approval")
                        || g.detail.contains("ApprovalRequired")
                        || g.detail.contains("No active scoped approval")
                        || g.detail.contains("Request approval"))
            })
        });
        let has_active_task_write_grant = snap.governance.approvals.iter().any(|ap| {
            ap.is_active_grant()
                && ap.action_kind == "write_workspace_source"
                && ap.target_slot_id == task.executor_slot.id_str()
                && (ap.task_id.is_empty() || ap.task_id == task.task_id)
        });
        let has_pending_write_op = task_ops.iter().any(|o| {
            o.kind.is_write_capable()
                && !matches!(o.state, OperationState::Completed | OperationState::Cancelled)
        });
        let next_pending_op = task_ops
            .iter()
            .find(|o| !matches!(o.state, OperationState::Completed | OperationState::Cancelled));
        let next_slot_disconnected = next_pending_op.is_some_and(|o| {
            snap.slot(o.slot_id).connection_state != SlotConnectionState::Connected
        });

        // Earliest halted operation whose predecessors are all `Completed` (`Stage 3.3 §2.3`)
        let recoverable_head_op = find_recoverable_head_operation(&task_ops);
        if recoverable_head_op.is_some()
            && !has_unresolved_unknown_or_hold
            && !needs_reassessment
            && snap.active_operations() == 0
        {
            ui.set_wf_run_button_label(SharedString::from(if vi {
                "Chạy lại Bước"
            } else {
                "Retry Step"
            }));
        }

        // Selected-step retry button eligibility inside `InspectorPanel` (`Stage 3.3 §2.3.3`)
        let can_retry_selected = selected_op_ref.is_some_and(|sel_op| {
            !has_unresolved_unknown_or_hold
                && !needs_reassessment
                && snap.active_operations() == 0
                && is_operation_recoverable_head(sel_op, &task_ops)
        });
        ui.set_inspector_can_retry_selected_step(can_retry_selected);

        // VCP Local Commit eligibility & recorded commit summary (`Batch B §3.4`)
        let vcp_candidate_id = format!("vcp-{}", task.task_id);
        let vcp_commit_record = snap
            .governance
            .verification_refs
            .iter()
            .find(|r| r.candidate_id == vcp_candidate_id && r.summary.contains("VCP Local Commit "));
        let is_git_workspace = snapshot_workspace_is_git(snap, &task.workspace_path);
        let can_vcp_commit = task.state == TaskState::Completed
            && task.technical_accepted
            && task.user_accepted
            && snap.app_settings.vcp_local_commit_enabled
            && is_git_workspace
            && vcp_commit_record.is_none();
        ui.set_orch_can_vcp_commit(can_vcp_commit);
        ui.set_orch_vcp_commit_summary(SharedString::from(
            vcp_commit_record
                .map(|r| r.summary.as_str())
                .unwrap_or(""),
        ));

        let codex_ready_for_mediation = snap.slot(SlotId::Codex).connection_state
            == SlotConnectionState::Connected
            && snap.slot(SlotId::Codex).operation_state == SlotOperationState::Idle
            && snap.active_operations() == 0;
        let can_accept_existing_targets = !has_unresolved_unknown_or_hold
            && !needs_reassessment
            && snap.active_operations() == 0
            && recoverable_head_op.is_some_and(|(_, op)| {
                matches!(
                    op.kind,
                    OperationKind::ImplementChange | OperationKind::ReviseImplementation
                )
            })
            && !task.target_paths.is_empty()
            && snap.cached_fs.ready_target_task_ids.contains(&task.task_id);
        let can_fast_accept = runtime::can_fast_accept_verified_task(snap, &task.task_id);
        let fast_accept_warn = runtime::fast_accept_unpassed_cases_warning(snap, &task.task_id);
        ui.set_wf_codex_connected_for_mediation(codex_ready_for_mediation);
        ui.set_wf_can_accept_existing_targets(can_accept_existing_targets);
        ui.set_wf_can_fast_accept_verified(can_fast_accept);
        ui.set_wf_fast_accept_has_unpassed_cases(fast_accept_warn.is_some());
        ui.set_wf_fast_accept_warning_note(SharedString::from(
            fast_accept_warn.unwrap_or_default(),
        ));
        let reassessment_budget_label = snap
            .budgets
            .iter()
            .find(|b| b.key == "reassessment")
            .map(|b| format!("{}/{}", b.used, clamp_shared_budget_limit(b.limit)))
            .unwrap_or_else(|| "0/2".to_string());
        ui.set_wf_needs_reassessment(needs_reassessment);
        ui.set_wf_reassessment_budget_label(SharedString::from(reassessment_budget_label.as_str()));

        let failed_or_halted_head_op = recoverable_head_op.filter(|(_, op)| {
            matches!(
                op.state,
                OperationState::Failed | OperationState::Cancelled | OperationState::Blocked
            )
        });

        let active_scope_exp = inspected_step
            .and_then(|sp| sp.scope_expansion.as_ref())
            .or_else(|| {
                shared_group
                    .steps
                    .iter()
                    .find(|s| s.task_id == task.task_id)
                    .and_then(|s| s.scope_expansion.as_ref())
            });

        let (banner_kind, banner_text) = if snap.codex_mediating_permission {
            (
                "codex-mediating".to_string(),
                if !snap.codex_mediating_banner_text.trim().is_empty() {
                    snap.codex_mediating_banner_text.clone()
                } else if vi {
                    "Codex (DA2) đang thẩm định quyền kỹ thuật trong phạm vi dự án (không tốn ngân sách Sửa đổi 5/5)...".to_string()
                } else {
                    "Codex (DA2) evaluating technical permission within workspace scope (zero 5/5 Revision budget burn)...".to_string()
                },
            )
        } else if has_unresolved_unknown_or_hold {
            (
                "unknown".to_string(),
                if vi {
                    "Cần xử lý: Quyền ghi không gian làm việc hoặc thao tác đang ở trạng thái Chưa xác định. Vui lòng đối soát trước khi tiếp tục.".to_string()
                } else {
                    "Action Required: Workspace ownership or an operation is in an Uncertain state. Reconcile before continuing.".to_string()
                },
            )
        } else if let Some(se) = active_scope_exp.filter(|se| se.status == "pending" || se.status == "suggested") {
            (
                "scope-expansion-pending".to_string(),
                if vi {
                    format!(
                        "{}: {} — bấm 'Xem và duyệt {} tệp' để đối chiếu bằng quyền DA3.",
                        se.status_label,
                        se.proposed_add_paths.join(", "),
                        se.proposed_add_paths.len().max(1)
                    )
                } else {
                    format!(
                        "Awaiting DA3 Scope Expansion (+{} file(s)): {} — open Review & Approve.",
                        se.proposed_add_paths.len(),
                        se.proposed_add_paths.join(", ")
                    )
                },
            )
        } else if let Some(se) = active_scope_exp.filter(|se| se.status == "approved") {
            if needs_reassessment {
                let fail_count = task.consecutive_revision_failures.max(1);
                (
                    "reassessment-and-scope-approved".to_string(),
                    if vi {
                        format!(
                            "Đã lưu phạm vi · {} tệp, nhưng {} đang cần Tái đánh giá ({} lần sửa liên tiếp · hạn mức {}). Bấm 'Ghi nhận tái đánh giá' trước rồi mới bấm 'Chạy bước sửa'.",
                            se.current_paths.len(),
                            task.task_id,
                            fail_count,
                            reassessment_budget_label
                        )
                    } else {
                        format!(
                            "Scope saved · {} file(s), but {} requires Reassessment ({} consecutive revisions · budget {}). Confirm Reassessment first, then click 'Run Repair Step'.",
                            se.current_paths.len(),
                            task.task_id,
                            fail_count,
                            reassessment_budget_label
                        )
                    },
                )
            } else {
                (
                    "scope-expansion-approved".to_string(),
                    if vi {
                        format!(
                            "Đã lưu phạm vi · {} tệp. Sẵn sàng chạy bước sửa — bấm 'Chạy bước sửa' để kích hoạt đúng 1 lượt.",
                            se.current_paths.len()
                        )
                    } else {
                        format!(
                            "Scope saved · {} file(s). Click 'Run Repair Step' to dispatch 1 repair turn.",
                            se.current_paths.len()
                        )
                    },
                )
            }
        } else if has_reconciled_interrupted {
            (
                "interrupted".to_string(),
                if vi {
                    format!(
                        "Bước tạm dừng của {} đã được đối soát an toàn. Nhấn Đưa lại vào hàng đợi khi sẵn sàng (không tự chạy lại).",
                        task.task_id
                    )
                } else {
                    format!(
                        "Interrupted step reconciled for {}. Click Re-queue Step when ready (zero auto-replay).",
                        task.task_id
                    )
                },
            )
        } else if needs_reassessment {
            let fail_count = task.consecutive_revision_failures.max(1);
            (
                "reassessment".to_string(),
                match &latest_revision_cause {
                    Some((src_lbl, clean_reason)) => {
                        if vi {
                            format!(
                                "Yêu cầu Tái đánh giá Bắt buộc ({} — {} lần yêu cầu sửa liên tiếp) · Lý do gần nhất ({}): {}",
                                task.task_id, fail_count, src_lbl, clean_reason
                            )
                        } else {
                            format!(
                                "Mandatory Reassessment Required ({} — {} consecutive revision request(s)) · Latest reason ({}): {}",
                                task.task_id, fail_count, src_lbl, clean_reason
                            )
                        }
                    }
                    None => {
                        if vi {
                            format!(
                                "Yêu cầu Tái đánh giá Bắt buộc: {} đã thất bại sửa đổi {} lần liên tiếp. Vui lòng xem lại nguyên nhân gốc trước khi tiếp tục.",
                                task.task_id, fail_count
                            )
                        } else {
                            format!(
                                "Mandatory Reassessment Required: {} hit {} consecutive revision failure(s). Review root cause before retrying.",
                                task.task_id, fail_count
                            )
                        }
                    }
                },
            )
        } else if hg07_missing_approval && has_pending_write_op && !has_active_task_write_grant {
            (
                "write-approval".to_string(),
                if vi {
                    format!(
                        "Cần phê duyệt: {} cần Cấp quyền ghi trên '{}' để thực thi Bước Thực thi.",
                        task.executor_slot.display_name(),
                        task.target_paths.join(", ")
                    )
                } else {
                    format!(
                        "Action Required: {} needs Write Approval on '{}' to proceed with Step 2 (Implement).",
                        task.executor_slot.display_name(),
                        task.target_paths.join(", ")
                    )
                },
            )
        } else if verified_done && !task.technical_accepted && next_pending_op.is_none() {
            (
                "tech-accept".to_string(),
                if vi {
                    format!(
                        "Kiểm chứng Đạt: {} đã sẵn sàng Phê duyệt Kỹ thuật (Bước 1 / 2).",
                        task.task_id
                    )
                } else {
                    format!(
                        "Verification Passed: {} is ready for Technical Acceptance (Step 1 of 2).",
                        task.task_id
                    )
                },
            )
        } else if task.technical_accepted && !task.user_accepted {
            (
                "user-accept".to_string(),
                if vi {
                    format!(
                        "Đã ghi nhận Phê duyệt Kỹ thuật: {} sẵn sàng Nghiệm thu Cuối cùng bởi Người dùng.",
                        task.task_id
                    )
                } else {
                    format!(
                        "Technical Acceptance Recorded: {} is ready for final User Acceptance (Product Authority).",
                        task.task_id
                    )
                },
            )
        } else if can_vcp_commit {
            (
                "vcp-commit".to_string(),
                if vi {
                    format!(
                        "Tác vụ {} Hoàn thành & Đã Kiểm chứng — có thể Bảo toàn Mã (Commit cục bộ VCP) cho các tệp mục tiêu ({}) không đẩy lên remote.",
                        task.task_id,
                        task.target_paths.join(", ")
                    )
                } else {
                    format!(
                        "Task {} Completed & Verified — VCP Local Commit is enabled for scoped target paths ({}) without remote push.",
                        task.task_id,
                        task.target_paths.join(", ")
                    )
                },
            )
        } else if let Some(vrec) = vcp_commit_record {
            ("vcp-committed".to_string(), vrec.summary.clone())
        } else if next_slot_disconnected && failed_or_halted_head_op.is_none() {
            let slot_name = next_pending_op
                .map(|o| o.slot_id.display_name())
                .unwrap_or("Agent");
            (
                "disconnected".to_string(),
                if vi {
                    format!(
                        "Slot chưa kết nối: Vui lòng kết nối {} trong trang Agent để chạy bước tiếp theo.",
                        slot_name
                    )
                } else {
                    format!(
                        "Slot Not Connected: Connect {} in Agents to execute the next step.",
                        slot_name
                    )
                },
            )
        } else if let Some((idx, fop)) = failed_or_halted_head_op {
            let seq = idx + 1;
            let op_short = localized_op_kind_label(fop.kind, vi);
            let slot_name = fop.slot_id.display_name();
            let raw_reason = if !fop.blocker_reason.trim().is_empty() {
                fop.blocker_reason.trim()
            } else if !fop.evidence_summary.trim().is_empty() {
                fop.evidence_summary.trim()
            } else if vi {
                "Bước dừng trước khi hoàn tất"
            } else {
                "Step stopped before completion"
            };
            let clean_reason = localize_handover_blocker(raw_reason, vi);
            let clean_reason = clean_reason.trim_end_matches('.').trim();
            let is_permission_or_zero_change_blocked = fop.state == OperationState::Blocked
                || snap.blocked_tool_requests.contains_key(&fop.operation_id)
                || raw_reason.contains("Chưa ghi nhận thay đổi")
                || raw_reason.contains("No modifications detected")
                || raw_reason.contains("DA2")
                || raw_reason.contains("DA3")
                || raw_reason.contains("permission")
                || raw_reason.contains("quyền");
            if is_permission_or_zero_change_blocked {
                (
                    "blocked-step".to_string(),
                    if vi {
                        format!(
                            "Bước {} ({} · {}) đang tạm dừng: {}. Có thể nhờ Codex (DA2) đánh giá/cấp quyền & chạy lại, tự cấp quyền (DA3), hoặc giữ tệp hiện có nếu đã đạt yêu cầu.",
                            seq, op_short, slot_name, clean_reason
                        )
                    } else {
                        format!(
                            "Step {} ({} · {}) blocked: {}. Ask Codex (DA2) to evaluate & retry, grant scope directly (DA3), or keep existing target files.",
                            seq, op_short, slot_name, clean_reason
                        )
                    },
                )
            } else {
                (
                    "failed-step".to_string(),
                    if vi {
                        format!(
                            "Bước {} ({} · {}) bị dừng: {}. Các bước đã xong trước đó vẫn được giữ nguyên — bạn có thể bấm Chạy lại bước này ngay hoặc kiểm tra lại Slot.",
                            seq, op_short, slot_name, clean_reason
                        )
                    } else {
                        format!(
                            "Step {} ({} · {}) halted: {}. Completed prior steps are preserved — click Retry This Step or inspect Slot.",
                            seq, op_short, slot_name, clean_reason
                        )
                    },
                )
            }
        } else if !shared_group.attention_callout.is_empty() {
            // Another step in the currently viewed workflow group needs attention or re-verification
            // (e.g., user is viewing Step 1 while Step 4 is blocked!).
            // Use `"group-attention"` so the banner button navigates cleanly to Step 4 (`select-node(-2)`)
            // and NEVER fires a reassessment/write-approval mutation against Step 1!
            (
                "group-attention".to_string(),
                shared_group.attention_callout.clone(),
            )
        } else if !ctrl.last_feedback.is_empty() {
            (
                "info".to_string(),
                localize_handover_blocker(&ctrl.last_feedback, vi),
            )
        } else {
            (String::new(), String::new())
        };
        ui.set_wf_banner_kind(SharedString::from(banner_kind));
        ui.set_wf_banner_text(SharedString::from(banner_text));

        if ui.get_auxiliary_tab().as_str() == "operations" && !task_ops.is_empty() {
            let aux_ops: Vec<AuxRowModel> = task_ops
                .iter()
                .map(|o| {
                    let raw_detail = if !o.blocker_reason.is_empty() {
                        o.blocker_reason.as_str()
                    } else if !o.evidence_summary.is_empty() {
                        o.evidence_summary.as_str()
                    } else if vi {
                        "Đang chờ chạy"
                    } else {
                        "Queued"
                    };
                    AuxRowModel {
                        code: SharedString::from(o.operation_id.as_str()),
                        category: SharedString::from(o.slot_id.display_name()),
                        message: SharedString::from(format!(
                            "{} — {}",
                            localized_op_kind_label(o.kind, vi),
                            truncate_single_line_aux(raw_detail, 200)
                        )),
                        status: SharedString::from(
                            o.waiting_reason
                                .map(|w| localized_waiting_reason(w, vi))
                                .unwrap_or_else(|| localized_op_state_label(o.state, vi)),
                        ),
                    }
                })
                .collect();
            ui.set_aux_rows(ModelRc::new(VecModel::from(aux_ops)));
        }
    } else {
        ui.set_workflow_completed_steps(0);
        ui.set_workflow_total_steps(4);
        ui.set_orch_has_active_task(false);
        ui.set_orch_task_state_label(SharedString::from(if vi {
            "Chưa có Quy trình"
        } else {
            "No Active Workflow"
        }));
        ui.set_orch_task_state_tone(SharedString::from("gray"));
        ui.set_orch_task_tech_accepted(false);
        ui.set_orch_task_user_accepted(false);
        ui.set_orch_can_vcp_commit(false);
        ui.set_orch_vcp_commit_summary(SharedString::new());
        ui.set_active_workflow_title(SharedString::from(if vi {
            "Chưa có Quy trình Hoạt động"
        } else {
            "No Active Workflow"
        }));
        ui.set_workflow_nodes(ModelRc::new(VecModel::from(Vec::<WorkflowNodeModel>::new())));
        ui.set_workflow_edges(ModelRc::new(VecModel::from(Vec::<WorkflowEdgeModel>::new())));
        ui.set_has_selected_node(false);
        ui.set_selected_node(empty_workflow_node());
        ui.set_inspector_step_heading(SharedString::from(if vi {
            "Bước đang chọn"
        } else {
            "Selected Step"
        }));
        ui.set_inspector_step_agent(SharedString::from(if vi { "Không có" } else { "None" }));
        ui.set_inspector_step_targets(SharedString::from("—"));
        ui.set_inspector_readiness_summary(SharedString::from(if vi {
            "Chưa chọn tác vụ"
        } else {
            "No task selected"
        }));
        ui.set_inspector_readiness_tone(SharedString::from("gray"));
        ui.set_inspector_readiness_blocker(SharedString::new());
        ui.set_inspector_can_retry_selected_step(false);
        ui.set_wf_codex_connected_for_mediation(false);
        ui.set_wf_can_accept_existing_targets(false);
        ui.set_wf_can_fast_accept_verified(false);
        ui.set_wf_fast_accept_has_unpassed_cases(false);
        ui.set_wf_fast_accept_warning_note(SharedString::new());
        ui.set_wf_banner_kind(SharedString::new());
        ui.set_wf_banner_text(SharedString::new());
        ui.set_wf_needs_reassessment(false);
        ui.set_wf_reassessment_budget_label(SharedString::from("0/2"));
        ui.set_scope_expansion(empty_scope_expansion_ui());
        ui.set_scope_current_items(ModelRc::new(VecModel::from(Vec::<ScopePathItemModel>::new())));
        ui.set_scope_after_items(ModelRc::new(VecModel::from(Vec::<ScopePathItemModel>::new())));
        ui.set_scope_candidate_items(ModelRc::new(VecModel::from(Vec::<ScopeCandidateItemModel>::new())));
        ui.set_scope_selected_candidate_count(0);
        ui.set_scope_can_request_manual(false);
    }
}

fn is_operation_recoverable_head(
    op: &orchestration::RuntimeOperation,
    task_ops: &[&orchestration::RuntimeOperation],
) -> bool {
    op.stop_confirmed
        && matches!(
            op.state,
            OperationState::Failed
                | OperationState::Interrupted
                | OperationState::Blocked
                | OperationState::Cancelled
        )
        && op.depends_on_ops.iter().all(|dep_id| {
            task_ops
                .iter()
                .find(|p| p.operation_id == *dep_id)
                .is_some_and(|p| p.state == OperationState::Completed)
        })
}

fn find_recoverable_head_operation<'a>(
    task_ops: &[&'a orchestration::RuntimeOperation],
) -> Option<(usize, &'a orchestration::RuntimeOperation)> {
    task_ops
        .iter()
        .enumerate()
        .find(|(_, op)| is_operation_recoverable_head(op, task_ops))
        .map(|(i, op)| (i, *op))
}

fn empty_workflow_node() -> WorkflowNodeModel {
    WorkflowNodeModel {
        id: SharedString::new(),
        task_id: SharedString::new(),
        title: SharedString::new(),
        subtitle: SharedString::new(),
        x: 0.0,
        y: 0.0,
        state_kind: SharedString::new(),
        status_label: SharedString::new(),
        status_tone: SharedString::from("gray"),
        agent_slot: SharedString::new(),
        dependencies: SharedString::new(),
        required_gate: SharedString::new(),
        step_objective: SharedString::new(),
        has_outcome: false,
        objective: SharedString::new(),
        routing_badge: SharedString::new(),
        routing_rationale: SharedString::new(),
        evidence_key: SharedString::new(),
        is_translating: false,
        show_translation: true,
        translated_vi: SharedString::new(),
        assembly_badge: SharedString::new(),
        assembly_tone: SharedString::from("gray"),
        is_blind_review: false,
        dispatched_prompt: SharedString::new(),
    }
}

fn empty_scope_expansion_ui() -> ScopeExpansionUiModel {
    ScopeExpansionUiModel {
        has_value: false,
        approval_id: SharedString::new(),
        task_id: SharedString::new(),
        status: SharedString::new(),
        status_label: SharedString::new(),
        status_tone: SharedString::from("gray"),
        source_label: SharedString::new(),
        proposer_label: SharedString::new(),
        detected_step_label: SharedString::new(),
        score_badge: SharedString::new(),
        summary: SharedString::new(),
        passed_summary: SharedString::new(),
        failure_reason: SharedString::new(),
        reason: SharedString::new(),
        evidence_excerpt: SharedString::new(),
        evidence_ref_label: SharedString::new(),
        selection_mode: SharedString::new(),
        next_step_note: SharedString::new(),
        current_paths_text: SharedString::new(),
        proposed_paths_text: SharedString::new(),
        after_paths_text: SharedString::new(),
        current_count: 0,
        proposed_count: 0,
        after_count: 0,
        can_approve_da3: false,
        can_run_repair: false,
        updated_at_label: SharedString::new(),
        decision_note: SharedString::new(),
        expected_base_paths_csv: SharedString::new(),
    }
}

fn empty_artifact_model() -> ArtifactModel {
    ArtifactModel {
        id: SharedString::new(),
        name: SharedString::new(),
        category: SharedString::new(),
        artifact_type: SharedString::new(),
        agent: SharedString::new(),
        slot_index: 0,
        workflow_id: SharedString::new(),
        task_id: SharedString::new(),
        validity: SharedString::new(),
        validity_tone: SharedString::from("gray"),
        location: SharedString::new(),
        preview: SharedString::new(),
    }
}

fn resolve_artifact_validity_tone(raw: &str) -> &'static str {
    let lower = raw.trim().to_ascii_lowercase();
    if lower.contains("vcp")
        || lower.contains("verified")
        || lower.contains("approved")
        || lower.contains("completed")
        || lower.contains("hợp lệ")
        || lower.contains("đã xác minh")
        || lower.contains("chuẩn vcp")
    {
        "green"
    } else if lower.contains("superseded")
        || lower.contains("thay thế")
        || lower.contains("pending")
        || lower.contains("running")
        || lower.contains("queued")
        || lower.contains("waiting")
    {
        "amber"
    } else if lower.contains("failed")
        || lower.contains("rejected")
        || lower.contains("revoked")
        || lower.contains("không hợp lệ")
        || lower.contains("cancelled")
    {
        "red"
    } else {
        "gray"
    }
}

fn artifact_validity_filter_options(vi: bool) -> Vec<DropdownOptionModel> {
    let items: &[(&str, &str, &str)] = if vi {
        &[
            ("All", "Tất cả", "Hiển thị mọi trạng thái hiệu lực"),
            ("Valid", "Hợp lệ", "Đã xác minh / Chuẩn VCP / Đã phê duyệt"),
            ("Superseded", "Đã thay thế", "Bản cũ đã được thay thế hoặc đang chờ"),
            ("Invalid", "Không hợp lệ", "Thất bại, bị từ chối hoặc đã thu hồi"),
            ("Unknown", "Chưa rõ / Đã ghi", "Bản ghi lịch sử chưa đối chiếu xong"),
        ]
    } else {
        &[
            ("All", "All Validity", "Show all validity states"),
            ("Valid", "Valid", "Verified / VCP / Approved"),
            ("Superseded", "Superseded", "Replaced or pending"),
            ("Invalid", "Invalid", "Failed, rejected, or revoked"),
            ("Unknown", "Unknown / Recorded", "Unverified or historical record"),
        ]
    };
    items
        .iter()
        .map(|(id, lbl, sub)| DropdownOptionModel {
            id: SharedString::from(*id),
            label: SharedString::from(*lbl),
            subtitle: SharedString::from(*sub),
            disabled: false,
        })
        .collect()
}

fn artifact_type_filter_options(vi: bool) -> Vec<DropdownOptionModel> {
    let items: &[(&str, &str, &str)] = if vi {
        &[
            ("All", "Tất cả", "Kế hoạch, báo cáo thực thi, kiểm chứng và cấp quyền"),
            ("Plan", "Kế hoạch & Định khung", "Định khung tác vụ và kế hoạch kiến trúc"),
            ("Implementation", "Báo cáo Thực thi", "Tóm tắt chỉnh sửa mã nguồn & ảnh chụp trạng thái"),
            ("Verification", "Báo cáo Kiểm chứng", "Kiểm chứng độc lập & đánh giá kỹ thuật"),
            ("Governance", "Hồ sơ Cấp quyền", "Quyết định phê duyệt ghi, phạm vi & điều kiện"),
        ]
    } else {
        &[
            ("All", "All Work Products", "Plans, implementation notes, verifications, approvals"),
            ("Plan", "Plans & Framing", "Task framing and architectural plans"),
            ("Implementation", "Implementation Reports", "Workspace modification summaries & snapshots"),
            ("Verification", "Verification Reports", "Independent verification & technical review"),
            ("Governance", "Governance Approvals", "Write-access grants, conditions & decisions"),
        ]
    };
    items
        .iter()
        .map(|(id, label, sub)| DropdownOptionModel {
            id: SharedString::from(*id),
            label: SharedString::from(*label),
            subtitle: SharedString::from(*sub),
            disabled: false,
        })
        .collect()
}

/// Builds 100% real work products from persisted runtime orchestration & governance records,
/// filtered strictly by the active `Project ▾` (`DEF-P55-02`).
/// Zero fake `DEMO_ARTIFACTS` or `sample://` entries are ever emitted!
fn build_live_artifacts(
    snap: &RuntimeSnapshot,
    selected_project_name: &str,
    task_filter: &str,
    type_filter: &str,
    search: &str,
) -> Vec<ArtifactModel> {
    let vi = is_vi(snap);
    let mut all: Vec<ArtifactModel> = Vec::new();
    let mut registered_op_ids: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut registered_vcp_tasks: std::collections::HashSet<String> =
        std::collections::HashSet::new();

    // 1. Hydrate durable SQLite `artifacts_registry` records first (`Stage 2 Deliverable 3`, `X.8`)
    for reg in &snap.artifacts_registry {
        if !project_matches(&reg.project_id, selected_project_name) {
            continue;
        }
        if !reg.operation_id.is_empty() {
            registered_op_ids.insert(reg.operation_id.clone());
        }
        if reg.artifact_type == "vcp_commit" && !reg.task_id.is_empty() {
            registered_vcp_tasks.insert(reg.task_id.clone());
        }
        let slot_id = slot_id_from_str(&reg.producer_slot);
        let type_label = match (reg.artifact_type.as_str(), vi) {
            ("plan", true) => "Kế hoạch Điều phối",
            ("plan", false) => "Workflow Plan",
            ("research", true) => "Báo cáo Khảo sát",
            ("research", false) => "Research & Survey Report",
            ("implementation", true) => "Báo cáo Thực thi",
            ("implementation", false) => "Implementation Report",
            ("verification", true) => "Kiểm chứng Độc lập",
            ("verification", false) => "Independent Verification Report",
            ("review", true) => "Đánh giá Kỹ thuật (Codex)",
            ("review", false) => "Codex Technical Review",
            ("vcp_commit", true) => "Hồ sơ Commit cục bộ VCP",
            ("vcp_commit", false) => "VCP Local Git Commit Record",
            (other, _) => other,
        };
        let validity_label = match (reg.validity_status.as_str(), vi) {
            ("Verified", true) => "Đã xác minh",
            ("VCP Verified", true) => "Chuẩn VCP",
            ("Superseded", true) => "Đã thay thế (Superseded)",
            ("Recorded", true) => "Đã ghi nhận",
            (other, _) => other,
        };
        let hash_header = if reg.content_hash.is_empty() {
            String::new()
        } else {
            format!("SHA-256: {}\n\n", reg.content_hash)
        };
        all.push(ArtifactModel {
            id: SharedString::from(reg.artifact_id.as_str()),
            name: SharedString::from(reg.title.as_str()),
            category: SharedString::from(reg.category.as_str()),
            artifact_type: SharedString::from(type_label),
            agent: SharedString::from(slot_id.display_name()),
            slot_index: slot_id.as_index() as i32,
            workflow_id: SharedString::from(if reg.task_id.is_empty() {
                reg.project_id.as_str()
            } else {
                reg.task_id.as_str()
            }),
            task_id: SharedString::from(reg.task_id.as_str()),
            validity: SharedString::from(validity_label),
            validity_tone: SharedString::from(resolve_artifact_validity_tone(&reg.validity_status)),
            location: SharedString::from(reg.location_ref.as_str()),
            preview: SharedString::from(format!("{}{}", hash_header, reg.summary_md)),
        });
    }

    for op in &snap.orchestration.operations {
        if registered_op_ids.contains(&op.operation_id) {
            continue;
        }
        let has_output = op.state == OperationState::Completed
            || !op.evidence_summary.is_empty()
            || !op.post_snapshot_json.is_empty();
        if !has_output {
            continue;
        }
        let task = snap
            .orchestration
            .tasks
            .iter()
            .find(|t| t.task_id == op.task_id);
        if let Some(t) = task {
            if !project_matches(&t.project_id, selected_project_name) {
                continue;
            }
        } else if !selected_project_name.is_empty() {
            continue;
        }
        let task_title = task
            .map(|t| t.title.as_str())
            .unwrap_or(if vi { "Tác vụ Điều phối" } else { "Orchestrated Task" });
        let (category, artifact_type) = match op.kind {
            OperationKind::FrameTaskPrompt | OperationKind::SurveyOrResearch => (
                "Plan",
                if vi { "Kế hoạch & Khảo sát" } else { "Task Framing & Plan" },
            ),
            OperationKind::ImplementChange | OperationKind::ReviseImplementation => (
                "Implementation",
                if vi { "Báo cáo Thực thi" } else { "Implementation Report" },
            ),
            OperationKind::IndependentVerification | OperationKind::TechnicalReview => (
                "Verification",
                if vi {
                    "Báo cáo Kiểm chứng & Đánh giá"
                } else {
                    "Verification & Review Report"
                },
            ),
        };
        let mut preview_parts: Vec<String> = Vec::new();
        preview_parts.push(if vi {
            format!(
                "Tác vụ: {} — {}\nThao tác: {} ({})\nAgent: {} ({})\nĐịnh tuyến: {} · Model: {} · Suy luận: {}\nTrạng thái: {}",
                op.task_id,
                task_title,
                op.operation_id,
                localized_op_kind_label(op.kind, true),
                op.slot_id.display_name(),
                localized_role_label(op.role, true),
                op.complexity_level,
                if op.target_model.is_empty() { "native" } else { op.target_model.as_str() },
                if op.target_effort.is_empty() { "native" } else { op.target_effort.as_str() },
                localized_op_state_label(op.state, true)
            )
        } else {
            format!(
                "Task: {} — {}\nOperation: {} ({})\nAgent: {} ({})\nRouting: {} · Model: {} · Effort: {}\nStatus: {}",
                op.task_id,
                task_title,
                op.operation_id,
                op.kind.label(),
                op.slot_id.display_name(),
                op.role.label(),
                op.complexity_level,
                if op.target_model.is_empty() { "native" } else { op.target_model.as_str() },
                if op.target_effort.is_empty() { "native" } else { op.target_effort.as_str() },
                op.state.label()
            )
        });
        if !op.evidence_summary.is_empty() {
            preview_parts.push(format!(
                "{}:\n{}",
                if vi { "Bằng chứng / Kết quả" } else { "Evidence / Output" },
                op.evidence_summary
            ));
        }
        if !op.blocker_reason.is_empty() {
            preview_parts.push(format!(
                "{}:\n{}",
                if vi { "Nguyên nhân chặn" } else { "Blocker" },
                op.blocker_reason
            ));
        }
        if !op.post_snapshot_json.is_empty() {
            preview_parts.push(format!("Workspace Snapshot:\n{}", op.post_snapshot_json));
        }
        all.push(ArtifactModel {
            id: SharedString::from(op.operation_id.as_str()),
            name: SharedString::from(format!(
                "{} — {}",
                localized_op_kind_short(op.kind, vi),
                task_title
            )),
            category: SharedString::from(category),
            artifact_type: SharedString::from(artifact_type),
            agent: SharedString::from(op.slot_id.display_name()),
            slot_index: op.slot_id.as_index() as i32,
            workflow_id: SharedString::from(op.task_id.as_str()),
            task_id: SharedString::from(op.task_id.as_str()),
            validity: SharedString::from(if op.state == OperationState::Completed {
                if vi { "Đã xác minh" } else { "Verified" }
            } else {
                localized_op_state_label(op.state, vi)
            }),
            validity_tone: SharedString::from(if op.state == OperationState::Completed {
                "green"
            } else {
                resolve_artifact_validity_tone(op.state.label())
            }),
            location: SharedString::from(
                task.map(|t| t.workspace_path.as_str())
                    .unwrap_or("Local Workspace"),
            ),
            preview: SharedString::from(preview_parts.join("\n\n")),
        });
    }

    for ap in &snap.governance.approvals {
        if !project_matches(&ap.project_id, selected_project_name) {
            continue;
        }
        let slot_id = slot_id_from_str(&ap.target_slot_id);
        let task_ref = if ap.task_id.is_empty() {
            "Workspace Policy"
        } else {
            ap.task_id.as_str()
        };
        let preview = format!(
            "Approval ID: {}\nAction: {}\nTarget Slot: {}\nTask: {}\nScope: {}\nStatus: {}\nDecided By: {}\nReason: {}\nConditions: {}",
            ap.approval_id,
            ap.action_kind,
            slot_id.display_name(),
            task_ref,
            ap.scope.label(),
            ap.status.label(),
            if ap.granted_by.is_empty() { "Pending" } else { ap.granted_by.as_str() },
            ap.requested_reason,
            ap.conditions_summary()
        );
        all.push(ArtifactModel {
            id: SharedString::from(ap.approval_id.as_str()),
            name: SharedString::from(format!(
                "Write Policy: {} ({})",
                slot_id.display_name(),
                ap.status.label()
            )),
            category: SharedString::from("Governance"),
            artifact_type: SharedString::from("Governance Approval Record"),
            agent: SharedString::from(slot_id.display_name()),
            slot_index: slot_id.as_index() as i32,
            workflow_id: SharedString::from(task_ref),
            task_id: SharedString::from(ap.task_id.as_str()),
            validity: SharedString::from(ap.status.label()),
            validity_tone: SharedString::from(resolve_artifact_validity_tone(ap.status.label())),
            location: SharedString::from(ap.workspace_path.as_str()),
            preview: SharedString::from(preview),
        });
    }

    for vref in &snap.governance.verification_refs {
        let task_id_guess = vref
            .candidate_id
            .strip_prefix("vcp-")
            .unwrap_or(vref.candidate_id.as_str());
        let task_opt = snap
            .orchestration
            .tasks
            .iter()
            .find(|t| t.task_id == task_id_guess);
        if let Some(t) = task_opt {
            if !project_matches(&t.project_id, selected_project_name) {
                continue;
            }
        } else if !selected_project_name.is_empty() {
            continue;
        }
        let author_slot = slot_id_from_str(&vref.author_slot);
        let verifier_slot = slot_id_from_str(&vref.verifier_slot);
        let is_commit_rec = vref.summary.contains("VCP Local Commit ");
        if is_commit_rec && registered_vcp_tasks.contains(task_id_guess) {
            continue;
        }
        let preview = format!(
            "Verification Ref: {}\nCandidate: {}\nAuthor: {}\nIndependent Verifier: {}\nCodex Technical Acceptance: {}\nWorkspace: {}\n\nSummary:\n{}",
            vref.ref_id,
            vref.candidate_id,
            author_slot.display_name(),
            verifier_slot.display_name(),
            if vref.codex_accepted { "Approved" } else { "Pending" },
            vref.workspace_path,
            vref.summary
        );
        all.push(ArtifactModel {
            id: SharedString::from(vref.ref_id.as_str()),
            name: SharedString::from(if is_commit_rec {
                format!("VCP Local Commit — {}", task_id_guess)
            } else {
                format!("VCP Verification Evidence — {}", task_id_guess)
            }),
            category: SharedString::from("Verification"),
            artifact_type: SharedString::from(if is_commit_rec {
                "VCP Local Git Commit Record"
            } else {
                "VCP Verification Evidence"
            }),
            agent: SharedString::from(verifier_slot.display_name()),
            slot_index: verifier_slot.as_index() as i32,
            workflow_id: SharedString::from(task_id_guess),
            task_id: SharedString::from(task_id_guess),
            validity: SharedString::from(if vref.vcp_eligible { "VCP Verified" } else { "Recorded" }),
            validity_tone: SharedString::from(if vref.vcp_eligible { "green" } else { "gray" }),
            location: SharedString::from(vref.workspace_path.as_str()),
            preview: SharedString::from(preview),
        });
    }

    let q = search.trim().to_ascii_lowercase();
    all.into_iter()
        .filter(|a| {
            let task_ok = task_filter.is_empty() || a.task_id.as_str() == task_filter;
            let type_ok = type_filter == "All" || a.category.as_str() == type_filter;
            let q_ok = q.is_empty()
                || a.name.as_str().to_ascii_lowercase().contains(&q)
                || a.agent.as_str().to_ascii_lowercase().contains(&q)
                || a.task_id.as_str().to_ascii_lowercase().contains(&q)
                || a.artifact_type.as_str().to_ascii_lowercase().contains(&q);
            task_ok && type_ok && q_ok
        })
        .collect()
}

fn sync_window_projection(
    ui: &MainWindow,
    state: &UiShellState,
    snap: &RuntimeSnapshot,
    picker_state: &Arc<Mutex<PickerUiState>>,
    md_cache: &Arc<Mutex<MarkdownRenderCache>>,
    db_path_str: &str,
) {
    let vi = is_vi(snap);
    ui.global::<I18n>().set_vi(vi);
    let (sel_proj_idx, proj) = selected_project_from_snap(snap);

    ui.set_active_page(state.page.as_index());
    ui.set_registered_projects(ModelRc::new(VecModel::from(project_sidebar_models(snap))));
    ui.set_project_options(ModelRc::new(VecModel::from(project_dropdown_options(snap))));
    ui.set_selected_project_index(sel_proj_idx as i32);
    ui.set_selected_project_name(SharedString::from(proj.name.as_str()));
    ui.set_selected_project_path(SharedString::from(proj.workspace_path.as_str()));
    ui.set_inspector_collapsed(state.inspector_collapsed);
    ui.set_auxiliary_open(state.auxiliary_open);
    ui.set_auxiliary_tab(SharedString::from(state.auxiliary_tab));
    if state.auxiliary_tab == "events" {
        ui.set_aux_rows(map_runtime_event_rows(snap));
    } else {
        ui.set_aux_rows(map_aux_rows(state.auxiliary_tab, vi));
    }

    ui.set_interaction_is_group_chat(state.interaction_group_chat);
    ui.set_interaction_target_index(state.interaction_target_index as i32);
    ui.set_selected_agent_index(state.selected_agent_index as i32);
    ui.set_selected_node_index(state.selected_node_index);

    // Live Artifacts filter dropdowns + real work products (filtered by active Project, zero sample:// rows!)
    let project_tasks: Vec<&orchestration::OrchestratedTask> = snap
        .orchestration
        .tasks
        .iter()
        .filter(|t| project_matches(&t.project_id, &proj.name))
        .collect();
    let all_tasks_lbl = if vi {
        format!("Tất cả ({})", project_tasks.len())
    } else {
        format!("All ({})", project_tasks.len())
    };
    let mut art_task_opts = vec![DropdownOptionModel {
        id: SharedString::from(""),
        label: SharedString::from(all_tasks_lbl.as_str()),
        subtitle: SharedString::from(if vi {
            "Hiển thị sản phẩm của mọi tác vụ trong dự án này"
        } else {
            "Show work products across all tasks in this project"
        }),
        disabled: false,
    }];
    for t in &project_tasks {
        art_task_opts.push(DropdownOptionModel {
            id: SharedString::from(t.task_id.as_str()),
            label: SharedString::from(format!("{}: {}", t.task_id, t.title)),
            subtitle: SharedString::from(localized_task_state_label(t.state, vi)),
            disabled: false,
        });
    }
    let art_task_idx = art_task_opts
        .iter()
        .position(|o| o.id.as_str() == state.artifact_filter_task_id.as_str())
        .unwrap_or(0);
    let art_task_label = art_task_opts
        .get(art_task_idx)
        .map(|o| o.label.clone())
        .unwrap_or_else(|| SharedString::from(all_tasks_lbl.as_str()));
    ui.set_art_task_filter_options(ModelRc::new(VecModel::from(art_task_opts)));
    ui.set_art_selected_task_filter_index(art_task_idx as i32);
    ui.set_art_selected_task_filter_label(art_task_label);

    let art_type_opts = artifact_type_filter_options(vi);
    let art_type_idx = art_type_opts
        .iter()
        .position(|o| o.id.as_str() == state.artifact_filter_category)
        .unwrap_or(0);
    let art_type_label = art_type_opts
        .get(art_type_idx)
        .map(|o| o.label.clone())
        .unwrap_or_else(|| {
            SharedString::from(if vi {
                "Tất cả"
            } else {
                "All"
            })
        });
    ui.set_art_type_filter_options(ModelRc::new(VecModel::from(art_type_opts)));
    ui.set_art_selected_type_filter_index(art_type_idx as i32);
    ui.set_art_selected_type_filter_label(art_type_label);

    let art_validity_opts = artifact_validity_filter_options(vi);
    let art_val_idx = art_validity_opts
        .iter()
        .position(|o| o.id.as_str() == state.artifact_filter_validity)
        .unwrap_or(0);
    let art_val_label = art_validity_opts
        .get(art_val_idx)
        .map(|o| o.label.clone())
        .unwrap_or_else(|| SharedString::from(if vi { "Tất cả" } else { "All" }));
    ui.set_art_validity_filter_options(ModelRc::new(VecModel::from(art_validity_opts)));
    ui.set_art_selected_validity_filter_index(art_val_idx as i32);
    ui.set_art_selected_validity_filter_label(art_val_label);

    let arts_raw = build_live_artifacts(
        snap,
        &proj.name,
        &state.artifact_filter_task_id,
        state.artifact_filter_category,
        &state.artifact_search_query,
    );
    let arts: Vec<ArtifactModel> = arts_raw
        .into_iter()
        .filter(|a| match state.artifact_filter_validity {
            "Valid" => a.validity_tone.as_str() == "green",
            "Superseded" => a.validity_tone.as_str() == "amber",
            "Invalid" => a.validity_tone.as_str() == "red",
            "Unknown" => a.validity_tone.as_str() == "gray",
            _ => true,
        })
        .collect();
    let has_art = !arts.is_empty();
    let art_idx = if arts.is_empty() {
        0
    } else {
        state.selected_artifact_index.min(arts.len() - 1)
    };
    let selected_art = arts
        .get(art_idx)
        .cloned()
        .unwrap_or_else(empty_artifact_model);
    let sel_art_blocks = if has_art {
        map_md_blocks(&crate::markdown::parse_markdown_blocks(selected_art.preview.as_str()))
    } else {
        ModelRc::new(VecModel::from(Vec::<MdBlockModel>::new()))
    };
    ui.set_artifacts(ModelRc::new(VecModel::from(arts)));
    ui.set_has_selected_artifact(has_art);
    ui.set_selected_artifact_index(art_idx as i32);
    ui.set_selected_artifact(selected_art);
    ui.set_selected_artifact_blocks(sel_art_blocks);

    ui.set_selected_settings_category(state.selected_settings_category as i32);

    sync_runtime_projection(ui, snap, picker_state, md_cache, db_path_str);
}

fn current_workspace(rt: &RuntimeManager) -> String {
    current_workspace_from_snap(&rt.snapshot())
}

fn main() -> Result<(), slint::PlatformError> {
    let ui = MainWindow::new()?;
    let state = Rc::new(RefCell::new(UiShellState::default()));
    let picker_state = Arc::new(Mutex::new(PickerUiState::default()));
    let md_cache = Arc::new(Mutex::new(MarkdownRenderCache::default()));
    let draft_store = Rc::new(RefCell::new(SlotDraftStore::default()));
    let ui_sync_queue = Arc::new(CoalescedUiSyncQueue::new());

    let store = StateStore::open_default().expect("Failed initializing Bridge V2 SQLite store");
    let store_for_mobile = store.clone();
    let db_path_str: Arc<String> = Arc::new(store.db_path().to_string_lossy().to_string());

    let ui_weak_runtime = ui.as_weak();
    let picker_runtime = Arc::clone(&picker_state);
    let md_runtime = Arc::clone(&md_cache);
    let db_path_runtime = Arc::clone(&db_path_str);
    let queue_runtime = Arc::clone(&ui_sync_queue);
    let runtime = Arc::new(
        RuntimeManager::new(
            store,
            Arc::new(move |snap| {
                if !queue_runtime.push_snapshot(snap) {
                    return;
                }
                let weak = ui_weak_runtime.clone();
                let pk = Arc::clone(&picker_runtime);
                let md = Arc::clone(&md_runtime);
                let dbp = Arc::clone(&db_path_runtime);
                let q = Arc::clone(&queue_runtime);
                let _ = slint::invoke_from_event_loop(move || {
                    let (snap_opt, events) = q.drain_frame();
                    if let (Some(ui), Some(queued_snap)) = (weak.upgrade(), snap_opt) {
                        // Always project the freshest runtime snapshot on the UI thread so an earlier
                        // queued Windows frame can never regress a newer displayed workflow state (`M2A-F1-R1`).
                        let fresh_snap = q
                            .runtime_ref
                            .get()
                            .map(|rt| rt.snapshot())
                            .unwrap_or(queued_snap);
                        sync_runtime_projection(&ui, &fresh_snap, &pk, &md, &dbp);
                        record_and_enqueue_notifications(
                            &dbp,
                            &fresh_snap.app_settings,
                            &events,
                            &ui,
                        );
                    }
                });
            }),
        )
        .expect("Failed initializing Tokio runtime manager"),
    );
    ui_sync_queue.bind_runtime(Arc::clone(&runtime));

    let initial_snap = runtime.snapshot();
    let mobile_ctrl = mobile_sync::MobileSyncController::new(
        Arc::clone(&runtime),
        store_for_mobile,
        (*db_path_str).clone(),
    );
    {
        let ui_w = ui.as_weak();
        let rt_w = Arc::clone(&runtime);
        let pk_w = Arc::clone(&picker_state);
        let md_w = Arc::clone(&md_cache);
        let dbp_w = Arc::clone(&db_path_str);
        mobile_ctrl.set_on_ui_refresh(Arc::new(move || {
            let weak = ui_w.clone();
            let rt_c = Arc::clone(&rt_w);
            let pk_c = Arc::clone(&pk_w);
            let md_c = Arc::clone(&md_w);
            let dbp_c = Arc::clone(&dbp_w);
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak.upgrade() {
                    let snap = rt_c.snapshot();
                    sync_runtime_projection(&ui, &snap, &pk_c, &md_c, &dbp_c);
                }
            });
        }));
    }
    let _ = MOBILE_SYNC_CTRL.set(Arc::clone(&mobile_ctrl));
    {
        let ui_w = ui.as_weak();
        let rt_w = Arc::clone(&runtime);
        let pk_w = Arc::clone(&picker_state);
        let md_w = Arc::clone(&md_cache);
        let dbp_w = Arc::clone(&db_path_str);
        let mc_w = Arc::clone(&mobile_ctrl);
        let q_w = Arc::clone(&ui_sync_queue);
        mobile_sync::dto::set_disk_sha_completed_listener(Arc::new(move || {
            // Serialize MobileSync projection refresh with `push_snapshot` via `sync_order_lock`
            // so a background disk-SHA callback can NEVER overwrite a newer workflow state (`M2A-F1-R1`).
            let _ = q_w.refresh_mobile_projection_serialized(|| rt_w.snapshot(), Some(&mc_w));
            let weak = ui_w.clone();
            let rt_ui = Arc::clone(&rt_w);
            let pk_c = Arc::clone(&pk_w);
            let md_c = Arc::clone(&md_w);
            let dbp_c = Arc::clone(&dbp_w);
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ui) = weak.upgrade() {
                    // Always read the latest runtime snapshot ON the UI thread (`M2A-F1-R1`).
                    let fresh_snap = rt_ui.snapshot();
                    sync_runtime_projection(&ui, &fresh_snap, &pk_c, &md_c, &dbp_c);
                }
            });
        }));
    }
    ui_sync_queue.seed_from_snapshot(&initial_snap);
    sync_notification_center_ui(&ui, &initial_snap.app_settings, &db_path_str);
    ui.set_settings_categories(map_settings_categories(is_vi(&initial_snap)));
    {
        let mut s = state.borrow_mut();
        s.page = match initial_snap.app_settings.startup_behavior.as_str() {
            "interaction" => AppPage::Interaction,
            "workflows" => AppPage::Workflows,
            _ => AppPage::from_index(initial_snap.app_settings.last_active_page),
        };
        if initial_snap.app_settings.auto_save_layout {
            s.inspector_collapsed = initial_snap.app_settings.inspector_collapsed;
        }
        s.selected_project_index = selected_project_from_snap(&initial_snap).0;
    }
    sync_settings_tunable_text_inputs(&ui, &initial_snap);
    sync_window_projection(
        &ui,
        &state.borrow(),
        &initial_snap,
        &picker_state,
        &md_cache,
        &db_path_str,
    );

    // Non-blocking startup runtime detection (Codex & AGY) — NEVER auto-dispatches AI requests!
    runtime.detect_runtimes(current_workspace(&runtime));

    // Shell Navigation Callbacks
    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_navigate(move |page_idx| {
            let mut s = st.borrow_mut();
            s.page = AppPage::from_index(page_idx);
            rt.save_ui_layout_pref_async("last_active_page", &s.page.as_index().to_string());
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_link_feedback(SharedString::new());
                let snap_now = rt.snapshot();
                if s.page == AppPage::Settings {
                    set_last_settings_clamp_notice(String::new());
                    sync_settings_tunable_text_inputs(&ui, &snap_now);
                }
                sync_window_projection(&ui, &s, &snap_now, &pk, &md, &dbp);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_open_agents_page(move || {
            let mut s = st.borrow_mut();
            s.page = AppPage::Agents;
            s.selected_agent_index = s.interaction_target_index;
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_expanded_editor_open(false);
                sync_window_projection(&ui, &s, &rt.snapshot(), &pk, &md, &dbp);
            }
        });
    }

    // "Go to Interaction" navigation handoff from Agents page (selects that slot, preserves per-slot drafts, ZERO AI calls!)
    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let drafts = Rc::clone(&draft_store);
        let dbp = Arc::clone(&db_path_str);
        ui.on_go_to_interaction(move |slot_idx| {
            let snap = rt.snapshot();
            let mut s = st.borrow_mut();
            let prev_slot = SlotId::from_index(s.interaction_target_index as i32);
            let next_slot = SlotId::from_index(slot_idx);
            s.page = AppPage::Interaction;
            s.interaction_group_chat = false;
            s.interaction_target_index = next_slot.as_index();
            if let Some(ui) = ui_weak.upgrade() {
                let prev_sid = slot_bound_session_key(snap.slot(prev_slot));
                drafts
                    .borrow_mut()
                    .set(prev_slot, prev_sid, ui.get_interaction_draft().to_string());
                let next_sid = slot_bound_session_key(snap.slot(next_slot));
                let next_draft = drafts.borrow().get(next_slot, next_sid);
                ui.set_expanded_editor_open(false);
                ui.set_link_feedback(SharedString::new());
                ui.set_interaction_focus_plan_uid(SharedString::new());
                ui.set_interaction_draft(SharedString::from(next_draft));
                sync_window_projection(&ui, &s, &snap, &pk, &md, &dbp);
            }
        });
    }

    // Real Project Selection + Add/Remove Project Registry (`X.7`)
    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_select_project(move |idx, proj_id| {
            let snap_before = rt.snapshot();
            let resolved_id = if !proj_id.trim().is_empty() {
                proj_id.trim().to_string()
            } else if idx >= 0 && (idx as usize) < snap_before.registered_projects.len() {
                snap_before.registered_projects[idx as usize].project_id.clone()
            } else {
                String::new()
            };
            let switch_err = if !resolved_id.is_empty() {
                rt.select_registered_project(&resolved_id).err()
            } else {
                None
            };
            let snap_after = rt.snapshot();
            let mut s = st.borrow_mut();
            s.selected_project_index = selected_project_from_snap(&snap_after).0;
            if switch_err.is_none() {
                s.selected_node_index = -1;
                s.selected_artifact_index = 0;
                s.artifact_filter_task_id.clear();
            }
            if let Some(ui) = ui_weak.upgrade() {
                sync_window_projection(&ui, &s, &snap_after, &pk, &md, &dbp);
                if let Some(err_msg) = switch_err {
                    ui.set_interaction_error_text(SharedString::from(err_msg.as_str()));
                    ui.set_settings_feedback(SharedString::from(err_msg.as_str()));
                    ui.set_wf_banner_kind(SharedString::from("error"));
                    ui.set_wf_banner_text(SharedString::from(err_msg));
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        ui.on_open_add_project_modal(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let def_ws = rt.snapshot().app_settings.default_workspace_path;
                ui.set_add_project_name(SharedString::new());
                ui.set_add_project_path(SharedString::new());
                ui.set_add_project_detected_status(SharedString::new());
                ui.set_add_project_browsing(false);
                ui.set_add_project_error(SharedString::new());
                let _ = def_ws;
                ui.set_add_project_modal_open(true);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_close_add_project_modal(move || {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_add_project_browsing(false);
                ui.set_add_project_modal_open(false);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_add_project_path_edited(move |raw_path| {
            if let Some(ui) = ui_weak.upgrade() {
                let trimmed = raw_path.trim();
                if trimmed.is_empty() {
                    ui.set_add_project_detected_status(SharedString::new());
                } else {
                    ui.set_add_project_detected_status(SharedString::from(
                        inspect_project_workspace_status(trimmed),
                    ));
                }
                ui.set_add_project_error(SharedString::new());
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        ui.on_browse_add_project_folder(move || {
            let init_dir = if let Some(ui) = ui_weak.upgrade() {
                let cur = ui.get_add_project_path().to_string();
                if !cur.trim().is_empty() {
                    cur
                } else {
                    rt.snapshot().app_settings.default_workspace_path
                }
            } else {
                return;
            };
            let weak_cb = ui_weak.clone();
            rt.spawn_folder_browser(init_dir, move |picked| {
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = weak_cb.upgrade() {
                        if let Some(folder) = picked {
                            let status = inspect_project_workspace_status(&folder);
                            if ui.get_add_project_name().as_str().trim().is_empty() {
                                if let Some(base) = std::path::Path::new(&folder)
                                    .file_name()
                                    .map(|n| n.to_string_lossy().to_string())
                                    .filter(|s| !s.trim().is_empty())
                                {
                                    ui.set_add_project_name(SharedString::from(base));
                                }
                            }
                            ui.set_add_project_path(SharedString::from(folder));
                            ui.set_add_project_detected_status(SharedString::from(status));
                            ui.set_add_project_error(SharedString::new());
                        }
                    }
                });
            });
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_confirm_add_project(move |name, path| {
            let name_str = name.to_string();
            let path_str = path.to_string();
            let weak_cb = ui_weak.clone();
            let st_cb = Rc::clone(&st);
            let rt_cb = Arc::clone(&rt);
            let pk_cb = Arc::clone(&pk);
            let md_cb = Arc::clone(&md);
            let dbp_cb = Arc::clone(&dbp);
            let st_ptr = &st_cb as *const _;
            let _ = st_ptr;
            // Note: `Rc` lives on the UI thread; only capture `Send` handles inside `spawn_settings_blocking_job`,
            // and look up `st` inside `slint::invoke_from_event_loop`!
            let _ = st_cb;
            let weak_err = ui_weak.clone();
            let spawn_res = rt.spawn_settings_blocking_job(
                "registering_project",
                move |rt_w| rt_w.register_project(&name_str, &path_str, true),
                move |res| {
                    let _ = slint::invoke_from_event_loop(move || {
                        let snap = rt_cb.snapshot();
                        match res {
                            Ok(added) => {
                                if let Some(ui) = weak_cb.upgrade() {
                                    let sel_idx = selected_project_from_snap(&snap).0;
                                    ui.set_selected_project_index(sel_idx as i32);
                                    ui.set_selected_node_index(-1);
                                    ui.set_add_project_modal_open(false);
                                    ui.set_add_project_error(SharedString::new());
                                    ui.set_settings_feedback(SharedString::from(if is_vi(&snap) {
                                        format!(
                                            "Đã đăng ký và chuyển sang dự án '{}' ({}).",
                                            added.name, added.workspace_path
                                        )
                                    } else {
                                        format!(
                                            "Registered and selected project '{}' ({}).",
                                            added.name, added.workspace_path
                                        )
                                    }));
                                    sync_runtime_projection(&ui, &snap, &pk_cb, &md_cb, &dbp_cb);
                                }
                            }
                            Err(err) => {
                                if let Some(ui) = weak_cb.upgrade() {
                                    ui.set_add_project_error(SharedString::from(err));
                                    sync_runtime_projection(&ui, &snap, &pk_cb, &md_cb, &dbp_cb);
                                }
                            }
                        }
                    });
                },
            );
            if let Err(err) = spawn_res {
                if let Some(ui) = weak_err.upgrade() {
                    ui.set_add_project_error(SharedString::from(err));
                }
            } else {
                // Keep `st` synced when modal closes
                let mut s = st.borrow_mut();
                s.selected_node_index = -1;
                s.selected_artifact_index = 0;
                s.artifact_filter_task_id.clear();
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_remove_registered_project(move |proj_id| {
            match rt.remove_registered_project(proj_id.as_str()) {
                Ok(()) => {
                    let snap = rt.snapshot();
                    let mut s = st.borrow_mut();
                    s.selected_project_index = selected_project_from_snap(&snap).0;
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_settings_feedback(SharedString::from(format!(
                            "Unregistered project '{}'.",
                            proj_id
                        )));
                        sync_window_projection(&ui, &s, &snap, &pk, &md, &dbp);
                    }
                }
                Err(err) => {
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_settings_feedback(SharedString::from(err));
                    }
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_select_linked_task(move |_idx, task_id| {
            if task_id.is_empty() {
                set_interaction_task_detached(true);
            } else {
                set_interaction_task_detached(false);
                let _ = rt.select_orchestrated_task(task_id.as_str());
            }
            if let Some(ui) = ui_weak.upgrade() {
                sync_window_projection(&ui, &st.borrow(), &rt.snapshot(), &pk, &md, &dbp);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_toggle_inspector(move || {
            let mut s = st.borrow_mut();
            s.inspector_collapsed = !s.inspector_collapsed;
            let snap_now = rt.snapshot();
            if snap_now.app_settings.auto_save_layout {
                rt.save_ui_layout_pref_async(
                    "inspector_collapsed",
                    if s.inspector_collapsed { "true" } else { "false" },
                );
            }
            if let Some(ui) = ui_weak.upgrade() {
                sync_window_projection(&ui, &s, &snap_now, &pk, &md, &dbp);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_toggle_auxiliary(move || {
            let mut s = st.borrow_mut();
            s.auxiliary_open = !s.auxiliary_open;
            if let Some(ui) = ui_weak.upgrade() {
                sync_window_projection(&ui, &s, &rt.snapshot(), &pk, &md, &dbp);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_select_aux_tab(move |tab| {
            let mut s = st.borrow_mut();
            s.auxiliary_tab = match tab.as_str() {
                "events" => "events",
                "evidence" => "evidence",
                "diagnostics" => "diagnostics",
                _ => "operations",
            };
            if let Some(ui) = ui_weak.upgrade() {
                sync_window_projection(&ui, &s, &rt.snapshot(), &pk, &md, &dbp);
            }
        });
    }

    // Explicit recipient slot selector in Interaction (`0..=4` individual slot callback + `group` / individual `Slot:` dropdown)
    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let drafts = Rc::clone(&draft_store);
        let dbp = Arc::clone(&db_path_str);
        ui.on_select_target_slot(move |slot_idx| {
            let snap = rt.snapshot();
            let mut s = st.borrow_mut();
            let prev_slot = SlotId::from_index(s.interaction_target_index as i32);
            let next_slot = SlotId::from_index(slot_idx);
            s.interaction_group_chat = false;
            s.interaction_target_index = next_slot.as_index();
            if let Some(ui) = ui_weak.upgrade() {
                let prev_sid = slot_bound_session_key(snap.slot(prev_slot));
                drafts
                    .borrow_mut()
                    .set(prev_slot, prev_sid, ui.get_interaction_draft().to_string());
                let next_sid = slot_bound_session_key(snap.slot(next_slot));
                let next_draft = drafts.borrow().get(next_slot, next_sid);
                ui.set_expanded_editor_open(false);
                ui.set_link_feedback(SharedString::new());
                ui.set_interaction_focus_plan_uid(SharedString::new());
                ui.set_interaction_draft(SharedString::from(next_draft));
                sync_window_projection(&ui, &s, &snap, &pk, &md, &dbp);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let drafts = Rc::clone(&draft_store);
        let dbp = Arc::clone(&db_path_str);
        ui.on_select_target_slot_option(move |_opt_idx, opt_id| {
            let snap = rt.snapshot();
            let mut s = st.borrow_mut();
            let prev_slot = SlotId::from_index(s.interaction_target_index as i32);
            let (is_group, next_slot) = resolve_interaction_slot_selection(opt_id.as_str());
            s.interaction_group_chat = is_group;
            s.interaction_target_index = next_slot.as_index();
            if let Some(ui) = ui_weak.upgrade() {
                let prev_sid = slot_bound_session_key(snap.slot(prev_slot));
                drafts
                    .borrow_mut()
                    .set(prev_slot, prev_sid, ui.get_interaction_draft().to_string());
                let next_sid = slot_bound_session_key(snap.slot(next_slot));
                let next_draft = drafts.borrow().get(next_slot, next_sid);
                ui.set_expanded_editor_open(false);
                ui.set_link_feedback(SharedString::new());
                ui.set_interaction_focus_plan_uid(SharedString::new());
                ui.set_interaction_draft(SharedString::from(next_draft));
                sync_window_projection(&ui, &s, &snap, &pk, &md, &dbp);
            }
        });
    }

    {
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let drafts = Rc::clone(&draft_store);
        ui.on_interaction_draft_edited(move |text| {
            let slot_id = SlotId::from_index(st.borrow().interaction_target_index as i32);
            let snap = rt.snapshot();
            let sid = slot_bound_session_key(snap.slot(slot_id));
            drafts.borrow_mut().set(slot_id, sid, text.to_string());
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_open_expanded_editor(move || {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_expanded_editor_open(true);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        ui.on_close_expanded_editor(move || {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_expanded_editor_open(false);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_load_older_history(move || {
            let s = st.borrow();
            let is_group = s.interaction_group_chat;
            let slot_id = if is_group {
                SlotId::Codex
            } else {
                SlotId::from_index(s.interaction_target_index as i32)
            };
            let snap = rt.snapshot();
            let total_local = if is_group {
                build_group_chat_messages(&snap).len()
            } else {
                snap.slot(slot_id).messages.len()
            };
            let cur_limit = interaction_scroll_track()
                .lock()
                .map(|t| t.visible_window_limit.max(CHAT_INITIAL_VISIBLE_WINDOW))
                .unwrap_or(CHAT_INITIAL_VISIBLE_WINDOW);
            if total_local > cur_limit {
                if let Ok(mut tr) = interaction_scroll_track().lock() {
                    tr.expand_visible_window(CHAT_LOAD_OLDER_STEP);
                }
                if let Some(ui) = ui_weak.upgrade() {
                    sync_window_projection(&ui, &s, &snap, &pk, &md, &dbp);
                }
            } else if !is_group {
                rt.load_older_history(slot_id);
            }
        });
    }

    // Native clipboard Copy callback (code blocks, session IDs, link paths)
    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        ui.on_copy_text(move |txt| {
            let text_str = txt.to_string();
            if text_str.is_empty() {
                return;
            }
            if let Ok(mut cb) = arboard::Clipboard::new() {
                if cb.set_text(text_str.clone()).is_ok() {
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_copied_notice_code(SharedString::from(text_str));
                        let vi = is_vi(&rt.snapshot());
                        show_action_toast(
                            &ui,
                            "green",
                            if vi { "Đã chép vào bộ nhớ tạm" } else { "Copied to clipboard" },
                            "",
                        );
                    }
                }
            }
        });
    }

    // Per-Message 1-Click Full-Response Copy callback (`Stage 3.5 Req 1` — highlights only the clicked card and clears after 2.2s)
    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        ui.on_copy_message(move |msg_key, txt| {
            let text_str = txt.to_string();
            if text_str.is_empty() {
                return;
            }
            if let Ok(mut cb) = arboard::Clipboard::new() {
                if cb.set_text(text_str).is_ok() {
                    let gen = COPIED_MSG_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_copied_message_key(msg_key);
                        let vi = is_vi(&rt.snapshot());
                        show_action_toast(
                            &ui,
                            "green",
                            if vi { "Đã chép nội dung tin nhắn" } else { "Message copied" },
                            "",
                        );
                    }
                    let weak_clear = ui_weak.clone();
                    Timer::single_shot(std::time::Duration::from_millis(2200), move || {
                        if COPIED_MSG_GENERATION.load(Ordering::SeqCst) == gen {
                            if let Some(w) = weak_clear.upgrade() {
                                w.set_copied_message_key(SharedString::new());
                            }
                        }
                    });
                }
            }
        });
    }

    // Safe explicit-click link handler (NEVER auto-opens, NEVER executes scripts/executables)
    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_open_link(move |raw_target| {
            let raw_str = raw_target.as_str();
            if let Some(rest) = raw_str.strip_prefix("bridge://flowcard/") {
                let mut parts = rest.splitn(2, '/');
                let tid = parts.next().unwrap_or("").trim();
                let turn_id = parts.next().unwrap_or("").trim();
                if !tid.is_empty() {
                    let _ = rt.select_orchestrated_task(tid);
                    focus_workflow_task_for_deep_link(tid, turn_id);
                    let mut s = st.borrow_mut();
                    s.page = AppPage::Workflows;
                    s.selected_node_index = -1;
                    s.inspector_collapsed = false;
                    if let Some(ui) = ui_weak.upgrade() {
                        sync_window_projection(&ui, &s, &rt.snapshot(), &pk, &md, &dbp);
                        if let Ok(tree_st) = workflow_tree_ui_state().lock() {
                            let pan_y = compute_tree_pan_y_for_step_or_turn(
                                &tree_st,
                                tid,
                                turn_id,
                                ui.get_wf_zoom_percent(),
                            );
                            ui.set_wf_pan_x(0.0);
                            ui.set_wf_pan_y(pan_y);
                        }
                    }
                    return;
                }
            }
            let ws = current_workspace(&rt);
            let action = markdown::validate_safe_link_target(raw_str, &ws);
            match action {
                SafeLinkAction::OpenExternalUrl(url) => {
                    #[cfg(windows)]
                    let _ = std::process::Command::new("explorer.exe").arg(&url).spawn();
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_link_feedback(SharedString::from(format!("Opened external URL: {}", url)));
                    }
                }
                SafeLinkAction::OpenLocalFile(path) => {
                    #[cfg(windows)]
                    let _ = std::process::Command::new("explorer.exe").arg(&path).spawn();
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_link_feedback(SharedString::from(format!(
                            "Opened local reference: {}",
                            path.display()
                        )));
                    }
                }
                SafeLinkAction::Rejected(reason) => {
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_link_feedback(SharedString::from(reason));
                    }
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_wf_select_task(move |_idx, task_id| {
            if !task_id.is_empty() {
                if task_id.as_str() == VIEW_ALL_PROJECT_STEPS_ID {
                    if let Ok(mut tree_st) = workflow_tree_ui_state().lock() {
                        tree_st.view_all_project_steps = true;
                        tree_st.selected_turn_id.clear();
                        tree_st.explicitly_deselected = false;
                    }
                } else {
                    if let Ok(mut tree_st) = workflow_tree_ui_state().lock() {
                        tree_st.view_all_project_steps = false;
                        tree_st.expanded_step_task_id = task_id.to_string();
                        tree_st.selected_turn_id.clear();
                        tree_st.explicitly_deselected = false;
                    }
                    set_interaction_task_detached(false);
                    let _ = rt.select_orchestrated_task(task_id.as_str());
                }
                let mut s = st.borrow_mut();
                s.selected_node_index = -1;
                if let Some(ui) = ui_weak.upgrade() {
                    sync_window_projection(&ui, &s, &rt.snapshot(), &pk, &md, &dbp);
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_select_workflow_node(move |idx| {
            let mut s = st.borrow_mut();
            let mut jump_pan_y: Option<f32> = None;

            if idx == -2 {
                // Clicked the warning banner -> jump directly to the blocked / needs-reverify Original Step!
                // Pure navigation & task focus synchronization:
                // - Selects `target_tid` as the active workflow task so `Bảng thông tin` AND any banner action buttons
                //   strictly target the exact step described by the warning (never Step 1 when warning says Step 4!),
                // - Brings the step card directly into the visible viewport (`wf_pan_x = 0`, `wf_pan_y` scaled by zoom),
                // - Does NOT grant permissions and does NOT execute/retry any step!
                let zoom_pct = ui_weak
                    .upgrade()
                    .map(|u| u.get_wf_zoom_percent())
                    .unwrap_or(100);
                let mut target_to_focus: Option<String> = None;
                if let Ok(mut tree_st) = workflow_tree_ui_state().lock() {
                    if let Some((target_tid, py)) =
                        apply_warning_banner_jump_in_tree_state(&mut tree_st, zoom_pct)
                    {
                        jump_pan_y = Some(py);
                        target_to_focus = Some(target_tid);
                    }
                }
                if let Some(tid) = target_to_focus {
                    if rt.snapshot().orchestration.control.active_task_id != tid {
                        let _ = rt.select_orchestrated_task(&tid);
                    }
                }
                s.inspector_collapsed = false;
            } else if idx < 0 {
                if let Ok(mut tree_st) = workflow_tree_ui_state().lock() {
                    tree_st.explicitly_deselected = true;
                    tree_st.selected_turn_id.clear();
                }
                s.selected_node_index = -1;
            } else {
                if let Ok(mut tree_st) = workflow_tree_ui_state().lock() {
                    if let Some((node_id, node_task_id, state_kind, _)) =
                        tree_st.rendered_nodes_meta.get(idx as usize).cloned()
                    {
                        if state_kind == "root" {
                            tree_st.selected_turn_id.clear();
                            tree_st.explicitly_deselected = false;
                        } else if state_kind.starts_with("step") {
                            tree_st.expanded_step_task_id = node_task_id;
                            tree_st.selected_turn_id.clear();
                            tree_st.explicitly_deselected = false;
                        } else if state_kind.starts_with("turn") {
                            tree_st.expanded_step_task_id = node_task_id;
                            tree_st.selected_turn_id = node_id;
                            tree_st.explicitly_deselected = false;
                        }
                    }
                }
                s.selected_node_index = idx;
                s.inspector_collapsed = false;
            }

            if let Some(ui) = ui_weak.upgrade() {
                if let Some(py) = jump_pan_y {
                    ui.set_wf_pan_x(0.0);
                    ui.set_wf_pan_y(py);
                }
                sync_window_projection(&ui, &s, &rt.snapshot(), &pk, &md, &dbp);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_select_agent(move |idx| {
            let mut s = st.borrow_mut();
            if idx >= 0 && (idx as usize) < APPROVED_AGENT_SLOTS.len() {
                s.selected_agent_index = idx as usize;
            }
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_gov_reconcile_feedback(SharedString::new());
                ui.set_gov_reconcile_feedback_error(false);
                ui.set_gov_reconcile_note(SharedString::new());
                sync_window_projection(&ui, &s, &rt.snapshot(), &pk, &md, &dbp);
            }
        });
    }

    // Unified Agent Slot Callbacks
    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_open_session_picker(move |slot_idx| {
            let slot_id = SlotId::from_index(slot_idx);
            {
                let mut s = st.borrow_mut();
                s.selected_agent_index = slot_id.as_index();
            }
            let snap = rt.snapshot();
            let slot = snap.slot(slot_id);
            let prov_str = slot.provider.as_str();
            let has_favs = snap.favorites.iter().any(|f| f.provider == prov_str);
            {
                let mut p = pk.lock().unwrap();
                p.open = true;
                p.slot_id = slot_id;
                p.tab = if has_favs { 0 } else { 1 };
                p.search_query.clear();
                p.selected_session_id = slot.selected_session_id.clone();
            }
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_picker_search(SharedString::new());
                sync_window_projection(&ui, &st.borrow(), &snap, &pk, &md, &dbp);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let drafts = Rc::clone(&draft_store);
        let dbp = Arc::clone(&db_path_str);
        ui.on_create_new_session_for_slot(move |slot_idx| {
            let slot_id = SlotId::from_index(slot_idx);
            match rt.create_new_session_for_slot(slot_id, current_workspace(&rt)) {
                Ok(()) => {
                    if let Some(ui) = ui_weak.upgrade() {
                        if slot_id == SlotId::Codex {
                            ui.set_interaction_chat_mode(SharedString::from("exchange"));
                            ui.set_interaction_ask_plan_mode(false);
                        }
                        if st.borrow().interaction_target_index == slot_id.as_index() {
                            let next_draft = drafts.borrow().get(slot_id, "");
                            ui.set_interaction_draft(SharedString::from(next_draft));
                        }
                        sync_runtime_projection(&ui, &rt.snapshot(), &pk, &md, &dbp);
                    }
                }
                Err(err) => {
                    if let Some(ui) = ui_weak.upgrade() {
                        if st.borrow().interaction_target_index == slot_id.as_index() {
                            ui.set_interaction_error_text(SharedString::from(err.as_str()));
                        }
                        ui.set_gov_reconcile_feedback_error(true);
                        ui.set_gov_reconcile_feedback(SharedString::from(err));
                        sync_runtime_projection(&ui, &rt.snapshot(), &pk, &md, &dbp);
                    }
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_close_session_picker(move || {
            {
                let mut p = pk.lock().unwrap();
                p.open = false;
            }
            if let Some(ui) = ui_weak.upgrade() {
                sync_runtime_projection(&ui, &rt.snapshot(), &pk, &md, &dbp);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_picker_set_tab(move |tab| {
            {
                let mut p = pk.lock().unwrap();
                p.tab = tab.clamp(0, 2);
            }
            if let Some(ui) = ui_weak.upgrade() {
                sync_runtime_projection(&ui, &rt.snapshot(), &pk, &md, &dbp);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_picker_search_changed(move |q| {
            {
                let mut p = pk.lock().unwrap();
                p.search_query = q.to_string();
            }
            if let Some(ui) = ui_weak.upgrade() {
                sync_runtime_projection(&ui, &rt.snapshot(), &pk, &md, &dbp);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_picker_select_row(move |sid| {
            {
                let mut p = pk.lock().unwrap();
                p.selected_session_id = sid.to_string();
            }
            if let Some(ui) = ui_weak.upgrade() {
                sync_runtime_projection(&ui, &rt.snapshot(), &pk, &md, &dbp);
            }
        });
    }

    {
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        ui.on_picker_toggle_favorite(move |sid| {
            let slot_id = pk.lock().unwrap().slot_id;
            let snap = rt.snapshot();
            let provider = snap.slot(slot_id).provider;
            let discovered = match provider {
                ProviderKind::Codex => &snap.codex_env.discovered_sessions,
                ProviderKind::Agy => &snap.agy_env.discovered_sessions,
            };
            let (title, cwd, updated) = discovered
                .iter()
                .find(|s| s.id == sid.as_str())
                .map(|s| {
                    (
                        s.name.clone().unwrap_or_default(),
                        s.cwd.clone().unwrap_or_default(),
                        s.updated_at.clone().unwrap_or_default(),
                    )
                })
                .unwrap_or_default();
            let _ = rt.toggle_favorite(provider, sid.as_str(), &title, &cwd, &updated);
        });
    }

    {
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        ui.on_picker_refresh_list(move || {
            let slot_id = pk.lock().unwrap().slot_id;
            let provider = rt.snapshot().slot(slot_id).provider;
            rt.refresh_provider_sessions(provider, current_workspace(&rt));
        });
    }

    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_picker_create_new_session(move || {
            let slot_id = pk.lock().unwrap().slot_id;
            match rt.create_new_session_for_slot(slot_id, current_workspace(&rt)) {
                Ok(()) => {
                    pk.lock().unwrap().open = false;
                    if let Some(ui) = ui_weak.upgrade() {
                        sync_runtime_projection(&ui, &rt.snapshot(), &pk, &md, &dbp);
                    }
                }
                Err(err) => {
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_picker_error_text(SharedString::from(err));
                    }
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let drafts = Rc::clone(&draft_store);
        let dbp = Arc::clone(&db_path_str);
        ui.on_picker_confirm_connect(move || {
            let (slot_id, sid) = {
                let p = pk.lock().unwrap();
                (p.slot_id, p.selected_session_id.clone())
            };
            if sid.is_empty() {
                return;
            }
            let snap = rt.snapshot();
            let provider = snap.slot(slot_id).provider;
            let discovered = match provider {
                ProviderKind::Codex => &snap.codex_env.discovered_sessions,
                ProviderKind::Agy => &snap.agy_env.discovered_sessions,
            };
            let raw_title = discovered
                .iter()
                .find(|s| s.id == sid)
                .and_then(|s| s.name.as_deref());
            let lbl = snap
                .session_labels
                .get(&(provider.as_str().to_string(), sid.clone()));
            let title = if raw_title.is_some() || lbl.is_some() {
                format_session_title_with_label(raw_title, &sid, lbl)
            } else {
                String::new()
            };

            match rt.bind_and_connect_existing_session(
                slot_id,
                current_workspace(&rt),
                sid.clone(),
                title,
            ) {
                Ok(()) => {
                    pk.lock().unwrap().open = false;
                    if let Some(ui) = ui_weak.upgrade() {
                        if st.borrow().interaction_target_index == slot_id.as_index() {
                            let next_draft = drafts.borrow().get(slot_id, &sid);
                            ui.set_interaction_draft(SharedString::from(next_draft));
                        }
                        sync_runtime_projection(&ui, &rt.snapshot(), &pk, &md, &dbp);
                    }
                }
                Err(err) => {
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_picker_error_text(SharedString::from(err));
                    }
                }
            }
        });
    }

    {
        let rt = Arc::clone(&runtime);
        ui.on_connect_slot(move |idx| {
            let _ = rt.connect_slot(SlotId::from_index(idx), current_workspace(&rt));
        });
    }

    {
        let rt = Arc::clone(&runtime);
        ui.on_disconnect_slot(move |idx| {
            rt.disconnect_slot(SlotId::from_index(idx), &current_workspace(&rt));
        });
    }

    {
        let rt = Arc::clone(&runtime);
        ui.on_reconnect_slot(move |idx| {
            let _ = rt.reconnect_slot(SlotId::from_index(idx), current_workspace(&rt));
        });
    }

    {
        let rt = Arc::clone(&runtime);
        ui.on_unbind_slot(move |idx| {
            let _ = rt.unbind_slot_session(SlotId::from_index(idx), &current_workspace(&rt));
        });
    }

    {
        let rt = Arc::clone(&runtime);
        ui.on_select_slot_model(move |slot_idx, _opt_idx, model_id| {
            let slot_id = SlotId::from_index(slot_idx);
            let _ = rt.set_slot_model(slot_id, model_id.to_string(), &current_workspace(&rt));
        });
    }

    {
        let rt = Arc::clone(&runtime);
        ui.on_select_slot_effort(move |slot_idx, _opt_idx, effort_id| {
            let slot_id = SlotId::from_index(slot_idx);
            let _ = rt.set_slot_effort(slot_id, effort_id.to_string(), &current_workspace(&rt));
        });
    }

    {
        let rt = Arc::clone(&runtime);
        ui.on_select_slot_provider(move |_opt_idx, prov_id| {
            let target = if prov_id.as_str() == "codex" {
                ProviderKind::Codex
            } else {
                ProviderKind::Agy
            };
            let _ = rt.set_flexible_provider(target, &current_workspace(&rt));
        });
    }

    {
        let rt = Arc::clone(&runtime);
        ui.on_clear_flexible_context(move || {
            let _ = rt.clear_flexible_assignment_context(&current_workspace(&rt));
        });
    }

    {
        let rt = Arc::clone(&runtime);
        ui.on_acknowledge_unknown(move |idx| {
            rt.spawn_acknowledge_unknown_async(SlotId::from_index(idx), current_workspace(&rt));
        });
    }

    {
        let rt = Arc::clone(&runtime);
        ui.on_detect_runtimes(move || {
            rt.detect_runtimes(current_workspace(&rt));
        });
    }

    // Layer 3 On-Demand Vietnamese Sidecar Translator Callback (`translate_or_toggle_vi`)
    {
        let rt = Arc::clone(&runtime);
        ui.on_request_translate(move |key, text| {
            rt.translate_or_toggle_vi(key.to_string(), text.to_string());
        });
    }

    // Interaction Send / Plan Mode / Plan Card / Cancel / Pending Actions Callbacks
    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let drafts = Rc::clone(&draft_store);
        ui.on_send_interaction_message(move || {
            let is_group = st.borrow().interaction_group_chat;
            let target_slot = SlotId::from_index(st.borrow().interaction_target_index as i32);
            let snap = rt.snapshot();
            let (_, sel_proj) = selected_project_from_snap(&snap);
            let ws = sel_proj.workspace_path.clone();
            let sid = slot_bound_session_key(snap.slot(target_slot)).to_string();
            if let Some(ui) = ui_weak.upgrade() {
                if !is_group && target_slot != SlotId::Codex {
                    ui.set_interaction_error_text(SharedString::from(
                        "Kênh chỉ đọc (V3.1) — vui lòng gửi yêu cầu tại Kênh chung — Codex.",
                    ));
                    return;
                }
                let raw_prompt = ui.get_interaction_draft().to_string();
                let chat_mode = ui.get_interaction_chat_mode().to_string();
                let ask_plan = ui.get_interaction_ask_plan_mode() || chat_mode == "plan";
                let ask_plan_instruction = if ask_plan && !raw_prompt.trim().is_empty() {
                    Some(append_plan_mode_instruction_with_docs(
                        &raw_prompt,
                        &sel_proj.name,
                        &ws,
                        &snap.app_settings.language,
                        &snap.app_settings.bridge_docs_folder,
                    ))
                } else {
                    None
                };
                let send_res = rt.send_group_interaction_message(
                    is_group,
                    false,
                    ask_plan_instruction,
                    raw_prompt,
                    &ws,
                );
                match send_res {
                    Ok(()) => {
                        drafts.borrow_mut().clear(target_slot, &sid);
                        ui.set_interaction_draft(SharedString::new());
                        ui.set_expanded_editor_open(false);
                    }
                    Err(err) => ui.set_interaction_error_text(SharedString::from(err)),
                }
            }
        });
    }

    // Plan Card 1-Click `Approve & Start Workflow` (`Batch B §3.3` + `Stage 4A AUD-05` non-blocking)
    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_approve_plan_and_start(move |plan_uid| {
            let snap = rt.snapshot();
            let (_, sel_proj) = selected_project_from_snap(&snap);
            let Some(proposal) =
                find_plan_proposal_by_uid(&snap, plan_uid.as_str(), &sel_proj.workspace_path)
            else {
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_interaction_error_text(SharedString::from(
                        "Could not locate plan proposal in current Codex conversation.",
                    ));
                }
                return;
            };
            let ui_done = ui_weak.clone();
            let rt_done = Arc::clone(&rt);
            let pk_done = Arc::clone(&pk);
            let md_done = Arc::clone(&md);
            let dbp_done = Arc::clone(&dbp);
            let st_ptr_ready = Rc::clone(&st);
            // Prepare navigation state on completion via UI-thread invoke
            let _ = st_ptr_ready;
            let ui_err = ui_weak.clone();
            let spawn_res = rt.spawn_approve_or_create_plan_async(
                proposal,
                sel_proj.name.clone(),
                sel_proj.workspace_path.clone(),
                true,
                true,
                move |res| {
                    let _ = slint::invoke_from_event_loop(move || {
                        let next_snap = rt_done.snapshot();
                        match res {
                            Ok((task, _ops, note)) => {
                                set_interaction_task_detached(false);
                                if let Ok(st_db) = StateStore::open_at(std::path::PathBuf::from(dbp_done.as_str())) {
                                    let _ = st_db.resolve_notifications_by_target(
                                        "open_plan",
                                        "",
                                        plan_uid.as_str(),
                                        "resolved_on_pc",
                                    );
                                }
                                let _ = rt_done.update_app_setting("last_active_page", "1");
                                if let Some(ui) = ui_done.upgrade() {
                                    ui.set_active_page(AppPage::Workflows.as_index());
                                    ui.set_selected_node_index(-1);
                                    sync_runtime_projection(&ui, &next_snap, &pk_done, &md_done, &dbp_done);
                                    sync_notification_center_ui(&ui, &next_snap.app_settings, &dbp_done);
                                    if let Some(msg) = note {
                                        if next_snap.orchestration.control.control_state
                                            == OrchestrationControlState::Running
                                        {
                                            let vi_now = is_vi(&next_snap);
                                            ui.set_wf_banner_kind(SharedString::from("info"));
                                            ui.set_wf_banner_text(SharedString::from(if vi_now {
                                                format!(
                                                    "Đã phê duyệt {} — {}",
                                                    task.task_id,
                                                    localize_handover_blocker(&msg, true)
                                                )
                                            } else {
                                                format!("Approved {} — {}", task.task_id, msg)
                                            }));
                                        }
                                    }
                                }
                            }
                            Err(err) => {
                                if let Some(ui) = ui_done.upgrade() {
                                    ui.set_interaction_error_text(SharedString::from(err));
                                    sync_runtime_projection(&ui, &next_snap, &pk_done, &md_done, &dbp_done);
                                }
                            }
                        }
                    });
                },
            );
            if let Err(err) = spawn_res {
                if let Some(ui) = ui_err.upgrade() {
                    ui.set_interaction_error_text(SharedString::from(err));
                }
            } else {
                let mut s = st.borrow_mut();
                s.page = AppPage::Workflows;
                s.selected_node_index = -1;
            }
        });
    }

    // Plan Card `Create Plan Only (Review DAG)` (`Batch B §3.3` + `Stage 4A AUD-05` non-blocking)
    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_create_plan_only(move |plan_uid| {
            let snap = rt.snapshot();
            let (_, sel_proj) = selected_project_from_snap(&snap);
            let Some(proposal) =
                find_plan_proposal_by_uid(&snap, plan_uid.as_str(), &sel_proj.workspace_path)
            else {
                return;
            };
            let ui_done = ui_weak.clone();
            let rt_done = Arc::clone(&rt);
            let pk_done = Arc::clone(&pk);
            let md_done = Arc::clone(&md);
            let dbp_done = Arc::clone(&dbp);
            let ui_err = ui_weak.clone();
            let spawn_res = rt.spawn_approve_or_create_plan_async(
                proposal,
                sel_proj.name.clone(),
                sel_proj.workspace_path.clone(),
                false,
                false,
                move |res| {
                    let _ = slint::invoke_from_event_loop(move || {
                        let next_snap = rt_done.snapshot();
                        match res {
                            Ok((task, _ops, _)) => {
                                set_interaction_task_detached(false);
                                let _ = rt_done.update_app_setting("last_active_page", "1");
                                if let Some(ui) = ui_done.upgrade() {
                                    let vi_now = is_vi(&next_snap);
                                    ui.set_active_page(AppPage::Workflows.as_index());
                                    ui.set_selected_node_index(-1);
                                    sync_runtime_projection(&ui, &next_snap, &pk_done, &md_done, &dbp_done);
                                    ui.set_wf_banner_kind(SharedString::from("info"));
                                    ui.set_wf_banner_text(SharedString::from(if vi_now {
                                        format!(
                                            "Đã tạo quy trình {} ở trạng thái Sẵn sàng — kiểm tra các bước hoặc bấm Duyệt quyền ghi & Chạy Bước.",
                                            task.task_id
                                        )
                                    } else {
                                        format!(
                                            "Created planned workflow {} in Ready state — inspect DAG steps or click Approve Write Access & Run Step.",
                                            task.task_id
                                        )
                                    }));
                                }
                            }
                            Err(err) => {
                                if let Some(ui) = ui_done.upgrade() {
                                    ui.set_interaction_error_text(SharedString::from(err));
                                    sync_runtime_projection(&ui, &next_snap, &pk_done, &md_done, &dbp_done);
                                }
                            }
                        }
                    });
                },
            );
            if let Err(err) = spawn_res {
                if let Some(ui) = ui_err.upgrade() {
                    ui.set_interaction_error_text(SharedString::from(err));
                }
            } else {
                let mut s = st.borrow_mut();
                s.page = AppPage::Workflows;
                s.selected_node_index = -1;
            }
        });
    }

    // Plan Card `Request Plan Revision` (`Batch B §3.3`)
    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let drafts = Rc::clone(&draft_store);
        let dbp = Arc::clone(&db_path_str);
        ui.on_request_plan_revision(move |plan_title| {
            let snap = rt.snapshot();
            let vi = is_vi(&snap);
            {
                let mut s = st.borrow_mut();
                s.page = AppPage::Interaction;
                s.interaction_target_index = 0; // Slot 1 · Codex
            }
            let prefill = if plan_title.trim().is_empty() {
                if vi {
                    "Vui lòng điều chỉnh lại kế hoạch đề xuất: ".to_string()
                } else {
                    "Please revise the proposed plan: ".to_string()
                }
            } else if vi {
                format!("Vui lòng điều chỉnh lại kế hoạch ('{}'): ", plan_title.trim())
            } else {
                format!("Please revise the proposed plan ('{}'): ", plan_title.trim())
            };
            let codex_sid = slot_bound_session_key(snap.slot(SlotId::Codex));
            drafts
                .borrow_mut()
                .set(SlotId::Codex, codex_sid, prefill.clone());
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_interaction_chat_mode(SharedString::from("adjust_plan"));
                ui.set_interaction_ask_plan_mode(false);
                ui.set_interaction_draft(SharedString::from(prefill));
                sync_window_projection(&ui, &st.borrow(), &snap, &pk, &md, &dbp);
            }
        });
    }

    // Plan Card `View Workflow ->` (for already-approved plan cards)
    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_open_plan_workflow(move |task_id| {
            if !task_id.trim().is_empty() {
                set_interaction_task_detached(false);
                let _ = rt.select_orchestrated_task(task_id.as_str());
                focus_workflow_task_for_deep_link(task_id.trim(), "");
            }
            let mut s = st.borrow_mut();
            s.page = AppPage::Workflows;
            s.selected_node_index = -1;
            let _ = rt.update_app_setting("last_active_page", "1");
            if let Some(ui) = ui_weak.upgrade() {
                sync_window_projection(&ui, &s, &rt.snapshot(), &pk, &md, &dbp);
            }
        });
    }

    {
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        ui.on_cancel_active_operation(move || {
            let snap = rt.snapshot();
            if compute_header_orch_controls(&snap).can_cancel {
                let _ = rt.cancel_orchestration();
            }
            let preferred = SlotId::from_index(st.borrow().interaction_target_index as i32);
            if matches!(
                snap.slot(preferred).operation_state,
                SlotOperationState::Sending
            ) {
                rt.cancel_active_turn(preferred);
            } else {
                for sid in SlotId::ALL {
                    if snap.slot(sid).operation_state == SlotOperationState::Sending {
                        rt.cancel_active_turn(sid);
                    }
                }
            }
        });
    }

    // Actionable Pending Actions right from Interaction Inspector (`01 - interaction.png`)
    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_act_on_pending_action(move |kind, action_id| {
            match kind.as_str() {
                "approval" => {
                    let _ = rt.decide_governance_approval(
                        action_id.as_str(),
                        ApprovalActor::ProductAuthorityUi,
                        ApprovalStatus::Approved,
                        None,
                        "Explicitly approved by Product Authority from Interaction Pending Actions.",
                    );
                    refresh_active_task_handover_after_approval_change(&rt);
                }
                "review-approval" => {
                    let snap = rt.snapshot();
                    let slot_idx = snap
                        .governance
                        .approvals
                        .iter()
                        .find(|a| a.approval_id == action_id.as_str())
                        .map(|a| slot_id_from_str(&a.target_slot_id).as_index())
                        .unwrap_or(1);
                    let mut s = st.borrow_mut();
                    s.page = AppPage::Agents;
                    s.selected_agent_index = slot_idx;
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_agents_detail_tab(1);
                        sync_window_projection(&ui, &s, &rt.snapshot(), &pk, &md, &dbp);
                    }
                }
                "review-tech-accept" => {
                    let mut s = st.borrow_mut();
                    s.page = AppPage::Workflows;
                    if !action_id.is_empty() {
                        let _ = rt.select_orchestrated_task(action_id.as_str());
                    }
                    if let Some(ui) = ui_weak.upgrade() {
                        sync_window_projection(&ui, &s, &rt.snapshot(), &pk, &md, &dbp);
                    }
                }
                "review-user-accept" => {
                    if !action_id.is_empty() {
                        let _ = rt.accept_task_as_user(action_id.as_str());
                    }
                    if let Some(ui) = ui_weak.upgrade() {
                        sync_window_projection(&ui, &st.borrow(), &rt.snapshot(), &pk, &md, &dbp);
                    }
                }
                _ => {}
            }
        });
    }

    // 2-way synchronized Execution Mode (Workflows <-> Settings)
    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        ui.on_select_execution_mode(move |_idx, mode_id| {
            let mode = execution_mode_from_id(mode_id.as_str());
            match rt.set_execution_mode(mode) {
                Ok(applied) => {
                    let vi = is_vi(&rt.snapshot());
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_wf_banner_kind(SharedString::from("info"));
                        ui.set_wf_banner_text(SharedString::from(if vi {
                            format!(
                                "Đã đổi chế độ chạy thành '{}' (lưu bền vững qua các lần khởi động).",
                                friendly_execution_mode_label_localized(applied, true)
                            )
                        } else {
                            format!(
                                "Execution mode set to {} (persisted across restart).",
                                friendly_execution_mode_label_localized(applied, false)
                            )
                        }));
                        ui.set_settings_feedback(SharedString::from(if vi {
                            format!(
                                "Đã cập nhật chế độ chạy mặc định thành '{}'.",
                                friendly_execution_mode_label_localized(applied, true)
                            )
                        } else {
                            format!(
                                "Default execution mode updated to '{}'.",
                                friendly_execution_mode_label_localized(applied, false)
                            )
                        }));
                    }
                }
                Err(e) => {
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_wf_banner_kind(SharedString::from("error"));
                        ui.set_wf_banner_text(SharedString::from(e));
                    }
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        ui.on_wf_run_primary(move || {
            let ws = current_workspace(&rt);
            let ui_done = ui_weak.clone();
            if let Err(e) = rt.spawn_run_primary_orchestration_async(ws, move |res| {
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_done.upgrade() {
                        match res {
                            Ok(msg) => {
                                ui.set_wf_banner_kind(SharedString::from("info"));
                                ui.set_wf_banner_text(SharedString::from(msg));
                            }
                            Err(err) => {
                                ui.set_wf_banner_kind(SharedString::from("error"));
                                ui.set_wf_banner_text(SharedString::from(err));
                            }
                        }
                    }
                });
            }) {
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_wf_banner_kind(SharedString::from("error"));
                    ui.set_wf_banner_text(SharedString::from(e));
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        ui.on_orch_toggle_pause_resume(move || {
            let snap = rt.snapshot();
            let res = if snap.orchestration.control.manual_pause_active
                && snap.orchestration.control.control_state == OrchestrationControlState::Paused
            {
                rt.resume_orchestration()
            } else {
                rt.pause_orchestration()
            };
            if let Some(ui) = ui_weak.upgrade() {
                match res {
                    Ok(st) => {
                        ui.set_wf_banner_kind(SharedString::from("info"));
                        ui.set_wf_banner_text(SharedString::from(format!(
                            "Orchestration control -> {}",
                            st.label()
                        )));
                    }
                    Err(e) => {
                        ui.set_wf_banner_kind(SharedString::from("error"));
                        ui.set_wf_banner_text(SharedString::from(e));
                    }
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        ui.on_orch_cancel(move || {
            let had_da2 = rt.snapshot().codex_mediating_permission;
            match rt.cancel_orchestration() {
                Ok(st) => {
                    let snap_after = rt.snapshot();
                    let vi = is_vi(&snap_after);
                    if let Some(ui) = ui_weak.upgrade() {
                        if had_da2 && st == OrchestrationControlState::Idle {
                            ui.set_wf_banner_kind(SharedString::from("info"));
                            ui.set_wf_banner_text(SharedString::from(if vi {
                                "Đã hủy lượt thẩm định Codex (DA2) — các nút xử lý bước tạm dừng đã sẵn sàng để bạn chọn lại."
                                    .to_string()
                            } else {
                                "Cancelled Codex (DA2) arbitration — blocked-step resolution buttons are ready again."
                                    .to_string()
                            }));
                        } else {
                            ui.set_wf_banner_kind(SharedString::from("info"));
                            ui.set_wf_banner_text(SharedString::from(if vi {
                                format!("Đã gửi yêu cầu hủy quy trình -> {}", st.label())
                            } else {
                                format!("Task cancellation -> {}", st.label())
                            }));
                        }
                    }
                }
                Err(e) => {
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_wf_banner_kind(SharedString::from("error"));
                        ui.set_wf_banner_text(SharedString::from(e));
                    }
                }
            }
        });
    }

    // Contextual Banner Actions on WorkflowsPage (1-click inline Write Approval + deep links to Agents)
    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        let dbp = Arc::clone(&db_path_str);
        ui.on_wf_banner_approve_write(move || {
            let tid = rt.snapshot().orchestration.control.active_task_id;
            match rt.approve_or_grant_active_task_write(&tid) {
                Ok(rec) => {
                    if let Ok(st_db) = StateStore::open_at(std::path::PathBuf::from(dbp.as_str())) {
                        let _ = st_db.resolve_notifications_by_target(
                            "open_permission",
                            &tid,
                            "",
                            "resolved_on_pc",
                        );
                    }
                    if let Some(ui) = ui_weak.upgrade() {
                        sync_notification_center_ui(&ui, &rt.snapshot().app_settings, &dbp);
                        ui.set_wf_banner_kind(SharedString::from("info"));
                        ui.set_wf_banner_text(SharedString::from(format!(
                            "Write access approved ({}) — step is now unlocked.",
                            rec.approval_id
                        )));
                    }
                }
                Err(e) => {
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_wf_banner_kind(SharedString::from("error"));
                        ui.set_wf_banner_text(SharedString::from(e));
                    }
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_wf_banner_view_policy(move || {
            let snap = rt.snapshot();
            let active_tid = snap.orchestration.control.active_task_id.as_str();
            let exec_idx = snap
                .orchestration
                .tasks
                .iter()
                .find(|t| t.task_id == active_tid)
                .map(|t| t.executor_slot.as_index())
                .unwrap_or(1);
            let mut s = st.borrow_mut();
            s.page = AppPage::Agents;
            s.selected_agent_index = exec_idx;
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_agents_detail_tab(1);
                sync_window_projection(&ui, &s, &snap, &pk, &md, &dbp);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_wf_banner_configure_slot(move || {
            let snap = rt.snapshot();
            let active_tid = snap.orchestration.control.active_task_id.as_str();
            let mut task_ops: Vec<&orchestration::RuntimeOperation> = snap
                .orchestration
                .operations
                .iter()
                .filter(|o| o.task_id == active_tid)
                .collect();
            task_ops.sort_by_key(|o| o.sequence_order);
            let target_slot_idx = task_ops
                .iter()
                .find(|o| {
                    !matches!(o.state, OperationState::Completed | OperationState::Cancelled)
                        && snap.slot(o.slot_id).connection_state != SlotConnectionState::Connected
                })
                .map(|o| o.slot_id.as_index())
                .or_else(|| {
                    find_recoverable_head_operation(&task_ops).map(|(_, o)| o.slot_id.as_index())
                })
                .or_else(|| {
                    snap.orchestration
                        .tasks
                        .iter()
                        .find(|t| t.task_id == active_tid)
                        .map(|t| t.executor_slot.as_index())
                })
                .unwrap_or(0);
            let mut s = st.borrow_mut();
            s.page = AppPage::Agents;
            s.selected_agent_index = target_slot_idx;
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_agents_detail_tab(0);
                sync_window_projection(&ui, &s, &snap, &pk, &md, &dbp);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_wf_banner_reconcile(move || {
            let snap = rt.snapshot();
            let hold_idx = snap
                .governance
                .ownerships
                .iter()
                .find(|o| {
                    matches!(
                        o.state,
                        OwnershipState::UncertainReconciliationRequired | OwnershipState::Suspended
                    )
                })
                .map(|o| slot_id_from_str(&o.holder_slot).as_index())
                .unwrap_or(1);
            let mut s = st.borrow_mut();
            s.page = AppPage::Agents;
            s.selected_agent_index = hold_idx;
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_agents_detail_tab(1);
                sync_window_projection(&ui, &s, &snap, &pk, &md, &dbp);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        ui.on_wf_banner_requeue(move || {
            let snap_before = rt.snapshot();
            let vi = is_vi(&snap_before);
            let tid = snap_before.orchestration.control.active_task_id;
            match rt.requeue_interrupted_operation(&tid) {
                Ok(op) => {
                    let _ = rt.evaluate_handover_for_operation(&op.operation_id, false);
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_wf_banner_kind(SharedString::from("info"));
                        ui.set_wf_banner_text(SharedString::from(if vi {
                            format!(
                                "Đã xếp lại {} ({}) trên cùng mã bước. Nhấn Chạy Bước khi sẵn sàng.",
                                op.operation_id,
                                localized_op_kind_label(op.kind, true)
                            )
                        } else {
                            format!(
                                "Re-queued {} ({}) on same operation ID. Click Run Step when ready.",
                                op.operation_id,
                                op.kind.short_label()
                            )
                        }));
                    }
                }
                Err(e) => {
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_wf_banner_kind(SharedString::from("error"));
                        ui.set_wf_banner_text(SharedString::from(e));
                    }
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        ui.on_wf_banner_retry_failed(move || {
            let ws = current_workspace(&rt);
            let tid = rt.snapshot().orchestration.control.active_task_id;
            let ui_done = ui_weak.clone();
            if let Err(e) = rt.spawn_retry_recoverable_operation_async(tid, None, ws, move |res| {
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_done.upgrade() {
                        match res {
                            Ok(msg) => {
                                ui.set_wf_banner_kind(SharedString::from("info"));
                                ui.set_wf_banner_text(SharedString::from(msg));
                            }
                            Err(err) => {
                                ui.set_wf_banner_kind(SharedString::from("error"));
                                ui.set_wf_banner_text(SharedString::from(err));
                            }
                        }
                    }
                });
            }) {
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_wf_banner_kind(SharedString::from("error"));
                    ui.set_wf_banner_text(SharedString::from(e));
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        ui.on_inspector_retry_selected_step(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let sel_node = ui.get_selected_node();
            let sel_node_id = sel_node.id.to_string();
            let sel_task_id = sel_node.task_id.to_string();
            let snap_now = rt.snapshot();
            let tid = if !sel_task_id.trim().is_empty() {
                sel_task_id
            } else {
                snap_now.orchestration.control.active_task_id.clone()
            };
            let specific = if let Some(att_id) = sel_node_id.strip_prefix("att:") {
                snap_now
                    .orchestration
                    .attempts
                    .iter()
                    .find(|a| a.attempt_id == att_id)
                    .map(|a| a.operation_id.clone())
            } else if let Some(op_id) = sel_node_id.strip_prefix("op:") {
                Some(op_id.to_string())
            } else {
                None
            };
            let ws = current_workspace(&rt);
            let ui_done = ui_weak.clone();
            if let Err(e) =
                rt.spawn_retry_recoverable_operation_async(tid, specific, ws, move |res| {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui_cb) = ui_done.upgrade() {
                            match res {
                                Ok(msg) => {
                                    ui_cb.set_wf_banner_kind(SharedString::from("info"));
                                    ui_cb.set_wf_banner_text(SharedString::from(msg));
                                }
                                Err(err) => {
                                    ui_cb.set_wf_banner_kind(SharedString::from("error"));
                                    ui_cb.set_wf_banner_text(SharedString::from(err));
                                }
                            }
                        }
                    });
                })
            {
                ui.set_wf_banner_kind(SharedString::from("error"));
                ui.set_wf_banner_text(SharedString::from(e));
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        ui.on_wf_resolve_via_codex(move || {
            let ws = current_workspace(&rt);
            let ui_done = ui_weak.clone();
            match rt.spawn_resolve_blocked_step_via_codex_and_rerun(ws, move |res| {
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_done.upgrade() {
                        match res {
                            Ok(msg) => {
                                ui.set_wf_banner_kind(SharedString::from("info"));
                                ui.set_wf_banner_text(SharedString::from(msg));
                            }
                            Err(err) if !err.contains("DA2_CANCELLED_BY_USER") => {
                                ui.set_wf_banner_kind(SharedString::from("error"));
                                ui.set_wf_banner_text(SharedString::from(err));
                            }
                            Err(_) => {}
                        }
                    }
                });
            }) {
                Ok(_started_msg) => {}
                Err(e) => {
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_wf_banner_kind(SharedString::from("error"));
                        ui.set_wf_banner_text(SharedString::from(e));
                    }
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        ui.on_wf_user_grant_and_rerun(move || {
            let ws = current_workspace(&rt);
            let ui_done = ui_weak.clone();
            if let Err(e) = rt.spawn_user_grant_and_rerun_async(ws, move |res| {
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_done.upgrade() {
                        match res {
                            Ok(msg) => {
                                ui.set_wf_banner_kind(SharedString::from("info"));
                                ui.set_wf_banner_text(SharedString::from(msg));
                            }
                            Err(err) => {
                                ui.set_wf_banner_kind(SharedString::from("error"));
                                ui.set_wf_banner_text(SharedString::from(err));
                            }
                        }
                    }
                });
            }) {
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_wf_banner_kind(SharedString::from("error"));
                    ui.set_wf_banner_text(SharedString::from(e));
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        ui.on_wf_accept_existing_and_verify(move || {
            let ws = current_workspace(&rt);
            let ui_done = ui_weak.clone();
            if let Err(e) = rt.spawn_accept_existing_and_verify_async(ws, move |res| {
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ui) = ui_done.upgrade() {
                        match res {
                            Ok(msg) => {
                                ui.set_wf_banner_kind(SharedString::from("info"));
                                ui.set_wf_banner_text(SharedString::from(msg));
                            }
                            Err(err) => {
                                ui.set_wf_banner_kind(SharedString::from("error"));
                                ui.set_wf_banner_text(SharedString::from(err));
                            }
                        }
                    }
                });
            }) {
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_wf_banner_kind(SharedString::from("error"));
                    ui.set_wf_banner_text(SharedString::from(e));
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        ui.on_wf_banner_reassess(move || {
            let snap_before = rt.snapshot();
            let tid = snap_before.orchestration.control.active_task_id;
            let ws = current_workspace(&rt);
            let ui_done = ui_weak.clone();
            let rt_done = Arc::clone(&rt);
            if let Err(e) = rt.spawn_reassess_task_async(tid, ws, move |res| {
                let _ = slint::invoke_from_event_loop(move || {
                    let vi = is_vi(&rt_done.snapshot());
                    if let Some(ui) = ui_done.upgrade() {
                        match res {
                            Ok((t, auto_dispatched_msg)) => {
                                ui.set_wf_banner_kind(SharedString::from("info"));
                                if let Some(d_msg) = auto_dispatched_msg {
                                    ui.set_wf_banner_text(SharedString::from(if vi {
                                        format!(
                                            "Đã ghi nhận tái đánh giá cho {} và tự động tiếp tục Bước Sửa đổi ({}).",
                                            t.task_id,
                                            localize_handover_blocker(&d_msg, true)
                                        )
                                    } else {
                                        format!(
                                            "Reassessment recorded for {} and resumed Revision step ({}).",
                                            t.task_id, d_msg
                                        )
                                    }));
                                } else {
                                    ui.set_wf_banner_text(SharedString::from(if vi {
                                        format!(
                                            "Đã ghi nhận tái đánh giá cho {}. Nhấn Chạy Bước để tiếp tục Bước Sửa đổi, hoặc nhấn Chốt Đạt nếu kết quả Kiểm chứng trước đó đã đủ.",
                                            t.task_id
                                        )
                                    } else {
                                        format!(
                                            "Reassessment recorded for {}. Click Run Step to continue Revision, or click Accept Verified if prior IndependentVerification already passed.",
                                            t.task_id
                                        )
                                    }));
                                }
                            }
                            Err(err) => {
                                ui.set_wf_banner_kind(SharedString::from("error"));
                                ui.set_wf_banner_text(SharedString::from(err));
                            }
                        }
                    }
                });
            }) {
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_wf_banner_kind(SharedString::from("error"));
                    ui.set_wf_banner_text(SharedString::from(e));
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        let run_fast_accept = {
            let ui_weak = ui_weak.clone();
            let rt = Arc::clone(&rt);
            let pk = Arc::clone(&pk);
            let md = Arc::clone(&md);
            let dbp = Arc::clone(&dbp);
            move || {
                let tid = rt.snapshot().orchestration.control.active_task_id;
                let ui_done = ui_weak.clone();
                let rt_done = Arc::clone(&rt);
                let pk_done = Arc::clone(&pk);
                let md_done = Arc::clone(&md);
                let dbp_done = Arc::clone(&dbp);
                if let Err(e) = rt.spawn_fast_accept_verified_async(tid, move |res| {
                    let _ = slint::invoke_from_event_loop(move || {
                        let snap = rt_done.snapshot();
                        let vi = is_vi(&snap);
                        if let Some(ui) = ui_done.upgrade() {
                            match res {
                                Ok(t) => {
                                    if let Ok(st_db) = StateStore::open_at(std::path::PathBuf::from(dbp_done.as_str())) {
                                        let _ = st_db.resolve_notifications_by_target(
                                            "open_acceptance",
                                            &t.task_id,
                                            "",
                                            "resolved_on_pc",
                                        );
                                    }
                                    sync_runtime_projection(&ui, &snap, &pk_done, &md_done, &dbp_done);
                                    sync_notification_center_ui(&ui, &snap.app_settings, &dbp_done);
                                    let vcp_ready = snap.app_settings.vcp_local_commit_enabled
                                        && snapshot_workspace_is_git(&snap, &t.workspace_path);
                                    if vcp_ready {
                                        ui.set_wf_banner_kind(SharedString::from("vcp-commit"));
                                        ui.set_wf_banner_text(SharedString::from(if vi {
                                            format!(
                                                "Đã chốt nghiệm thu {} (DA3) và hủy các bước sửa đổi thừa — bạn có thể nhấn Lưu giữ mã (VCP Commit cục bộ).",
                                                t.task_id
                                            )
                                        } else {
                                            format!(
                                                "Fast-accepted {} (DA3) and retired redundant revision steps — VCP Local Commit is ready.",
                                                t.task_id
                                            )
                                        }));
                                    } else {
                                        ui.set_wf_banner_kind(SharedString::from("user-accept"));
                                        ui.set_wf_banner_text(SharedString::from(if vi {
                                            format!(
                                                "Đã chốt nghiệm thu {} (DA3) và hủy các bước sửa đổi thừa.",
                                                t.task_id
                                            )
                                        } else {
                                            format!(
                                                "Fast-accepted {} (DA3) and retired redundant revision steps.",
                                                t.task_id
                                            )
                                        }));
                                    }
                                }
                                Err(err) => {
                                    ui.set_wf_banner_kind(SharedString::from("error"));
                                    ui.set_wf_banner_text(SharedString::from(err));
                                }
                            }
                        }
                    });
                }) {
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_wf_banner_kind(SharedString::from("error"));
                        ui.set_wf_banner_text(SharedString::from(e));
                    }
                }
            }
        };
        let ui_weak_gate = ui_weak.clone();
        let run_fast_accept_direct = run_fast_accept.clone();
        ui.on_wf_fast_accept_verified(move || {
            if let Some(ui) = ui_weak_gate.upgrade() {
                if ui.get_wf_fast_accept_has_unpassed_cases() {
                    ui.set_fast_accept_confirm_open(true);
                    return;
                }
            }
            run_fast_accept_direct();
        });
        ui.on_confirm_fast_accept_with_warning(move || {
            run_fast_accept();
        });
    }

    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        ui.on_wf_banner_accept_tech(move || {
            let snap_before = rt.snapshot();
            let vi = is_vi(&snap_before);
            let tid = snap_before.orchestration.control.active_task_id;
            match rt.accept_task_technically(&tid) {
                Ok(t) => {
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_wf_banner_kind(SharedString::from("info"));
                        ui.set_wf_banner_text(SharedString::from(if vi {
                            format!(
                                "Đã ghi nhận Phê duyệt Kỹ thuật cho {}. Sẵn sàng để bạn Nghiệm thu Cuối cùng.",
                                t.task_id
                            )
                        } else {
                            format!(
                                "Technical Acceptance recorded for {}. Ready for final User Acceptance.",
                                t.task_id
                            )
                        }));
                    }
                }
                Err(e) => {
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_wf_banner_kind(SharedString::from("error"));
                        ui.set_wf_banner_text(SharedString::from(e));
                    }
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        let dbp = Arc::clone(&db_path_str);
        ui.on_wf_banner_accept_user(move || {
            let tid = rt.snapshot().orchestration.control.active_task_id;
            match rt.accept_task_as_user(&tid) {
                Ok(t) => {
                    if let Ok(st_db) = StateStore::open_at(std::path::PathBuf::from(dbp.as_str())) {
                        let _ = st_db.resolve_notifications_by_target(
                            "open_acceptance",
                            &t.task_id,
                            "",
                            "resolved_on_pc",
                        );
                    }
                    if let Some(ui) = ui_weak.upgrade() {
                        let snap = rt.snapshot();
                        sync_notification_center_ui(&ui, &snap.app_settings, &dbp);
                        let vcp_ready = snap.app_settings.vcp_local_commit_enabled
                            && snapshot_workspace_is_git(&snap, &t.workspace_path);
                        if vcp_ready {
                            ui.set_wf_banner_kind(SharedString::from("vcp-commit"));
                            ui.set_wf_banner_text(SharedString::from(format!(
                                "{} Completed & Verified — click Preserve Verified Code (VCP Local Commit) to commit scoped targets locally.",
                                t.task_id
                            )));
                        } else {
                            ui.set_wf_banner_kind(SharedString::from("info"));
                            ui.set_wf_banner_text(SharedString::from(format!(
                                "{} marked Completed (Technical + User Acceptance satisfied).",
                                t.task_id
                            )));
                        }
                    }
                }
                Err(e) => {
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_wf_banner_kind(SharedString::from("error"));
                        ui.set_wf_banner_text(SharedString::from(e));
                    }
                }
            }
        });
    }

    // Explicit Gated VCP Local Commit Action (`Batch B §3.4` + `Stage 4A AUD-03` non-blocking — NEVER runs git push!)
    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_wf_banner_vcp_commit(move || {
            let tid = rt.snapshot().orchestration.control.active_task_id;
            let tid_for_msg = tid.clone();
            let ui_done = ui_weak.clone();
            let rt_done = Arc::clone(&rt);
            let pk_done = Arc::clone(&pk);
            let md_done = Arc::clone(&md);
            let dbp_done = Arc::clone(&dbp);
            if let Err(err) = rt.spawn_vcp_local_commit_async(tid, move |res| {
                let _ = slint::invoke_from_event_loop(move || {
                    let snap = rt_done.snapshot();
                    let vi_now = is_vi(&snap);
                    if let Some(ui) = ui_done.upgrade() {
                        match res {
                            Ok(hash) => {
                                sync_runtime_projection(&ui, &snap, &pk_done, &md_done, &dbp_done);
                                ui.set_wf_banner_kind(SharedString::from("vcp-committed"));
                                ui.set_wf_banner_text(SharedString::from(if vi_now {
                                    format!(
                                        "Đã ghi nhận VCP Local Commit {} cho {} (chỉ commit các tệp mục tiêu; không bao giờ đẩy lên remote).",
                                        hash, tid_for_msg
                                    )
                                } else {
                                    format!(
                                        "VCP Local Commit {} recorded for {} (scoped targets only; remote push never executed).",
                                        hash, tid_for_msg
                                    )
                                }));
                            }
                            Err(e) => {
                                ui.set_wf_banner_kind(SharedString::from("error"));
                                ui.set_wf_banner_text(SharedString::from(e));
                            }
                        }
                    }
                });
            }) {
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_wf_banner_kind(SharedString::from("error"));
                    ui.set_wf_banner_text(SharedString::from(err));
                }
            }
        });
    }

    // Artifacts & Settings Callbacks
    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_select_artifact(move |idx| {
            let mut s = st.borrow_mut();
            if idx >= 0 {
                s.selected_artifact_index = idx as usize;
                s.inspector_collapsed = false;
            }
            if let Some(ui) = ui_weak.upgrade() {
                sync_window_projection(&ui, &s, &rt.snapshot(), &pk, &md, &dbp);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_art_select_task_filter(move |_idx, task_id| {
            let mut s = st.borrow_mut();
            s.artifact_filter_task_id = task_id.to_string();
            s.selected_artifact_index = 0;
            if let Some(ui) = ui_weak.upgrade() {
                sync_window_projection(&ui, &s, &rt.snapshot(), &pk, &md, &dbp);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_art_select_type_filter(move |_idx, cat| {
            let mut s = st.borrow_mut();
            s.artifact_filter_category = match cat.as_str() {
                "Plan" => "Plan",
                "Implementation" => "Implementation",
                "Verification" => "Verification",
                "Governance" => "Governance",
                _ => "All",
            };
            s.selected_artifact_index = 0;
            if let Some(ui) = ui_weak.upgrade() {
                sync_window_projection(&ui, &s, &rt.snapshot(), &pk, &md, &dbp);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_set_artifact_search(move |query| {
            let mut s = st.borrow_mut();
            s.artifact_search_query = query.to_string();
            s.selected_artifact_index = 0;
            if let Some(ui) = ui_weak.upgrade() {
                sync_window_projection(&ui, &s, &rt.snapshot(), &pk, &md, &dbp);
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_select_settings_category(move |idx| {
            let mut s = st.borrow_mut();
            if idx >= 0 && (idx as usize) < SETTINGS_CATEGORIES.len() {
                s.selected_settings_category = idx as usize;
            }
            if let Some(ui) = ui_weak.upgrade() {
                set_last_settings_clamp_notice(String::new());
                ui.set_settings_feedback(SharedString::new());
                let snap_now = rt.snapshot();
                sync_settings_tunable_text_inputs(&ui, &snap_now);
                sync_window_projection(&ui, &s, &snap_now, &pk, &md, &dbp);
            }
        });
    }

    // Durable App Settings Callbacks (`X.14`: immediate persistence + explicit Reset to Default & Save Changes)
    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_update_app_setting(move |key, val| {
            match rt.update_app_setting(key.as_str(), val.as_str()) {
                Ok(_) => {
                    if let Some(ui) = ui_weak.upgrade() {
                        let snap_now = rt.snapshot();
                        sync_window_projection(&ui, &st.borrow(), &snap_now, &pk, &md, &dbp);
                    }
                }
                Err(e) => {
                    set_last_settings_clamp_notice(e);
                    if let Some(ui) = ui_weak.upgrade() {
                        sync_window_projection(&ui, &st.borrow(), &rt.snapshot(), &pk, &md, &dbp);
                    }
                }
            }
        });
    }

    // Stage 3.10: Commit Single Tunable Constant or Budget Limit (never clamps mid-keystroke; commits on Enter / Apply / Save Changes)
    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_commit_tunable_constant(move |key, raw_val| {
            let k = key.as_str().trim();
            let raw_trim = raw_val.as_str().trim();
            let vi = is_vi(&rt.snapshot());
            let parsed_res = raw_trim.parse::<i128>();
            let Ok(parsed) = parsed_res else {
                set_last_settings_clamp_notice(if vi {
                    format!(
                        "Cảnh báo: Giá trị '{}' không phải là số nguyên hợp lệ — đã giữ nguyên cấu hình hiện tại.",
                        raw_trim
                    )
                } else {
                    format!(
                        "Warning: '{}' is not a valid integer — preserved current stored value.",
                        raw_trim
                    )
                });
                if let Some(ui) = ui_weak.upgrade() {
                    let snap_now = rt.snapshot();
                    sync_settings_tunable_text_inputs(&ui, &snap_now);
                    sync_window_projection(&ui, &st.borrow(), &snap_now, &pk, &md, &dbp);
                }
                return;
            };

            let (min_b, max_b, clamped_str) = match k {
                "evidence_handover_max_bytes" => {
                    let c = if parsed <= 0 {
                        MIN_EVIDENCE_HANDOVER_MAX_BYTES
                    } else if parsed > MAX_EVIDENCE_HANDOVER_MAX_BYTES as i128 {
                        MAX_EVIDENCE_HANDOVER_MAX_BYTES
                    } else {
                        clamp_evidence_handover_bytes(parsed as usize)
                    };
                    (
                        MIN_EVIDENCE_HANDOVER_MAX_BYTES as i128,
                        MAX_EVIDENCE_HANDOVER_MAX_BYTES as i128,
                        c.to_string(),
                    )
                }
                "reassessment_failure_threshold" => {
                    let c = if parsed <= 0 {
                        MIN_REASSESSMENT_FAILURE_THRESHOLD
                    } else if parsed > MAX_REASSESSMENT_FAILURE_THRESHOLD as i128 {
                        MAX_REASSESSMENT_FAILURE_THRESHOLD
                    } else {
                        clamp_reassessment_threshold(parsed as u32)
                    };
                    (
                        MIN_REASSESSMENT_FAILURE_THRESHOLD as i128,
                        MAX_REASSESSMENT_FAILURE_THRESHOLD as i128,
                        c.to_string(),
                    )
                }
                "translator_idle_timeout_secs" => {
                    let c = if parsed <= 0 {
                        MIN_TRANSLATOR_IDLE_TIMEOUT_SECS
                    } else if parsed > MAX_TRANSLATOR_IDLE_TIMEOUT_SECS as i128 {
                        MAX_TRANSLATOR_IDLE_TIMEOUT_SECS
                    } else {
                        clamp_translator_timeout_secs(parsed as u64)
                    };
                    (
                        MIN_TRANSLATOR_IDLE_TIMEOUT_SECS as i128,
                        MAX_TRANSLATOR_IDLE_TIMEOUT_SECS as i128,
                        c.to_string(),
                    )
                }
                "toast_duration_secs" => {
                    let c = if parsed <= 0 {
                        MIN_TOAST_DURATION_SECS
                    } else if parsed > MAX_TOAST_DURATION_SECS as i128 {
                        MAX_TOAST_DURATION_SECS
                    } else {
                        clamp_toast_duration_secs(parsed as u64)
                    };
                    (
                        MIN_TOAST_DURATION_SECS as i128,
                        MAX_TOAST_DURATION_SECS as i128,
                        c.to_string(),
                    )
                }
                "max_retained_journal_rows" => {
                    let c = if parsed <= 0 {
                        MIN_RETAINED_JOURNAL_ROWS
                    } else if parsed > UPPER_MAX_RETAINED_JOURNAL_ROWS as i128 {
                        UPPER_MAX_RETAINED_JOURNAL_ROWS
                    } else {
                        clamp_max_journal_rows(parsed as usize)
                    };
                    (
                        MIN_RETAINED_JOURNAL_ROWS as i128,
                        UPPER_MAX_RETAINED_JOURNAL_ROWS as i128,
                        c.to_string(),
                    )
                }
                "mobile_sync_port" => {
                    let c = if parsed < MIN_MOBILE_SYNC_PORT as i128 {
                        MIN_MOBILE_SYNC_PORT
                    } else if parsed > MAX_MOBILE_SYNC_PORT as i128 {
                        MAX_MOBILE_SYNC_PORT
                    } else {
                        clamp_mobile_sync_port(parsed as u16)
                    };
                    (
                        MIN_MOBILE_SYNC_PORT as i128,
                        MAX_MOBILE_SYNC_PORT as i128,
                        c.to_string(),
                    )
                }
                _ => (parsed, parsed, raw_trim.to_string()),
            };

            if parsed < min_b || parsed > max_b {
                set_last_settings_clamp_notice(if vi {
                    format!(
                        "Cảnh báo: Giá trị nhập ({}) nằm ngoài ngưỡng an toàn [{} .. {}] cho '{}' — đã tự động giới hạn về {}.",
                        parsed, min_b, max_b, k, clamped_str
                    )
                } else {
                    format!(
                        "Warning: Entered value ({}) was outside safe range [{} .. {}] for '{}' — clamped to {}.",
                        parsed, min_b, max_b, k, clamped_str
                    )
                });
            } else {
                set_last_settings_clamp_notice(String::new());
            }

            match rt.update_app_setting(k, &clamped_str) {
                Ok(_) => {
                    if let Some(ui) = ui_weak.upgrade() {
                        let snap_now = rt.snapshot();
                        sync_settings_tunable_text_inputs(&ui, &snap_now);
                        ui.set_settings_feedback(SharedString::from(if vi {
                            format!("Đã lưu '{}' = {} vào SQLite (giữ nguyên khi tắt/mở lại ứng dụng).", k, clamped_str)
                        } else {
                            format!("Saved '{}' = {} to SQLite (persists across restarts).", k, clamped_str)
                        }));
                        sync_window_projection(&ui, &st.borrow(), &snap_now, &pk, &md, &dbp);
                    }
                }
                Err(e) => {
                    set_last_settings_clamp_notice(e);
                    if let Some(ui) = ui_weak.upgrade() {
                        let snap_now = rt.snapshot();
                        sync_settings_tunable_text_inputs(&ui, &snap_now);
                        sync_window_projection(&ui, &st.borrow(), &snap_now, &pk, &md, &dbp);
                    }
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_commit_budget_limit(move |budget_key, raw_val| {
            let k = budget_key.as_str().trim();
            let raw_trim = raw_val.as_str().trim();
            let vi = is_vi(&rt.snapshot());
            let Ok(parsed) = raw_trim.parse::<i64>() else {
                set_last_settings_clamp_notice(if vi {
                    format!(
                        "Cảnh báo: Trần ngân sách '{}' không hợp lệ — đã giữ nguyên giá trị hiện tại.",
                        raw_trim
                    )
                } else {
                    format!(
                        "Warning: Invalid budget cap '{}' — preserved current limit.",
                        raw_trim
                    )
                });
                if let Some(ui) = ui_weak.upgrade() {
                    let snap_now = rt.snapshot();
                    sync_settings_tunable_text_inputs(&ui, &snap_now);
                    sync_window_projection(&ui, &st.borrow(), &snap_now, &pk, &md, &dbp);
                }
                return;
            };

            let clamped = if parsed < MIN_SHARED_BUDGET_LIMIT as i64 {
                MIN_SHARED_BUDGET_LIMIT
            } else if parsed > MAX_SHARED_BUDGET_LIMIT as i64 {
                MAX_SHARED_BUDGET_LIMIT
            } else {
                clamp_shared_budget_limit(parsed as i32)
            };

            if parsed < MIN_SHARED_BUDGET_LIMIT as i64 || parsed > MAX_SHARED_BUDGET_LIMIT as i64 {
                set_last_settings_clamp_notice(if vi {
                    format!(
                        "Cảnh báo: Trần ngân sách nhập ({}) nằm ngoài phạm vi hữu hạn bắt buộc [{} .. {}] (không cho phép 0 hoặc vô hạn) — đã giới hạn về {}.",
                        parsed, MIN_SHARED_BUDGET_LIMIT, MAX_SHARED_BUDGET_LIMIT, clamped
                    )
                } else {
                    format!(
                        "Warning: Budget cap ({}) was outside mandatory finite range [{} .. {}] (0 or unlimited prohibited) — clamped to {}.",
                        parsed, MIN_SHARED_BUDGET_LIMIT, MAX_SHARED_BUDGET_LIMIT, clamped
                    )
                });
            } else {
                set_last_settings_clamp_notice(String::new());
            }

            match rt.update_shared_budget_limit(k, clamped) {
                Ok(rec) => {
                    if let Some(ui) = ui_weak.upgrade() {
                        let snap_now = rt.snapshot();
                        sync_settings_tunable_text_inputs(&ui, &snap_now);
                        ui.set_settings_feedback(SharedString::from(if vi {
                            format!(
                                "Đã lưu trần ngân sách '{}' = {} vào SQLite (đã dùng: {}).",
                                rec.key, rec.limit, rec.used
                            )
                        } else {
                            format!(
                                "Saved shared budget '{}' cap = {} to SQLite (used: {}).",
                                rec.key, rec.limit, rec.used
                            )
                        }));
                        sync_window_projection(&ui, &st.borrow(), &snap_now, &pk, &md, &dbp);
                    }
                }
                Err(e) => {
                    set_last_settings_clamp_notice(e);
                    if let Some(ui) = ui_weak.upgrade() {
                        let snap_now = rt.snapshot();
                        sync_settings_tunable_text_inputs(&ui, &snap_now);
                        sync_window_projection(&ui, &st.borrow(), &snap_now, &pk, &md, &dbp);
                    }
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_reset_budgets_used(move || {
            let vi = is_vi(&rt.snapshot());
            match rt.reset_shared_budgets_used() {
                Ok(()) => {
                    if let Some(ui) = ui_weak.upgrade() {
                        let snap_now = rt.snapshot();
                        ui.set_settings_feedback(SharedString::from(if vi {
                            "Đã đặt lại toàn bộ số lần đã dùng của 5 ngân sách chung về 0."
                        } else {
                            "Reset all 5 shared execution budget used counters to 0."
                        }));
                        sync_window_projection(&ui, &st.borrow(), &snap_now, &pk, &md, &dbp);
                    }
                }
                Err(e) => {
                    set_last_settings_clamp_notice(e);
                    if let Some(ui) = ui_weak.upgrade() {
                        sync_window_projection(&ui, &st.borrow(), &rt.snapshot(), &pk, &md, &dbp);
                    }
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_restore_default_budget_limits(move || {
            let vi = is_vi(&rt.snapshot());
            if rt.reset_shared_budget_limits().is_ok() {
                set_last_settings_clamp_notice(String::new());
                if let Some(ui) = ui_weak.upgrade() {
                    let snap_now = rt.snapshot();
                    sync_settings_tunable_text_inputs(&ui, &snap_now);
                    ui.set_settings_feedback(SharedString::from(if vi {
                        "Đã khôi phục trần ngân sách chung về mặc định 5 / 5 / 3 / 3 / 2."
                    } else {
                        "Restored shared execution budget caps to default 5 / 5 / 3 / 3 / 2."
                    }));
                    sync_window_projection(&ui, &st.borrow(), &snap_now, &pk, &md, &dbp);
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_browse_default_workspace_folder(move || {
            let init_dir = rt.snapshot().app_settings.default_workspace_path;
            let weak_cb = ui_weak.clone();
            let rt_cb = Arc::clone(&rt);
            let pk_cb = Arc::clone(&pk);
            let md_cb = Arc::clone(&md);
            let dbp_cb = Arc::clone(&dbp);
            rt.spawn_default_workspace_browser(init_dir, move |picked| {
                if let Some(folder) = picked {
                    let _ = rt_cb.update_app_setting("default_workspace_path", &folder);
                    let snap = rt_cb.snapshot();
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = weak_cb.upgrade() {
                            ui.set_settings_feedback(SharedString::from(if is_vi(&snap) {
                                format!("Đã cập nhật thư mục làm việc mặc định thành '{}'.", folder)
                            } else {
                                format!("Default workspace path updated to '{}'.", folder)
                            }));
                            sync_runtime_projection(&ui, &snap, &pk_cb, &md_cb, &dbp_cb);
                        }
                    });
                }
            });
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_reset_settings_default(move || {
            let _ = rt.set_execution_mode(ExecutionMode::ManualTaskExecution);
            if let Ok(reset_cfg) = rt.reset_app_settings_to_default() {
                set_last_settings_clamp_notice(String::new());
                let mut s = st.borrow_mut();
                s.inspector_collapsed = reset_cfg.inspector_collapsed;
                let snap = rt.snapshot();
                let vi = is_vi(&snap);
                if let Some(ui) = ui_weak.upgrade() {
                    sync_settings_tunable_text_inputs(&ui, &snap);
                    ui.set_settings_feedback(SharedString::from(if vi {
                        "Đã khôi phục toàn bộ cài đặt & hằng số vận hành (3600 B, 2 lần, 5/5/3/3/2, 180s, 6s, 2000 dòng) về mặc định an toàn và lưu vào SQLite."
                    } else {
                        "All preferences & tunable constants (3600 B, 2 failures, 5/5/3/3/2, 180s, 6s, 2000 rows) reset to safe defaults and persisted to SQLite."
                    }));
                    sync_window_projection(&ui, &s, &snap, &pk, &md, &dbp);
                }
            }
        });
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_save_settings_changes(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let snap_before = rt.snapshot();
                let vi_before = is_vi(&snap_before);
                let cur = snap_before.app_settings;
                let mut clamp_notes: Vec<String> = Vec::new();

                let parse_and_clamp_usize =
                    |raw: &str, min_v: usize, max_v: usize, fallback: usize, key_lbl: &str, notes: &mut Vec<String>| -> usize {
                        match raw.trim().parse::<i128>() {
                            Ok(n) => {
                                if n < min_v as i128 || n > max_v as i128 {
                                    let c = if n <= 0 {
                                        min_v
                                    } else if n > max_v as i128 {
                                        max_v
                                    } else {
                                        (n as usize).clamp(min_v, max_v)
                                    };
                                    notes.push(if vi_before {
                                        format!("Cảnh báo: '{}' ({}) đã được giới hạn an toàn về {} [{}..{}].", key_lbl, n, c, min_v, max_v)
                                    } else {
                                        format!("Warning: '{}' ({}) clamped to {} [{}..{}].", key_lbl, n, c, min_v, max_v)
                                    });
                                    c
                                } else {
                                    (n as usize).clamp(min_v, max_v)
                                }
                            }
                            Err(_) => fallback,
                        }
                    };
                let parse_and_clamp_u64 =
                    |raw: &str, min_v: u64, max_v: u64, fallback: u64, key_lbl: &str, notes: &mut Vec<String>| -> u64 {
                        match raw.trim().parse::<i128>() {
                            Ok(n) => {
                                if n < min_v as i128 || n > max_v as i128 {
                                    let c = if n <= 0 {
                                        min_v
                                    } else if n > max_v as i128 {
                                        max_v
                                    } else {
                                        (n as u64).clamp(min_v, max_v)
                                    };
                                    notes.push(if vi_before {
                                        format!("Cảnh báo: '{}' ({}) đã được giới hạn an toàn về {} [{}..{}].", key_lbl, n, c, min_v, max_v)
                                    } else {
                                        format!("Warning: '{}' ({}) clamped to {} [{}..{}].", key_lbl, n, c, min_v, max_v)
                                    });
                                    c
                                } else {
                                    (n as u64).clamp(min_v, max_v)
                                }
                            }
                            Err(_) => fallback,
                        }
                    };

                let ev_bytes = parse_and_clamp_usize(
                    ui.get_settings_evidence_handover_bytes_input().as_str(),
                    MIN_EVIDENCE_HANDOVER_MAX_BYTES,
                    MAX_EVIDENCE_HANDOVER_MAX_BYTES,
                    cur.evidence_handover_max_bytes,
                    "evidence_handover_max_bytes",
                    &mut clamp_notes,
                );
                let reassess_thresh = parse_and_clamp_usize(
                    ui.get_settings_reassessment_threshold_input().as_str(),
                    MIN_REASSESSMENT_FAILURE_THRESHOLD as usize,
                    MAX_REASSESSMENT_FAILURE_THRESHOLD as usize,
                    cur.reassessment_failure_threshold as usize,
                    "reassessment_failure_threshold",
                    &mut clamp_notes,
                ) as u32;
                let tr_timeout = parse_and_clamp_u64(
                    ui.get_settings_translator_timeout_input().as_str(),
                    MIN_TRANSLATOR_IDLE_TIMEOUT_SECS,
                    MAX_TRANSLATOR_IDLE_TIMEOUT_SECS,
                    cur.translator_idle_timeout_secs,
                    "translator_idle_timeout_secs",
                    &mut clamp_notes,
                );
                let toast_secs = parse_and_clamp_u64(
                    ui.get_settings_toast_duration_input().as_str(),
                    MIN_TOAST_DURATION_SECS,
                    MAX_TOAST_DURATION_SECS,
                    cur.toast_duration_secs,
                    "toast_duration_secs",
                    &mut clamp_notes,
                );
                let journal_rows = parse_and_clamp_usize(
                    ui.get_settings_max_journal_rows_input().as_str(),
                    MIN_RETAINED_JOURNAL_ROWS,
                    UPPER_MAX_RETAINED_JOURNAL_ROWS,
                    cur.max_retained_journal_rows,
                    "max_retained_journal_rows",
                    &mut clamp_notes,
                );
                let mobile_port = parse_and_clamp_usize(
                    ui.get_settings_mobile_sync_port_input().as_str(),
                    MIN_MOBILE_SYNC_PORT as usize,
                    MAX_MOBILE_SYNC_PORT as usize,
                    cur.mobile_sync_port as usize,
                    "mobile_sync_port",
                    &mut clamp_notes,
                ) as u16;

                let budget_inputs = [
                    ("planning_revision", ui.get_settings_budget_planning_rev_input().to_string()),
                    ("implementation_revision", ui.get_settings_budget_impl_rev_input().to_string()),
                    ("dynamic_replanning", ui.get_settings_budget_dyn_replan_input().to_string()),
                    ("transport_retry", ui.get_settings_budget_transport_retry_input().to_string()),
                    ("reassessment", ui.get_settings_budget_reassessment_input().to_string()),
                ];
                for (bkey, braw) in budget_inputs {
                    if let Ok(n) = braw.trim().parse::<i64>() {
                        let clamped = if n < MIN_SHARED_BUDGET_LIMIT as i64 {
                            MIN_SHARED_BUDGET_LIMIT
                        } else if n > MAX_SHARED_BUDGET_LIMIT as i64 {
                            MAX_SHARED_BUDGET_LIMIT
                        } else {
                            clamp_shared_budget_limit(n as i32)
                        };
                        if n < MIN_SHARED_BUDGET_LIMIT as i64 || n > MAX_SHARED_BUDGET_LIMIT as i64 {
                            clamp_notes.push(if vi_before {
                                format!(
                                    "Cảnh báo: Trần ngân sách '{}' ({}) đã được giới hạn về {} [{}..{}].",
                                    bkey, n, clamped, MIN_SHARED_BUDGET_LIMIT, MAX_SHARED_BUDGET_LIMIT
                                )
                            } else {
                                format!(
                                    "Warning: Budget '{}' ({}) clamped to {} [{}..{}].",
                                    bkey, n, clamped, MIN_SHARED_BUDGET_LIMIT, MAX_SHARED_BUDGET_LIMIT
                                )
                            });
                        }
                        let cur_lim = snap_before
                            .budgets
                            .iter()
                            .find(|b| b.key == bkey)
                            .map(|b| b.limit)
                            .unwrap_or(clamped);
                        if cur_lim != clamped {
                            let _ = rt.update_shared_budget_limit(bkey, clamped);
                        }
                    }
                }

                set_last_settings_clamp_notice(clamp_notes.join("\n"));

                let rec = AppSettingsRecord {
                    language: if ui.get_settings_language_index() == 1 { "vi".into() } else { "en".into() },
                    startup_behavior: match ui.get_settings_startup_index() {
                        1 => "interaction".into(),
                        2 => "workflows".into(),
                        _ => "restore".into(),
                    },
                    last_active_page: st.borrow().page.as_index(),
                    auto_save_layout: ui.get_settings_auto_save_layout(),
                    inspector_collapsed: st.borrow().inspector_collapsed,
                    notifications_enabled: ui.get_settings_notifications(),
                    sound_notifications_enabled: ui.get_settings_sound_notifications(),
                    default_workspace_path: {
                        let p = ui.get_settings_default_workspace_path().to_string();
                        if p.trim().is_empty() { cur.default_workspace_path } else { p }
                    },
                    keep_logs_days: match ui.get_settings_keep_logs_index() {
                        0 => "7d".into(),
                        2 => "90d".into(),
                        _ => "30d".into(),
                    },
                    workflow_layout_style: if ui.get_settings_wf_style_index() == 1 {
                        "compact".into()
                    } else {
                        "horizontal".into()
                    },
                    auto_sequence_highlight: ui.get_settings_auto_sequence(),
                    notify_on_handoff: ui.get_settings_notify_handoff(),
                    confirm_external_commands: ui.get_settings_confirm_commands(),
                    confirm_dependency_changes: ui.get_settings_confirm_deps(),
                    vcp_local_commit_enabled: ui.get_settings_vcp_local_commit(),
                    diagnostics_level: match ui.get_settings_diag_level_index() {
                        0 => "minimal".into(),
                        2 => "verbose".into(),
                        _ => "standard".into(),
                    },
                    bridge_docs_enabled: ui.get_settings_bridge_docs_enabled(),
                    bridge_docs_folder: sanitize_bridge_docs_folder(
                        ui.get_settings_bridge_docs_folder().as_str(),
                    ),
                    bridge_docs_auto_gitignore: ui.get_settings_bridge_docs_auto_gitignore(),
                    evidence_handover_max_bytes: ev_bytes,
                    reassessment_failure_threshold: reassess_thresh,
                    translator_idle_timeout_secs: tr_timeout,
                    toast_duration_secs: toast_secs,
                    max_retained_journal_rows: journal_rows,
                    mobile_sync_enabled: ui.get_settings_mobile_sync_enabled(),
                    mobile_sync_port: mobile_port,
                    mobile_ntfy_enabled: ui.get_settings_mobile_ntfy_enabled(),
                    mobile_ntfy_server: sanitize_mobile_ntfy_server(
                        ui.get_settings_mobile_ntfy_server().as_str(),
                    ),
                    mobile_ntfy_topic: {
                        let t = ui.get_settings_mobile_ntfy_topic().to_string();
                        if t.trim().is_empty() {
                            cur.mobile_ntfy_topic
                        } else {
                            sanitize_mobile_ntfy_topic(&t)
                        }
                    },
                    desktop_banner_enabled: ui.get_settings_desktop_banner_enabled(),
                    quiet_hours_enabled: ui.get_settings_quiet_hours_enabled(),
                    quiet_hours_start: sanitize_hhmm_time(
                        ui.get_settings_quiet_hours_start().as_str(),
                        "23:00",
                    ),
                    quiet_hours_end: sanitize_hhmm_time(
                        ui.get_settings_quiet_hours_end().as_str(),
                        "07:00",
                    ),
                    quiet_hours_allow_n4: ui.get_settings_quiet_hours_allow_n4(),
                    notify_agent_reply: ui.get_settings_notify_agent_reply(),
                    notify_plan_ready: ui.get_settings_notify_plan_ready(),
                    notify_permission_wait: ui.get_settings_notify_permission_wait(),
                    notify_scope_expansion: ui.get_settings_notify_scope_expansion(),
                    notify_user_acceptance: ui.get_settings_notify_user_acceptance(),
                    notify_workflow_done_or_blocked: ui.get_settings_notify_workflow_done_or_blocked(),
                    notify_connection_issue: ui.get_settings_notify_connection_issue(),
                    notify_internal_n0: ui.get_settings_notify_internal_n0(),
                };
                match rt.save_app_settings(&rec) {
                    Ok(_) => {
                        let snap = rt.snapshot();
                        let vi = is_vi(&snap);
                        sync_settings_tunable_text_inputs(&ui, &snap);
                        ui.set_settings_feedback(SharedString::from(if vi {
                            "Đã lưu cấu hình & hằng số vận hành vào SQLite (duy trì bền vững khi chuyển trang và khởi động lại)."
                        } else {
                            "Configuration & operational constants saved to SQLite (persists across page switches and restarts)."
                        }));
                        sync_window_projection(&ui, &st.borrow(), &snap, &pk, &md, &dbp);
                        sync_notification_center_ui(&ui, &snap.app_settings, &dbp);
                        show_action_toast(
                            &ui,
                            "green",
                            if vi { "Đã lưu cài đặt" } else { "Settings saved" },
                            "",
                        );
                    }
                    Err(e) => {
                        ui.set_settings_feedback(SharedString::from(e));
                    }
                }
            }
        });
    }

    // Stage 3 Deliverable 3 + Stage 4A AUD-05: Non-Blocking Safe Finished/Draft Task Cleanup Callback (`Settings -> Advanced`)
    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_cleanup_finished_tasks(move |include_drafts| {
            let ui_done = ui_weak.clone();
            let rt_done = Arc::clone(&rt);
            let pk_done = Arc::clone(&pk);
            let md_done = Arc::clone(&md);
            let dbp_done = Arc::clone(&dbp);
            let spawn_res = rt.spawn_settings_blocking_job(
                "cleaning_tasks",
                move |rt_w| rt_w.cleanup_finished_and_draft_tasks(include_drafts),
                move |res| {
                    let _ = slint::invoke_from_event_loop(move || {
                        let snap = rt_done.snapshot();
                        let vi = is_vi(&snap);
                        if let Some(ui) = ui_done.upgrade() {
                            match res {
                                Ok(removed_count) => {
                                    ui.set_selected_node_index(-1);
                                    let msg = if removed_count == 0 {
                                        if vi {
                                            "Không có quy trình/tác vụ đã kết thúc (hoặc nháp chưa chạy) nào cần dọn dẹp.".to_string()
                                        } else {
                                            "No finished (or unstarted draft) tasks found to clean up.".to_string()
                                        }
                                    } else if vi {
                                        format!(
                                            "Đã dọn sạch {} quy trình/tác vụ cũ an toàn (giữ nguyên 100% phiên kết nối 5 Slot và ngân sách 5/5/3/3/2).",
                                            removed_count
                                        )
                                    } else {
                                        format!(
                                            "Safely cleaned up {} finished/draft task(s) (100% of 5-Slot sessions and 5/5/3/3/2 budgets preserved).",
                                            removed_count
                                        )
                                    };
                                    ui.set_settings_feedback(SharedString::from(msg));
                                    sync_runtime_projection(&ui, &snap, &pk_done, &md_done, &dbp_done);
                                }
                                Err(err) => {
                                    ui.set_settings_feedback(SharedString::from(err));
                                    sync_runtime_projection(&ui, &snap, &pk_done, &md_done, &dbp_done);
                                }
                            }
                        }
                    });
                },
            );
            if let Err(err) = spawn_res {
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_settings_feedback(SharedString::from(err));
                }
            } else {
                let mut s = st.borrow_mut();
                s.selected_node_index = -1;
                s.selected_artifact_index = 0;
            }
        });
    }

    // Phase 4 Governance Callbacks (Deterministic Rust Engine — Zero AI Calls)
    // DEF-P5-02: Bind governance checks & Task write-approval requests to the active orchestrated
    // task's real (project_id, workspace_path, task_id, target_paths) whenever an orchestrated task exists.
    fn active_governance_task_context(
        snap: &RuntimeSnapshot,
        fallback_proj: &str,
        fallback_ws: &str,
    ) -> (String, String, String, Vec<String>) {
        let active_tid = snap.orchestration.control.active_task_id.as_str();
        let active_task = if !active_tid.is_empty() {
            snap.orchestration
                .tasks
                .iter()
                .find(|t| t.task_id == active_tid)
                .or_else(|| snap.orchestration.tasks.first())
        } else {
            snap.orchestration.tasks.first()
        };
        if let Some(task) = active_task {
            let paths = if task.target_paths.is_empty() {
                vec![format!(
                    "{}\\src\\sample_change.rs",
                    task.workspace_path.trim_end_matches('\\')
                )]
            } else {
                task.target_paths.clone()
            };
            (
                task.project_id.clone(),
                task.workspace_path.clone(),
                task.task_id.clone(),
                paths,
            )
        } else {
            (
                fallback_proj.to_string(),
                fallback_ws.to_string(),
                "phase4-check".to_string(),
                vec![format!(
                    "{}\\src\\sample_change.rs",
                    fallback_ws.trim_end_matches('\\')
                )],
            )
        }
    }

    fn refresh_active_task_handover_after_approval_change(rt: &RuntimeManager) {
        let snap = rt.snapshot();
        let active_tid = snap.orchestration.control.active_task_id.as_str();
        let target_op = snap
            .orchestration
            .operations
            .iter()
            .find(|o| {
                (active_tid.is_empty() || o.task_id == active_tid)
                    && o.kind.is_write_capable()
                    && !matches!(o.state, OperationState::Completed | OperationState::Cancelled)
            })
            .or_else(|| {
                snap.orchestration.operations.iter().find(|o| {
                    (active_tid.is_empty() || o.task_id == active_tid)
                        && (o.state.is_queue_dispatchable() || o.state == OperationState::Waiting)
                })
            });
        if let Some(op) = target_op {
            let _ = rt.evaluate_handover_for_operation(&op.operation_id, false);
        }
    }

    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        ui.on_select_slot_role(move |slot_idx, _opt_idx, role_id| {
            let slot_id = SlotId::from_index(slot_idx);
            let next_role = agent_role_from_str(role_id.as_str());
            let ws = current_workspace(&rt);
            match rt.set_slot_assigned_role(slot_id, next_role, &ws) {
                Ok(applied) => {
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_gov_reconcile_feedback_error(false);
                        ui.set_gov_reconcile_feedback(SharedString::from(format!(
                            "Assigned role switched to '{}' (stale approvals revoked; model unchanged).",
                            applied.label()
                        )));
                    }
                }
                Err(err) => {
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_gov_reconcile_feedback_error(true);
                        ui.set_gov_reconcile_feedback(SharedString::from(err));
                    }
                }
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        ui.on_gov_reconcile_ownership(move |idx, note| {
            let slot_id = SlotId::from_index(idx);
            let ws = current_workspace(&rt);
            let note_str = note.to_string();
            let ui_done = ui_weak.clone();
            if let Err(err) =
                rt.spawn_reconcile_ownership_async(slot_id, note_str, ws, move |res| {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = ui_done.upgrade() {
                            match res {
                                Ok(released_count) => {
                                    ui.set_gov_reconcile_note(SharedString::new());
                                    ui.set_gov_reconcile_feedback_error(false);
                                    ui.set_gov_reconcile_feedback(SharedString::from(format!(
                                        "Reconciled {} workspace ownership hold(s) safely (no auto-replay).",
                                        released_count
                                    )));
                                }
                                Err(e) => {
                                    ui.set_gov_reconcile_feedback_error(true);
                                    ui.set_gov_reconcile_feedback(SharedString::from(e));
                                }
                            }
                        }
                    });
                })
            {
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_gov_reconcile_feedback_error(true);
                    ui.set_gov_reconcile_feedback(SharedString::from(err));
                }
            }
        });
    }
    {
        let rt = Arc::clone(&runtime);
        ui.on_gov_request_write_approval(move |idx| {
            let slot_id = SlotId::from_index(idx);
            let snap = rt.snapshot();
            let (_, sel_proj) = selected_project_from_snap(&snap);
            let (proj, ws, task_id, target_paths) =
                active_governance_task_context(&snap, &sel_proj.name, &sel_proj.workspace_path);
            let _ = rt.request_governance_approval(
                slot_id,
                "write_workspace_source",
                &proj,
                &ws,
                &task_id,
                ApprovalScope::Task,
                &format!(
                    "Requested bounded Task-scoped source write permission for {} on {} ({}, scope: {})",
                    slot_id.display_name(),
                    proj,
                    task_id,
                    target_paths.join(", ")
                ),
                vec![],
            );
        });
    }
    {
        let rt = Arc::clone(&runtime);
        ui.on_gov_approve_request(move |approval_id| {
            let _ = rt.decide_governance_approval(
                approval_id.as_str(),
                ApprovalActor::ProductAuthorityUi,
                ApprovalStatus::Approved,
                None,
                "Explicitly approved by Product Authority via Bridge V2 Governance UI.",
            );
            refresh_active_task_handover_after_approval_change(&rt);
        });
    }
    {
        let rt = Arc::clone(&runtime);
        ui.on_gov_approve_conditional(move |approval_id| {
            let _ = rt.decide_governance_approval(
                approval_id.as_str(),
                ApprovalActor::ProductAuthorityUi,
                ApprovalStatus::ConditionallyApproved,
                Some(vec![ApprovalCondition {
                    condition_id: "cond-src-verified".into(),
                    description: "Restrict writes to src/ and require independent verification".into(),
                    allowed_path_prefixes: vec!["src/".into()],
                    requires_independent_verification: true,
                    satisfied: true,
                }]),
                "Conditionally approved by Product Authority (src/ path scope + independent verification).",
            );
            refresh_active_task_handover_after_approval_change(&rt);
        });
    }
    {
        let rt = Arc::clone(&runtime);
        ui.on_gov_reject_request(move |approval_id| {
            let _ = rt.decide_governance_approval(
                approval_id.as_str(),
                ApprovalActor::ProductAuthorityUi,
                ApprovalStatus::Rejected,
                None,
                "Explicitly rejected by Product Authority via Bridge V2 Governance UI.",
            );
            refresh_active_task_handover_after_approval_change(&rt);
        });
    }
    {
        let rt = Arc::clone(&runtime);
        ui.on_gov_revoke_request(move |approval_id| {
            let _ = rt.decide_governance_approval(
                approval_id.as_str(),
                ApprovalActor::ProductAuthorityUi,
                ApprovalStatus::Revoked,
                None,
                "Explicitly revoked by Product Authority via Bridge V2 Governance UI.",
            );
            refresh_active_task_handover_after_approval_change(&rt);
        });
    }

    // Stage 3.2 Callbacks: Quota Refresh, Audio/Toast Test & Navigation, and `.bridge/` Workspace Helpers
    {
        let rt = Arc::clone(&runtime);
        ui.on_refresh_quotas(move || {
            rt.refresh_all_quotas(current_workspace(&rt));
        });
    }
    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        ui.on_test_notification(move || {
            let snap = rt.snapshot();
            let vi = is_vi(&snap);
            if let Some(ui) = ui_weak.upgrade() {
                let mut test_cfg = snap.app_settings.clone();
                // Ensure the explicit Test button always demonstrates the toast card even if toggle was temporarily off,
                // while playing chime when `sound_notifications_enabled` is ON (or playing once on explicit user click).
                test_cfg.notifications_enabled = true;
                play_notification_chime("green");
                test_cfg.sound_notifications_enabled = false; // already played once above
                let ev = AppNotificationEvent {
                    tone: "green".into(),
                    title: if vi {
                        "Chuông báo & Thông báo hoạt động tốt!".into()
                    } else {
                        "Audio Chime & Corner Toast Active!".into()
                    },
                    body: if vi {
                        "Bridge V2 sẽ báo âm thanh nhẹ và hiện thẻ góc dưới phải mỗi khi Agent trả lời xong hoặc quy trình cần bạn xử lý.".into()
                    } else {
                        "Bridge V2 will chime and show a bottom-right card whenever an agent reply or workflow needs attention.".into()
                    },
                    target_page: 0,
                    target_slot: -1,
                    target_task_id: String::new(),
                    target_turn_id: String::new(),
                    target_plan_uid: String::new(),
                    allow_sound_and_lockscreen: true,
                };
                trigger_app_notification(&ui, &test_cfg, &ev);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_toast_dismissed(move || {
            TOAST_GENERATION.fetch_add(1, Ordering::SeqCst);
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_toast_visible(false);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let drafts = Rc::clone(&draft_store);
        let dbp = Arc::clone(&db_path_str);
        ui.on_toast_clicked(move || {
            TOAST_GENERATION.fetch_add(1, Ordering::SeqCst);
            if let Some(ui) = ui_weak.upgrade() {
                let target_page = ui.get_toast_target_page();
                let target_slot = ui.get_toast_target_slot();
                let nav_target = last_toast_nav_target()
                    .lock()
                    .map(|g| g.clone())
                    .unwrap_or_default();
                ui.set_toast_visible(false);
                if target_page >= 0 && target_page <= 4 {
                    if target_page == 1 && !nav_target.task_id.is_empty() {
                        let _ = rt.select_orchestrated_task(&nav_target.task_id);
                        focus_workflow_task_for_deep_link(&nav_target.task_id, &nav_target.turn_id);
                    }
                    let snap = rt.snapshot();
                    let mut s = st.borrow_mut();
                    if target_page == 0 && target_slot >= 0 && target_slot < 5 {
                        let prev_slot = SlotId::from_index(s.interaction_target_index as i32);
                        let next_slot = SlotId::from_index(target_slot);
                        let prev_sid = slot_bound_session_key(snap.slot(prev_slot));
                        drafts.borrow_mut().set(
                            prev_slot,
                            prev_sid,
                            ui.get_interaction_draft().to_string(),
                        );
                        s.interaction_group_chat = false;
                        s.interaction_target_index = next_slot.as_index();
                        let next_sid = slot_bound_session_key(snap.slot(next_slot));
                        ui.set_interaction_draft(SharedString::from(
                            drafts.borrow().get(next_slot, next_sid),
                        ));
                        if !nav_target.plan_uid.is_empty() && next_slot == SlotId::Codex {
                            match prepare_plan_focus_in_codex_slot(&snap, &nav_target.plan_uid, is_vi(&snap)) {
                                Ok(_) => {
                                    ui.set_link_feedback(SharedString::new());
                                    ui.set_interaction_focus_plan_uid(SharedString::from(
                                        nav_target.plan_uid.as_str(),
                                    ));
                                    ui.set_interaction_focus_plan_seq(
                                        ui.get_interaction_focus_plan_seq().wrapping_add(1),
                                    );
                                }
                                Err(msg) => {
                                    ui.set_interaction_focus_plan_uid(SharedString::new());
                                    if !msg.is_empty() {
                                        ui.set_link_feedback(SharedString::from(msg));
                                    }
                                }
                            }
                        }
                    } else if target_page == 1 && !nav_target.task_id.is_empty() {
                        s.selected_node_index = -1;
                        s.inspector_collapsed = false;
                    }
                    s.page = AppPage::from_index(target_page);
                    let _ = rt.update_app_setting("last_active_page", &s.page.as_index().to_string());
                    sync_window_projection(&ui, &s, &snap, &pk, &md, &dbp);
                    if target_page == 1 && !nav_target.task_id.is_empty() {
                        if let Ok(tree_st) = workflow_tree_ui_state().lock() {
                            let pan_y = compute_tree_pan_y_for_step_or_turn(
                                &tree_st,
                                &nav_target.task_id,
                                &nav_target.turn_id,
                                ui.get_wf_zoom_percent(),
                            );
                            ui.set_wf_pan_x(0.0);
                            ui.set_wf_pan_y(pan_y);
                        }
                    }
                }
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_ensure_bridge_gitignore(move || {
            let vi = is_vi(&rt.snapshot());
            let msg = match rt.ensure_active_project_bridge_gitignore() {
                Ok(true) => {
                    if vi {
                        "Đã thêm thư mục hồ sơ `.bridge/` vào `.gitignore` của dự án hiện tại.".to_string()
                    } else {
                        "Added `.bridge/` folder entry to the active project's `.gitignore`.".to_string()
                    }
                }
                Ok(false) => {
                    if vi {
                        "Thư mục `.bridge/` đã có sẵn trong `.gitignore` (hoặc dự án chưa khởi tạo Git).".to_string()
                    } else {
                        "`.bridge/` is already ignored in `.gitignore` (or workspace is not a Git repository).".to_string()
                    }
                }
                Err(e) => e,
            };
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_settings_feedback(SharedString::from(msg));
                sync_window_projection(&ui, &st.borrow(), &rt.snapshot(), &pk, &md, &dbp);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_sync_bridge_docs(move || {
            let ui_done = ui_weak.clone();
            let rt_done = Arc::clone(&rt);
            let pk_done = Arc::clone(&pk);
            let md_done = Arc::clone(&md);
            let dbp_done = Arc::clone(&dbp);
            if let Err(err) = rt.spawn_settings_blocking_job(
                "syncing_bridge_docs",
                move |rt_w| rt_w.sync_all_project_bridge_documents(),
                move |res| {
                    let _ = slint::invoke_from_event_loop(move || {
                        let snap = rt_done.snapshot();
                        let vi = is_vi(&snap);
                        let msg = match res {
                            Ok(count) => {
                                if vi {
                                    format!(
                                        "Đã đồng bộ danh mục `INDEX.md` và {} hồ sơ kế hoạch trong thư mục dự án.",
                                        count
                                    )
                                } else {
                                    format!(
                                        "Synchronized `INDEX.md` and {} plan folder(s) inside the active workspace.",
                                        count
                                    )
                                }
                            }
                            Err(e) => e,
                        };
                        if let Some(ui) = ui_done.upgrade() {
                            ui.set_settings_feedback(SharedString::from(msg.as_str()));
                            sync_runtime_projection(&ui, &snap, &pk_done, &md_done, &dbp_done);
                            show_action_toast(
                                &ui,
                                "green",
                                if vi { "Đã đồng bộ hồ sơ .bridge" } else { "Synced .bridge docs" },
                                "",
                            );
                        }
                    });
                },
            ) {
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_settings_feedback(SharedString::from(err));
                }
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        ui.on_open_bridge_docs_folder(move || {
            let vi = is_vi(&rt.snapshot());
            match rt.prepare_active_project_bridge_folder() {
                Ok(dir) => {
                    #[cfg(windows)]
                    {
                        let _ = std::process::Command::new("explorer.exe")
                            .arg(&dir)
                            .spawn();
                    }
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_settings_feedback(SharedString::from(if vi {
                            format!("Đã mở thư mục hồ sơ đa kế hoạch: {}", dir.display())
                        } else {
                            format!("Opened multi-plan folder: {}", dir.display())
                        }));
                    }
                }
                Err(e) => {
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.set_settings_feedback(SharedString::from(e));
                    }
                }
            }
        });
    }

    // Stage M1 Mobile Sync & QR Pairing Callbacks (`Settings -> 2. Kết nối`)
    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        let mc = Arc::clone(&mobile_ctrl);
        ui.on_regenerate_mobile_pairing(move || {
            let _ = mc.regenerate_pairing_session();
            let snap = rt.snapshot();
            let vi = is_vi(&snap);
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_settings_feedback(SharedString::from(if vi {
                    "Đã tạo mã QR và mã PIN ghép đôi 6 số mới (hiệu lực 5 phút)."
                } else {
                    "Generated a new one-time QR code and 6-digit pairing PIN (5-min TTL)."
                }));
                sync_runtime_projection(&ui, &snap, &pk, &md, &dbp);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        let mc = Arc::clone(&mobile_ctrl);
        ui.on_revoke_mobile_devices(move || {
            let snap = rt.snapshot();
            let vi = is_vi(&snap);
            let msg = match mc.revoke_all_devices() {
                Ok(n) => {
                    if vi {
                        format!("Đã thu hồi quyền truy cập của {} thiết bị iPhone đã ghép đôi.", n)
                    } else {
                        format!("Revoked access for {} paired iPhone device(s).", n)
                    }
                }
                Err(e) => e,
            };
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_settings_feedback(SharedString::from(msg));
                sync_runtime_projection(&ui, &snap, &pk, &md, &dbp);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        let mc = Arc::clone(&mobile_ctrl);
        ui.on_test_mobile_push(move || {
            let vi = is_vi(&rt.snapshot());
            let msg = match mc.send_test_mobile_push() {
                Ok(()) => {
                    if vi {
                        "Đã phát thông báo đẩy thử nghiệm qua ntfy (< 0,5s) — kiểm tra màn hình khóa iPhone của bạn.".to_string()
                    } else {
                        "Dispatched instant test push via ntfy (< 0.5s) — check your iPhone Lock Screen.".to_string()
                    }
                }
                Err(e) => e,
            };
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_settings_feedback(SharedString::from(msg));
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_rotate_ntfy_topic(move || {
            let new_topic = generate_random_ntfy_topic();
            let _ = rt.update_app_setting("mobile_ntfy_topic", &new_topic);
            let snap = rt.snapshot();
            let vi = is_vi(&snap);
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_settings_feedback(SharedString::from(if vi {
                    format!("Đã tạo kênh ntfy riêng tư mới: {} (hãy đăng ký lại trên ứng dụng ntfy iOS).", new_topic)
                } else {
                    format!("Rotated private ntfy topic to '{}' (re-subscribe in iOS ntfy app).", new_topic)
                }));
                sync_runtime_projection(&ui, &snap, &pk, &md, &dbp);
            }
        });
    }

    // Standard Native Window Controls
    {
        let ui_weak = ui.as_weak();
        ui.on_minimize_window(move || {
            if let Some(ui) = ui_weak.upgrade() {
                ui.window().set_minimized(true);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_toggle_maximize_window(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let win = ui.window();
                win.set_maximized(!win.is_maximized());
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_close_window(move || {
            if let Some(ui) = ui_weak.upgrade() {
                let _ = ui.hide();
                let _ = slint::quit_event_loop();
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_drag_window(move |dx, dy| {
            if let Some(ui) = ui_weak.upgrade() {
                let win = ui.window();
                let scale = win.scale_factor();
                let pos = win.position();
                win.set_position(PhysicalPosition::new(
                    pos.x + (dx * scale) as i32,
                    pos.y + (dy * scale) as i32,
                ));
            }
        });
    }

    // Stage 4A (`AUD-16`): Handle OS window close (Alt+F4 / taskbar close) immediately by hiding the window
    // and exiting the Slint event loop so `runtime.shutdown_all()` cancels active turns within <= 3s.
    ui.window().on_close_requested(|| {
        let _ = slint::quit_event_loop();
        slint::CloseRequestResponse::HideWindow
    });

    // Flowcard Scope Expansion Callbacks (DA3 review modal + multi-candidate toggle + workspace picker + drift re-confirm + 1-turn repair)
    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_open_scope_expansion_modal(move || {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let mut se = ui.get_scope_expansion();
            if !se.has_value {
                return;
            }
            // If this is a read-only legacy-report suggestion (`status == "suggested"`), materialize a Pending
            // DA3 approval from the extracted report candidates in 1 click (zero manual path typing!).
            if se.status.as_str() == "suggested" && se.approval_id.is_empty() {
                let cand_paths: Vec<String> = se
                    .proposed_paths_text
                    .as_str()
                    .lines()
                    .map(|l| l.trim().to_string())
                    .filter(|l| !l.is_empty())
                    .collect();
                let reason = if !se.failure_reason.is_empty() {
                    se.failure_reason.to_string()
                } else {
                    se.reason.to_string()
                };
                match rt.create_scope_expansion_request(
                    se.task_id.as_str(),
                    ApprovalActor::ProductAuthorityUi,
                    cand_paths,
                    reason,
                    "legacy_report_proposal",
                    Some(se.proposer_label.as_str()),
                    Some(se.summary.as_str()),
                    Some(se.evidence_excerpt.as_str()),
                    if se.score_badge.is_empty() {
                        None
                    } else {
                        Some(se.score_badge.as_str())
                    },
                    Some(se.next_step_note.as_str()),
                    None,
                ) {
                    Ok(_) => {
                        let snap = rt.snapshot();
                        sync_runtime_projection(&ui, &snap, &pk, &md, &dbp);
                        se = ui.get_scope_expansion();
                    }
                    Err(err) => {
                        ui.set_scope_flowcard_error(SharedString::from(err));
                        return;
                    }
                }
            }
            // Freeze current base paths at modal-open time for STALE_SCOPE guard!
            ui.set_scope_modal_frozen_base_paths_csv(se.expected_base_paths_csv);
            ui.set_scope_modal_drift_detected(false);
            ui.set_scope_modal_error(SharedString::new());
            ui.set_scope_flowcard_error(SharedString::new());
            ui.set_scope_modal_details_expanded(false);
            ui.set_scope_modal_busy(false);
            ui.set_scope_modal_open(true);
            ui.invoke_focus_scope_modal();
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_toggle_scope_candidate(move |idx| {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let idx = idx as usize;
            let model = ui.get_scope_candidate_items();
            let mut updated = Vec::with_capacity(model.row_count());
            for i in 0..model.row_count() {
                if let Some(mut item) = model.row_data(i) {
                    if i == idx {
                        item.selected = !item.selected;
                    }
                    updated.push(item);
                }
            }
            let sel_cnt = updated.iter().filter(|c| c.selected).count() as i32;
            let cur_model = ui.get_scope_current_items();
            let mut after_items: Vec<ScopePathItemModel> = (0..cur_model.row_count())
                .filter_map(|i| cur_model.row_data(i))
                .collect();
            for c in &updated {
                if c.selected
                    && !after_items
                        .iter()
                        .any(|e| e.path.as_str().eq_ignore_ascii_case(c.path.as_str()))
                {
                    after_items.push(ScopePathItemModel {
                        path: c.path.clone(),
                        is_added: true,
                    });
                }
            }
            ui.set_scope_candidate_items(ModelRc::new(VecModel::from(updated)));
            ui.set_scope_selected_candidate_count(sel_cnt);
            ui.set_scope_after_items(ModelRc::new(VecModel::from(after_items)));
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_close_scope_expansion_modal(move || {
            if let Some(ui) = ui_weak.upgrade() {
                if !ui.get_scope_modal_busy() {
                    ui.set_scope_modal_open(false);
                    ui.set_scope_modal_drift_detected(false);
                    ui.set_scope_modal_error(SharedString::new());
                }
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_decide_scope_expansion(move |approval_id, approve, expected_base_csv, reconfirmed_drift| {
            let aid = approval_id.to_string();
            let exp_paths: Vec<String> = expected_base_csv
                .as_str()
                .lines()
                .map(|l| l.trim().to_string())
                .filter(|l| !l.is_empty())
                .collect();
            let selected_paths: Vec<String> = if let Some(ui) = ui_weak.upgrade() {
                ui.set_scope_modal_busy(true);
                ui.set_scope_modal_error(SharedString::new());
                let m = ui.get_scope_candidate_items();
                (0..m.row_count())
                    .filter_map(|i| m.row_data(i))
                    .filter(|r| r.selected)
                    .map(|r| r.path.to_string())
                    .collect()
            } else {
                Vec::new()
            };
            let rt_bg = Arc::clone(&rt);
            let ui_done = ui_weak.clone();
            let pk_done = Arc::clone(&pk);
            let md_done = Arc::clone(&md);
            let dbp_done = Arc::clone(&dbp);
            std::thread::spawn(move || {
                let expected_opt = if exp_paths.is_empty() {
                    None
                } else {
                    Some(exp_paths.as_slice())
                };
                let selected_opt = if approve && !selected_paths.is_empty() {
                    Some(selected_paths.as_slice())
                } else {
                    None
                };
                let res = rt_bg.decide_scope_expansion_approval_ex(
                    &aid,
                    ApprovalActor::ProductAuthorityUi,
                    approve,
                    expected_opt,
                    selected_opt,
                    reconfirmed_drift,
                    "",
                    false,
                );
                let _ = slint::invoke_from_event_loop(move || {
                    let snap = rt_bg.snapshot();
                    if let Some(ui) = ui_done.upgrade() {
                        ui.set_scope_modal_busy(false);
                        sync_runtime_projection(&ui, &snap, &pk_done, &md_done, &dbp_done);
                        match res {
                            Ok(decision_res) => {
                                if let Ok(st_db) = StateStore::open_at(std::path::PathBuf::from(dbp_done.as_str())) {
                                    let _ = st_db.resolve_notifications_by_target(
                                        "open_scope_expansion",
                                        &decision_res.task_id,
                                        "",
                                        "resolved_on_pc",
                                    );
                                }
                                sync_notification_center_ui(&ui, &snap.app_settings, &dbp_done);
                                ui.set_scope_modal_open(false);
                                ui.set_scope_modal_drift_detected(false);
                                ui.set_scope_modal_error(SharedString::new());
                                ui.set_scope_flowcard_error(SharedString::new());
                                ui.set_wf_banner_kind(SharedString::from(if decision_res.approved {
                                    "scope-expansion-approved"
                                } else {
                                    "group-attention"
                                }));
                                ui.set_wf_banner_text(SharedString::from(decision_res.summary));
                            }
                            Err(err) => {
                                if err.starts_with("STALE_SCOPE") {
                                    // Refresh Before/After diff in-place & require explicit re-confirm!
                                    let latest_se = ui.get_scope_expansion();
                                    ui.set_scope_modal_frozen_base_paths_csv(
                                        latest_se.expected_base_paths_csv,
                                    );
                                    ui.set_scope_modal_drift_detected(true);
                                    ui.set_scope_modal_error(SharedString::from(err.clone()));
                                    ui.set_scope_flowcard_error(SharedString::from(err));
                                } else {
                                    ui.set_scope_modal_error(SharedString::from(err.clone()));
                                    ui.set_scope_flowcard_error(SharedString::from(err));
                                }
                            }
                        }
                    }
                });
            });
        });
    }
    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_run_repair_after_scope(move |task_id, approval_id| {
            let tid = task_id.to_string();
            let aid = approval_id.to_string();
            let snap_now = rt.snapshot();
            let ws = snap_now
                .orchestration
                .tasks
                .iter()
                .find(|t| t.task_id == tid)
                .map(|t| t.workspace_path.clone())
                .unwrap_or_else(|| current_workspace_from_snap(&snap_now));
            let ui_done = ui_weak.clone();
            let rt_done = Arc::clone(&rt);
            let pk_done = Arc::clone(&pk);
            let md_done = Arc::clone(&md);
            let dbp_done = Arc::clone(&dbp);
            if let Err(e) = rt.spawn_run_repair_step_after_scope_async(
                tid,
                if aid.trim().is_empty() { None } else { Some(aid) },
                ws,
                move |res| {
                    let _ = slint::invoke_from_event_loop(move || {
                        let snap = rt_done.snapshot();
                        if let Some(ui) = ui_done.upgrade() {
                            sync_runtime_projection(&ui, &snap, &pk_done, &md_done, &dbp_done);
                            match res {
                                Ok(dispatch_res) => {
                                    ui.set_scope_flowcard_error(SharedString::new());
                                    ui.set_wf_banner_kind(SharedString::from("info"));
                                    ui.set_wf_banner_text(SharedString::from(dispatch_res.summary));
                                }
                                Err(err) => {
                                    ui.set_scope_flowcard_error(SharedString::from(err.clone()));
                                    ui.set_wf_banner_kind(SharedString::from("error"));
                                    ui.set_wf_banner_text(SharedString::from(err));
                                }
                            }
                        }
                    });
                },
            ) {
                if let Some(ui) = ui_weak.upgrade() {
                    ui.set_scope_flowcard_error(SharedString::from(e.clone()));
                    ui.set_wf_banner_kind(SharedString::from("error"));
                    ui.set_wf_banner_text(SharedString::from(e));
                }
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        let refresh_picker = {
            let ui_weak = ui_weak.clone();
            let rt = Arc::clone(&rt);
            move |query: String, preserve_selected: bool| {
                let Some(ui) = ui_weak.upgrade() else {
                    return;
                };
                let sel_tid = ui.get_selected_node().task_id.to_string();
                let tid = if !sel_tid.trim().is_empty() {
                    sel_tid
                } else {
                    rt.snapshot().orchestration.control.active_task_id
                };
                let prev_selected: Vec<String> = if preserve_selected {
                    ui.get_manual_scope_path_input()
                        .as_str()
                        .lines()
                        .map(|s| s.trim().to_string())
                        .filter(|s| !s.is_empty())
                        .collect()
                } else {
                    Vec::new()
                };
                match rt.list_workspace_candidate_files(&tid, &query, 80) {
                    Ok((files, _total)) => {
                        let rows: Vec<ScopeCandidateItemModel> = files
                            .into_iter()
                            .map(|f| {
                                let is_sel = prev_selected
                                    .iter()
                                    .any(|s| s.eq_ignore_ascii_case(&f));
                                ScopeCandidateItemModel {
                                    path: SharedString::from(f),
                                    selected: is_sel,
                                    hint: SharedString::new(),
                                }
                            })
                            .collect();
                        ui.set_workspace_picker_items(ModelRc::new(VecModel::from(rows)));
                        ui.set_workspace_picker_selected_count(prev_selected.len() as i32);
                        ui.set_manual_scope_error(SharedString::new());
                    }
                    Err(err) => {
                        ui.set_workspace_picker_items(ModelRc::new(VecModel::from(
                            Vec::<ScopeCandidateItemModel>::new(),
                        )));
                        ui.set_manual_scope_error(SharedString::from(err));
                    }
                }
            }
        };
        let rp_open = refresh_picker.clone();
        let ui_open = ui_weak.clone();
        ui.on_open_manual_scope_modal(move || {
            if let Some(ui) = ui_open.upgrade() {
                ui.set_manual_scope_search_query(SharedString::new());
                ui.set_manual_scope_path_input(SharedString::new());
                ui.set_manual_scope_reason_input(SharedString::new());
                ui.set_manual_scope_error(SharedString::new());
                ui.set_workspace_picker_selected_count(0);
                rp_open(String::new(), false);
                ui.set_manual_scope_modal_open(true);
                ui.invoke_focus_manual_scope_modal();
            }
        });
        ui.on_search_workspace_picker(move |q| {
            refresh_picker(q.to_string(), true);
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_toggle_workspace_picker_item(move |idx| {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let idx = idx as usize;
            let mut selected_set: Vec<String> = ui
                .get_manual_scope_path_input()
                .as_str()
                .lines()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            let model = ui.get_workspace_picker_items();
            let mut rows = Vec::with_capacity(model.row_count());
            for i in 0..model.row_count() {
                if let Some(mut item) = model.row_data(i) {
                    if i == idx {
                        item.selected = !item.selected;
                        let p = item.path.to_string();
                        if item.selected {
                            if !selected_set.iter().any(|s| s.eq_ignore_ascii_case(&p)) {
                                selected_set.push(p);
                            }
                        } else {
                            selected_set.retain(|s| !s.eq_ignore_ascii_case(&p));
                        }
                    }
                    rows.push(item);
                }
            }
            ui.set_workspace_picker_items(ModelRc::new(VecModel::from(rows)));
            ui.set_workspace_picker_selected_count(selected_set.len() as i32);
            ui.set_manual_scope_path_input(SharedString::from(selected_set.join("\n")));
        });
    }
    {
        let ui_weak = ui.as_weak();
        ui.on_close_manual_scope_modal(move || {
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_manual_scope_modal_open(false);
                ui.set_manual_scope_error(SharedString::new());
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_submit_manual_scope_request(move |paths_in, reason_in| {
            let Some(ui) = ui_weak.upgrade() else {
                return;
            };
            let sel_tid = ui.get_selected_node().task_id.to_string();
            let tid = if !sel_tid.trim().is_empty() {
                sel_tid
            } else {
                rt.snapshot().orchestration.control.active_task_id
            };
            let add_paths: Vec<String> = paths_in
                .as_str()
                .split(|c| c == ',' || c == '\n' || c == ';')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            let reason_trim = reason_in.trim().to_string();
            let reason = if reason_trim.is_empty() {
                "Bổ sung tệp từ bộ chọn workspace theo thẩm quyền DA3.".to_string()
            } else {
                reason_trim
            };
            match rt.create_scope_expansion_request(
                &tid,
                ApprovalActor::ProductAuthorityUi,
                add_paths,
                reason,
                "workspace_picker",
                Some("Người dùng (DA3) · chọn từ workspace"),
                None,
                None,
                None,
                None,
                None,
            ) {
                Ok(_) => {
                    let snap = rt.snapshot();
                    ui.set_manual_scope_modal_open(false);
                    ui.set_manual_scope_error(SharedString::new());
                    ui.set_scope_flowcard_error(SharedString::new());
                    sync_runtime_projection(&ui, &snap, &pk, &md, &dbp);
                    let se = ui.get_scope_expansion();
                    if se.has_value {
                        ui.set_scope_modal_frozen_base_paths_csv(se.expected_base_paths_csv);
                        ui.set_scope_modal_drift_detected(false);
                        ui.set_scope_modal_error(SharedString::new());
                        ui.set_scope_modal_details_expanded(false);
                        ui.set_scope_modal_open(true);
                        ui.invoke_focus_scope_modal();
                    }
                }
                Err(err) => {
                    ui.set_manual_scope_error(SharedString::from(err));
                }
            }
        });
    }

    if std::env::var("BRIDGE_V2_INITIAL_SCOPE_MODAL")
        .map(|v| v.trim() == "1")
        .unwrap_or(false)
        && ui.get_scope_expansion().has_value
    {
        let se = ui.get_scope_expansion();
        ui.set_scope_modal_frozen_base_paths_csv(se.expected_base_paths_csv);
        ui.set_scope_modal_open(true);
        ui.invoke_focus_scope_modal();
    }

    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_art_select_validity_filter(move |_idx, val| {
            let mut s = st.borrow_mut();
            s.artifact_filter_validity = match val.as_str() {
                "Valid" => "Valid",
                "Superseded" => "Superseded",
                "Invalid" => "Invalid",
                "Unknown" => "Unknown",
                _ => "All",
            };
            s.selected_artifact_index = 0;
            if let Some(ui) = ui_weak.upgrade() {
                sync_window_projection(&ui, &s, &rt.snapshot(), &pk, &md, &dbp);
            }
        });
    }

    // Notification Center & Business Banner Callbacks (`PC-NOTIF-01..10`)
    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        let dbp = Arc::clone(&db_path_str);
        ui.on_notif_select_filter(move |flt| {
            if let Ok(mut g) = notif_drawer_state().lock() {
                g.filter = flt.to_string();
                g.selected_id.clear();
            }
            if let Some(ui) = ui_weak.upgrade() {
                sync_notification_center_ui(&ui, &rt.snapshot().app_settings, &dbp);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        let dbp = Arc::clone(&db_path_str);
        ui.on_notif_mark_all_read(move || {
            if let Ok(st_db) = StateStore::open_at(std::path::PathBuf::from(dbp.as_str())) {
                let _ = st_db.mark_all_notifications_read();
            }
            if let Some(ui) = ui_weak.upgrade() {
                let snap = rt.snapshot();
                sync_notification_center_ui(&ui, &snap.app_settings, &dbp);
                show_action_toast(
                    &ui,
                    "blue",
                    if is_vi(&snap) { "Đã đánh dấu tất cả đã đọc" } else { "All notifications read" },
                    "",
                );
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        let dbp = Arc::clone(&db_path_str);
        ui.on_notif_open_detail(move |nid| {
            let id_str = nid.to_string();
            if let Ok(st_db) = StateStore::open_at(std::path::PathBuf::from(dbp.as_str())) {
                let _ = st_db.mark_notification_read(&id_str);
            }
            if let Ok(mut g) = notif_drawer_state().lock() {
                g.selected_id = id_str;
            }
            if let Some(ui) = ui_weak.upgrade() {
                sync_notification_center_ui(&ui, &rt.snapshot().app_settings, &dbp);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        let dbp = Arc::clone(&db_path_str);
        ui.on_notif_back_to_list(move || {
            if let Ok(mut g) = notif_drawer_state().lock() {
                g.selected_id.clear();
            }
            if let Some(ui) = ui_weak.upgrade() {
                sync_notification_center_ui(&ui, &rt.snapshot().app_settings, &dbp);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_notif_execute_cta(move |nid| {
            let id_str = nid.to_string();
            let rec_opt = StateStore::open_at(std::path::PathBuf::from(dbp.as_str()))
                .ok()
                .and_then(|st_db| {
                    let _ = st_db.mark_notification_read(&id_str);
                    st_db
                        .load_notifications(120)
                        .ok()
                        .and_then(|rows| rows.into_iter().find(|r| r.id == id_str))
                });
            if let Ok(mut q) = business_banner_queue().lock() {
                q.retain(|item| item.id != id_str);
            }
            let Some(rec) = rec_opt else {
                if let Some(ui) = ui_weak.upgrade() {
                    sync_notification_center_ui(&ui, &rt.snapshot().app_settings, &dbp);
                }
                return;
            };
            let snap = rt.snapshot();
            let vi = is_vi(&snap);
            if let Some(ui) = ui_weak.upgrade() {
                ui.set_notif_drawer_open(false);
                if rec.cta_kind == "open_plan" && !rec.plan_uid.is_empty() {
                    let mut s = st.borrow_mut();
                    s.page = AppPage::Interaction;
                    s.interaction_group_chat = false;
                    s.interaction_target_index = 0;
                    if let Ok(_) = prepare_plan_focus_in_codex_slot(&snap, &rec.plan_uid, vi) {
                        ui.set_interaction_focus_plan_uid(SharedString::from(rec.plan_uid.as_str()));
                        ui.set_interaction_focus_plan_seq(
                            ui.get_interaction_focus_plan_seq().wrapping_add(1),
                        );
                    }
                    sync_window_projection(&ui, &s, &snap, &pk, &md, &dbp);
                } else if rec.cta_kind == "open_interaction" {
                    let mut s = st.borrow_mut();
                    s.page = AppPage::Interaction;
                    sync_window_projection(&ui, &s, &snap, &pk, &md, &dbp);
                } else {
                    if !rec.task_id.is_empty() {
                        let _ = rt.select_orchestrated_task(&rec.task_id);
                        focus_workflow_task_for_deep_link(&rec.task_id, &rec.operation_id);
                    }
                    let mut s = st.borrow_mut();
                    s.page = AppPage::Workflows;
                    s.selected_node_index = -1;
                    s.inspector_collapsed = false;
                    let fresh = rt.snapshot();
                    sync_window_projection(&ui, &s, &fresh, &pk, &md, &dbp);
                }
                sync_notification_center_ui(&ui, &rt.snapshot().app_settings, &dbp);
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let st = Rc::clone(&state);
        let rt = Arc::clone(&runtime);
        let pk = Arc::clone(&picker_state);
        let md = Arc::clone(&md_cache);
        let dbp = Arc::clone(&db_path_str);
        ui.on_business_banner_cta(move || {
            let popped = business_banner_queue()
                .lock()
                .ok()
                .and_then(|mut q| q.pop_front());
            let snap = rt.snapshot();
            let vi = is_vi(&snap);
            if let Some(rec) = popped {
                if let Ok(st_db) = StateStore::open_at(std::path::PathBuf::from(dbp.as_str())) {
                    let _ = st_db.mark_notification_read(&rec.id);
                }
                if let Some(ui) = ui_weak.upgrade() {
                    if rec.cta_kind == "open_plan" && !rec.plan_uid.is_empty() {
                        let mut s = st.borrow_mut();
                        s.page = AppPage::Interaction;
                        s.interaction_group_chat = false;
                        s.interaction_target_index = 0;
                        if let Ok(_) = prepare_plan_focus_in_codex_slot(&snap, &rec.plan_uid, vi) {
                            ui.set_interaction_focus_plan_uid(SharedString::from(rec.plan_uid.as_str()));
                            ui.set_interaction_focus_plan_seq(
                                ui.get_interaction_focus_plan_seq().wrapping_add(1),
                            );
                        }
                        sync_window_projection(&ui, &s, &snap, &pk, &md, &dbp);
                    } else if rec.cta_kind == "open_interaction" {
                        let mut s = st.borrow_mut();
                        s.page = AppPage::Interaction;
                        sync_window_projection(&ui, &s, &snap, &pk, &md, &dbp);
                    } else {
                        if !rec.task_id.is_empty() {
                            let _ = rt.select_orchestrated_task(&rec.task_id);
                            focus_workflow_task_for_deep_link(&rec.task_id, &rec.operation_id);
                        }
                        let mut s = st.borrow_mut();
                        s.page = AppPage::Workflows;
                        s.selected_node_index = -1;
                        s.inspector_collapsed = false;
                        let fresh = rt.snapshot();
                        sync_window_projection(&ui, &s, &fresh, &pk, &md, &dbp);
                    }
                    sync_notification_center_ui(&ui, &snap.app_settings, &dbp);
                }
            }
        });
    }
    {
        let ui_weak = ui.as_weak();
        let rt = Arc::clone(&runtime);
        let dbp = Arc::clone(&db_path_str);
        ui.on_business_banner_dismiss(move || {
            if let Ok(mut q) = business_banner_queue().lock() {
                let _ = q.pop_front();
            }
            if let Some(ui) = ui_weak.upgrade() {
                sync_notification_center_ui(&ui, &rt.snapshot().app_settings, &dbp);
            }
        });
    }

    // Optional UI visual-audit preview env hooks (inactive in normal usage; lets live screenshot harness inspect each screen cleanly)
    if std::env::var("BRIDGE_V2_PREVIEW_GROUP_CHAT").ok().as_deref() == Some("1") {
        ui.invoke_select_target_slot_option(-1, SharedString::from("group"));
    }
    if let Ok(page_str) = std::env::var("BRIDGE_V2_PREVIEW_PAGE") {
        if let Ok(p) = page_str.trim().parse::<i32>() {
            ui.invoke_navigate(p);
        }
    }
    if let Ok(cat_str) = std::env::var("BRIDGE_V2_PREVIEW_SETTINGS_CAT") {
        if let Ok(c) = cat_str.trim().parse::<i32>() {
            ui.invoke_select_settings_category(c);
        }
    }
    if let Ok(overlay) = std::env::var("BRIDGE_V2_PREVIEW_OVERLAY") {
        match overlay.trim() {
            "quotas" => ui.set_quotas_popover_open(true),
            "notifications" => ui.set_notif_drawer_open(true),
            "artifacts_grid" => ui.set_artifact_grid_view(true),
            _ => {}
        }
    }

    let _snapshot_timer = slint::Timer::default();
    if let Ok(bmp_path) = std::env::var("BRIDGE_V2_SNAPSHOT_BMP") {
        let bmp_path = bmp_path.trim().to_string();
        if !bmp_path.is_empty() {
            ui.window().set_size(slint::LogicalSize::new(1280.0, 780.0));
            let _ = ui.show();
            ui.window().request_redraw();
            let wait_ms = std::env::var("BRIDGE_V2_SNAPSHOT_WAIT_MS")
                .ok()
                .and_then(|s| s.trim().parse::<u64>().ok())
                .unwrap_or(2600);
            let ui_weak = ui.as_weak();
            _snapshot_timer.start(
                slint::TimerMode::SingleShot,
                std::time::Duration::from_millis(wait_ms),
                move || {
                    if let Some(ui) = ui_weak.upgrade() {
                        ui.window().request_redraw();
                        let res = ui
                            .window()
                            .take_snapshot()
                            .map_err(|e| format!("{e}"))
                            .and_then(|buf| write_rgba_snapshot_bmp(&bmp_path, &buf));
                        if let Err(err) = res {
                            let _ = std::fs::write(format!("{bmp_path}.err"), err);
                        }
                    }
                    let _ = slint::quit_event_loop();
                },
            );
        }
    }

    let result = ui.run();
    mobile_ctrl.shutdown();
    runtime.shutdown_all();
    result
}

fn write_rgba_snapshot_bmp(
    path: &str,
    buf: &slint::SharedPixelBuffer<slint::Rgba8Pixel>,
) -> Result<(), String> {
    let w = buf.width();
    let h = buf.height();
    if w == 0 || h == 0 {
        return Err("empty snapshot".into());
    }
    let pixel_bytes = w.saturating_mul(h).saturating_mul(4);
    let file_size = 54u32.saturating_add(pixel_bytes);
    let mut out = Vec::with_capacity(file_size as usize);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&file_size.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(-(h as i32)).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&pixel_bytes.to_le_bytes());
    out.extend_from_slice(&[0u8; 16]);
    for px in buf.as_slice() {
        out.extend_from_slice(&[px.b, px.g, px.r, 255u8]);
    }
    std::fs::write(path, out).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use adapters::{SessionAvailability, SessionSummary};
    use std::path::PathBuf;
    use uuid::Uuid;

    fn temp_store(tag: &str) -> (StateStore, PathBuf) {
        let p = std::env::temp_dir().join(format!(
            "bridge_v2_main_test_{}_{}.sqlite",
            tag,
            Uuid::new_v4()
        ));
        let store = StateStore::open_at(p.clone()).expect("open temp store");
        (store, p)
    }

    #[test]
    fn session_picker_filters_by_provider_search_favorites_and_blocks_duplicate_slot_binding() {
        let (store, p) = temp_store("picker");
        store
            .set_favorite("agy", "agy-missing-fav", "Deleted AGY Chat", "C:\\ws", "Dec 10")
            .expect("star missing fav");
        store
            .set_favorite("agy", "agy-1", "Hydrogen Work", "C:\\ws", "Today 12:00")
            .expect("star live fav");
        store
            .set_favorite("codex", "codex-1", "Codex Thread", "C:\\ws", "Today 13:00")
            .expect("star codex fav");

        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        let mut snap = rt.snapshot();
        snap.slot_mut(SlotId::Hydrogen).selected_session_id = "agy-1".into();
        snap.agy_env.discovered_sessions = vec![
            SessionSummary {
                id: "agy-1".into(),
                name: Some("Hydrogen Work".into()),
                cwd: Some("C:\\ws".into()),
                status: "idle".into(),
                availability: SessionAvailability::Available,
                archived: false,
                model: None,
                effort: None,
                available_efforts: vec![],
                updated_at: Some("Today 12:00".into()),
                updated_unix: 200,
                source: Some("agy-acp".into()),
                busy_in_other_client: false,
                warning: None,
            },
            SessionSummary {
                id: "agy-2".into(),
                name: Some("Neon Research".into()),
                cwd: Some("C:\\ws".into()),
                status: "idle".into(),
                availability: SessionAvailability::Available,
                archived: false,
                model: None,
                effort: None,
                available_efforts: vec![],
                updated_at: Some("Today 11:00".into()),
                updated_unix: 100,
                source: Some("agy-acp".into()),
                busy_in_other_client: false,
                warning: None,
            },
        ];

        // Open picker for Slot 3 (Neon) on Favorites tab -> must NOT leak Codex favorites,
        // MUST preserve missing AGY favorite as Unavailable, and MUST block agy-1 owned by Hydrogen!
        let mut picker = PickerUiState {
            open: true,
            slot_id: SlotId::Neon,
            tab: 0,
            search_query: String::new(),
            selected_session_id: "agy-1".into(),
        };
        let (rows, fav_c, _rec_c, all_c, can_confirm, hint) = build_picker_projection(&snap, &picker);
        assert_eq!(fav_c, 2);
        assert_eq!(all_c, 2);
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().any(|r| r.session_id == "agy-missing-fav" && r.availability_label == "Unavailable"));
        assert!(!can_confirm, "Neon must not be allowed to bind Hydrogen's session");
        assert!(hint.contains("Slot 2 · Hydrogen"));

        // Search locally on All Sessions tab for "neon" -> matches agy-2 cleanly and allows confirm!
        picker.tab = 2;
        picker.search_query = "neon".into();
        picker.selected_session_id = "agy-2".into();
        let (rows2, _, _, _, can_confirm2, _) = build_picker_projection(&snap, &picker);
        assert_eq!(rows2.len(), 1);
        assert_eq!(rows2[0].session_id, "agy-2");
        assert!(can_confirm2);

        rt.shutdown_all();
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn slot_drafts_remain_strictly_isolated_across_slots_and_sessions() {
        let mut drafts = SlotDraftStore::default();
        drafts.set(SlotId::Hydrogen, "sess-h1", "Draft for Hydrogen".into());
        drafts.set(SlotId::Carbon, "sess-c1", "Draft for Carbon".into());

        assert_eq!(drafts.get(SlotId::Hydrogen, "sess-h1"), "Draft for Hydrogen");
        assert_eq!(drafts.get(SlotId::Carbon, "sess-c1"), "Draft for Carbon");
        // Switching Hydrogen to a different session must NOT leak sess-h1 draft!
        assert_eq!(drafts.get(SlotId::Hydrogen, "sess-h2"), "");
        // Clearing Hydrogen draft must NOT affect Carbon!
        drafts.clear(SlotId::Hydrogen, "sess-h1");
        assert_eq!(drafts.get(SlotId::Hydrogen, "sess-h1"), "");
        assert_eq!(drafts.get(SlotId::Carbon, "sess-c1"), "Draft for Carbon");
    }

    fn make_live_msg(id: u64, body: &str, streaming: bool) -> runtime::LiveMessage {
        runtime::LiveMessage {
            id,
            message_uid: format!("uid-{id}"),
            native_turn_id: format!("t-{id}"),
            native_item_id: String::new(),
            slot_id: "codex".into(),
            sender_kind: "agent".into(),
            author: "Codex".into(),
            model_badge: "gpt-6.1-sol".into(),
            meta: "Native History".into(),
            body: body.into(),
            provenance: "native".into(),
            status: if streaming { "streaming" } else { "completed" }.into(),
            status_text: String::new(),
            streaming,
            seq_order: id as i64,
            created_at_ms: (id as i64) * 1000,
        }
    }

    #[test]
    fn def04_scroll_track_detects_prepend_append_and_slot_switch_isolation() {
        let mut track = InteractionScrollTrack::default();
        let initial = vec![make_live_msg(10, "msg 10", false), make_live_msg(11, "msg 11", false)];
        let r0 = track.observe(SlotId::Codex, "sess-sol", &initial, 0, 0);
        assert!(r0.conversation_changed);
        assert!(r0.messages_changed);
        assert!(!r0.prepended);

        // Identical refresh skips redundant rebuild and emits no scroll events
        let r1 = track.observe(SlotId::Codex, "sess-sol", &initial, 0, 0);
        assert!(!r1.conversation_changed);
        assert!(!r1.messages_changed);
        assert!(!r1.prepended);
        assert!(!r1.appended_or_streamed);

        // Prepending older messages (id 8, 9 above id 10) increments prepend_ready_seq cleanly
        let prepended = vec![
            make_live_msg(8, "older 8", false),
            make_live_msg(9, "older 9", false),
            make_live_msg(10, "msg 10", false),
            make_live_msg(11, "msg 11", false),
        ];
        let r2 = track.observe(SlotId::Codex, "sess-sol", &prepended, 0, 0);
        assert!(!r2.conversation_changed);
        assert!(r2.messages_changed);
        assert!(r2.prepended);
        assert!(!r2.appended_or_streamed);
        assert_eq!(r2.prepend_ready_seq, 1);

        // Streaming tail delta increments append_seq without triggering prepend
        let streamed = vec![
            make_live_msg(8, "older 8", false),
            make_live_msg(9, "older 9", false),
            make_live_msg(10, "msg 10", false),
            make_live_msg(11, "msg 11 + delta", true),
        ];
        let r3 = track.observe(SlotId::Codex, "sess-sol", &streamed, 0, 0);
        assert!(!r3.prepended);
        assert!(r3.appended_or_streamed);
        assert_eq!(r3.append_seq, 1);

        // Switching Agent Slots increments conversation_gen and NEVER marks prepended
        let carbon_msgs = vec![make_live_msg(1, "carbon hello", false)];
        let r4 = track.observe(SlotId::Carbon, "sess-carbon", &carbon_msgs, 0, 0);
        assert!(r4.conversation_changed);
        assert!(!r4.prepended);
        assert_eq!(r4.conversation_gen, r0.conversation_gen + 1);
    }

    #[test]
    fn phase55_execution_mode_dropdown_labels_and_two_way_sync() {
        let opts = execution_mode_dropdown_options();
        assert_eq!(opts.len(), 4);
        assert_eq!(opts[0].label.as_str(), "Read & Plan Only");
        assert_eq!(opts[1].label.as_str(), "Step-by-Step (Manual)");
        assert_eq!(opts[2].label.as_str(), "Auto: Current Task");
        assert_eq!(opts[3].label.as_str(), "Auto: All Queued Tasks");
        for o in &opts {
            let mode = execution_mode_from_id(o.id.as_str());
            assert_eq!(friendly_execution_mode_label(mode), o.label.as_str());
        }

        let (store, p) = temp_store("p55_mode_sync");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        rt.set_execution_mode(ExecutionMode::SelectedTaskExecution)
            .expect("set mode");
        assert_eq!(
            rt.snapshot().orchestration.control.execution_mode,
            ExecutionMode::SelectedTaskExecution
        );
        rt.shutdown_all();
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn phase55_new_task_modal_disables_self_verifier_and_auto_switches() {
        let (store, p) = temp_store("p55_modal_self");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        let snap = rt.snapshot();
        for exec in [SlotId::Hydrogen, SlotId::Neon, SlotId::Carbon, SlotId::Flexible] {
            let safe_ver = pick_non_conflicting_verifier(exec, exec);
            assert_ne!(safe_ver, exec);
            let (ver_opts, _) = new_task_verifier_dropdown_options(exec, safe_ver, &snap);
            let self_opt = ver_opts
                .iter()
                .find(|o| o.id.as_str() == exec.id_str())
                .expect("executor present in verifier list");
            assert!(self_opt.disabled, "self-verifier option must be disabled");
            assert!(self_opt.subtitle.as_str().contains("cannot verify own code"));
        }
        rt.shutdown_all();
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn phase55_live_artifacts_projection_has_zero_sample_rows_and_reflects_runtime_data() {
        let (store, p) = temp_store("p55_live_artifacts");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        let empty_arts = build_live_artifacts(&rt.snapshot(), "VidiSub", "", "All", "");
        assert!(empty_arts.is_empty(), "empty runtime must emit 0 fake sample:// artifacts");

        let (task, _ops) = rt
            .create_orchestrated_task(
                "Live Artifact Test".into(),
                "Verify live artifact projection".into(),
                "VidiSub".into(),
                "C:\\ws".into(),
                vec!["src/main.rs".into()],
                vec![],
                SlotId::Hydrogen,
                SlotId::Carbon,
                false,
            )
            .expect("create task");
        let _ = rt
            .approve_or_grant_active_task_write(&task.task_id)
            .expect("inline approve");

        let snap = rt.snapshot();
        let gov_arts = build_live_artifacts(&snap, "VidiSub", &task.task_id, "Governance", "");
        assert_eq!(gov_arts.len(), 1);
        assert!(!gov_arts[0].location.as_str().starts_with("sample://"));
        assert_eq!(gov_arts[0].task_id.as_str(), task.task_id.as_str());
        assert_eq!(gov_arts[0].slot_index, SlotId::Hydrogen.as_index() as i32);

        rt.shutdown_all();
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn phase55_one_click_inline_write_approval_unlocks_hg07_and_syncs_pending_badge() {
        let (store, p) = temp_store("p55_inline_approve");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        rt.set_slot_connected_for_test(SlotId::Codex, "codex-s1");
        rt.set_slot_connected_for_test(SlotId::Hydrogen, "agy-h1");
        rt.set_slot_connected_for_test(SlotId::Carbon, "agy-c1");

        let ws = std::env::temp_dir()
            .join(format!("bridge_v2_p55_ws_{}", Uuid::new_v4()));
        std::fs::create_dir_all(ws.join("src")).expect("mkdir");
        let ws_str = ws.to_string_lossy().to_string();

        let (task, ops) = rt
            .create_orchestrated_task(
                "Inline Approval Test".into(),
                "Verify 1-click inline write approval unlocks HG-07".into(),
                "VidiSub".into(),
                ws_str.clone(),
                vec!["src/main.rs".into()],
                vec![],
                SlotId::Hydrogen,
                SlotId::Carbon,
                false,
            )
            .expect("create task");

        let impl_op = ops
            .iter()
            .find(|o| o.kind == OperationKind::ImplementChange)
            .expect("impl op");

        // Before approval: HG-07 blocks on missing write approval
        let before = rt.evaluate_handover_for_operation(&impl_op.operation_id, false);
        let hg07_before = before
            .gates
            .iter()
            .find(|g| g.gate_id == "HG-07")
            .expect("HG-07");
        assert!(!hg07_before.passed);

        // One-click inline Approve Write Access immediately unlocks HG-07 & leaves 0 pending badges
        let approved = rt
            .approve_or_grant_active_task_write(&task.task_id)
            .expect("inline approve");
        assert_eq!(approved.status, ApprovalStatus::Approved);

        let after = rt.evaluate_handover_for_operation(&impl_op.operation_id, false);
        let hg07_after = after
            .gates
            .iter()
            .find(|g| g.gate_id == "HG-07")
            .expect("HG-07");
        assert!(hg07_after.passed, "HG-07 must pass immediately after 1-click inline approval");

        let slot_model = build_slot_model(rt.snapshot().slot(SlotId::Hydrogen), &rt.snapshot());
        assert_eq!(slot_model.pending_approval_count, 0);

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(ws);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn phase55_slot_dropdowns_reflect_direct_role_and_flexible_provider_selection() {
        let (store, p) = temp_store("p55_slot_dropdowns");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");

        // Codex role defaults to ChiefSupervisor and all slots display read-only adaptive posture cards
        let (codex_roles, codex_idx) = slot_role_dropdown_options(SlotId::Codex, &rt.snapshot());
        assert!(!codex_roles.is_empty());
        assert_eq!(codex_roles[codex_idx].id.as_str(), "chief_supervisor");
        assert!(build_slot_model(rt.snapshot().slot(SlotId::Codex), &rt.snapshot()).role_locked);

        // PAS05: Slot 5 · Flexible is permanently locked to Antigravity AGY (rejects Codex switch)
        assert!(!SlotId::Flexible.allows_provider_switch());
        assert!(rt.set_flexible_provider(ProviderKind::Codex, "C:\\ws").is_err());
        let (prov_opts, prov_idx) = slot_provider_dropdown_options(SlotId::Flexible, &rt.snapshot());
        assert_eq!(prov_opts.len(), 1);
        assert_eq!(prov_idx, 0);
        assert_eq!(prov_opts[prov_idx].id.as_str(), "agy");

        // Selecting AGY on Flexible is a clean idempotent no-op
        rt.set_flexible_provider(ProviderKind::Agy, "C:\\ws")
            .expect("noop flexible agy");
        assert_eq!(rt.snapshot().slot(SlotId::Flexible).provider, ProviderKind::Agy);

        rt.shutdown_all();
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn batch_a_nine_settings_categories_order_and_project_switching_safety() {
        // Exact 9-category order from original designs 05..10:
        // 0: General, 1: Connections, 2: Agents, 3: Workflow, 4: Artifacts, 5: Workspace, 6: Execution, 7: Security, 8: Advanced
        let ids: Vec<&str> = SETTINGS_CATEGORIES.iter().map(|c| c.0).collect();
        assert_eq!(
            ids,
            vec![
                "general",
                "connections",
                "agents",
                "workflow",
                "artifacts",
                "workspace",
                "execution",
                "security",
                "advanced",
            ]
        );

        let (store, p) = temp_store("batch_a_proj_settings");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        rt.set_slot_connected_for_test(SlotId::Hydrogen, "agy-h-live");

        // Seeded projects must never contain fake AI-Trader
        let initial_projects = rt.snapshot().registered_projects;
        assert!(!initial_projects.is_empty());
        assert!(
            initial_projects
                .iter()
                .all(|pr| !pr.workspace_path.to_ascii_lowercase().contains("ai-trader")),
            "Must NEVER seed fake AI-Trader path"
        );

        // Register a second real project and verify 2-way selection persistence + UIL-AD06 / UIF-R012 task workspace isolation
        let tmp_ws_1 = std::env::temp_dir().join(format!("bridge_v2_ws1_{}", Uuid::new_v4()));
        let tmp_ws_2 = std::env::temp_dir().join(format!("bridge_v2_ws2_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp_ws_1).expect("mkdir ws1");
        std::fs::create_dir_all(&tmp_ws_2).expect("mkdir ws2");

        let proj1 = rt
            .register_project("AlphaProj", &tmp_ws_1.to_string_lossy(), true)
            .expect("register proj1");
        let proj2 = rt
            .register_project("BetaProj", &tmp_ws_2.to_string_lossy(), false)
            .expect("register proj2");

        let (t_alpha, _) = rt
            .create_orchestrated_task(
                "Alpha Task".into(),
                "Scoped to AlphaProj".into(),
                proj1.name.clone(),
                proj1.workspace_path.clone(),
                vec!["src/main.rs".into()],
                vec![],
                SlotId::Hydrogen,
                SlotId::Carbon,
                false,
            )
            .expect("create alpha task");
        let _ = rt
            .approve_or_grant_active_task_write(&t_alpha.task_id)
            .expect("approve alpha");

        // Switch active UI project to BetaProj -> AlphaTask's workspace_path MUST remain unchanged (X.7 §16)!
        rt.select_registered_project(&proj2.project_id)
            .expect("select beta");
        let snap = rt.snapshot();
        let (_, sel_proj) = selected_project_from_snap(&snap);
        assert_eq!(sel_proj.project_id, proj2.project_id);

        let alpha_after = snap
            .orchestration
            .tasks
            .iter()
            .find(|t| t.task_id == t_alpha.task_id)
            .expect("alpha task intact");
        assert_eq!(
            alpha_after.workspace_path, proj1.workspace_path,
            "Changing selected UI project must NEVER mutate workspace_path of existing/in-flight tasks"
        );

        let alpha_arts = build_live_artifacts(&snap, "AlphaProj", "", "All", "");
        let beta_arts = build_live_artifacts(&snap, "BetaProj", "", "All", "");
        assert_eq!(alpha_arts.len(), 1);
        assert!(beta_arts.is_empty(), "BetaProj must not see AlphaProj work products");

        // Durable app_settings (default is "vi" in Stage 1, switchable live to "en") + 2-way ExecutionMode sync
        assert_eq!(snap.app_settings.language, "vi");
        rt.update_app_setting("language", "en").expect("set language en");
        rt.update_app_setting("vcp_local_commit_enabled", "true")
            .expect("set vcp");
        rt.set_execution_mode(ExecutionMode::BoundedAutonomousExecution)
            .expect("set bounded auto");

        let snap2 = rt.snapshot();
        assert_eq!(snap2.app_settings.language, "en");
        assert!(snap2.app_settings.vcp_local_commit_enabled);
        assert_eq!(
            snap2.orchestration.control.execution_mode,
            ExecutionMode::BoundedAutonomousExecution
        );

        // Summary lines generated cleanly across all 9 categories in both English and Vietnamese
        for cat_idx in 0..9 {
            let summary_en = build_settings_summary_lines(cat_idx, &snap2, &sel_proj);
            assert!(!summary_en.is_empty(), "Category {} EN summary lines must not be empty", cat_idx);
        }

        // Reset settings restores safe defaults (Tiếng Việt "vi" default)
        let reset = rt.reset_app_settings_to_default().expect("reset defaults");
        assert_eq!(reset.language, "vi");
        assert!(!reset.vcp_local_commit_enabled);
        let snap_vi = rt.snapshot();
        for cat_idx in 0..9 {
            let summary_vi = build_settings_summary_lines(cat_idx, &snap_vi, &sel_proj);
            assert!(!summary_vi.is_empty(), "Category {} VI summary lines must not be empty", cat_idx);
        }

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws_1);
        let _ = std::fs::remove_dir_all(&tmp_ws_2);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn batch_b_header_idle_controls_hide_pause_and_cancel_until_running_or_paused() {
        let (store, p) = temp_store("batch_b_hdr_idle");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        let tmp_ws = std::env::temp_dir().join(format!("bridge_v2_hdr_ws_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join("src")).expect("mkdir");
        let ws_str = tmp_ws.to_string_lossy().to_string();

        // 1. Fresh Idle runtime: Pause & Cancel hidden and disabled
        let idle_empty = compute_header_orch_controls(&rt.snapshot());
        assert!(!idle_empty.controls_active);
        assert!(!idle_empty.can_pause);
        assert!(!idle_empty.can_cancel);

        // 2. Leftover queued task sitting in Idle (`READY`, never started — e.g. TASK-BD707F):
        //    MUST STILL have can_pause == false, can_cancel == false, controls_active == false!
        let (_queued_task, _ops) = rt
            .create_orchestrated_task(
                "TASK-BD707F Queued Idle Check".into(),
                "Queued task in Idle must never light up Pause or red Cancel".into(),
                "VidiSub".into(),
                ws_str.clone(),
                vec!["src/main.rs".into()],
                vec![],
                SlotId::Neon,
                SlotId::Carbon,
                false,
            )
            .expect("create queued task");
        let idle_with_queued = compute_header_orch_controls(&rt.snapshot());
        assert!(
            !idle_with_queued.controls_active,
            "Idle READY state with unstarted queued task must hide Pause/Cancel controls"
        );
        assert!(!idle_with_queued.can_pause);
        assert!(!idle_with_queued.can_cancel);

        // 3. Running state: both Pause and Cancel become active immediately
        let mut running_snap = rt.snapshot();
        running_snap.orchestration.control.control_state = OrchestrationControlState::Running;
        running_snap.orchestration.control.active_execution_op_id = Some("OP-RUN-01".into());
        let running_ctrl = compute_header_orch_controls(&running_snap);
        assert!(running_ctrl.controls_active);
        assert!(running_ctrl.can_pause);
        assert!(running_ctrl.can_cancel);

        // 4. PauseRequested state: controls visible, Pause disabled ("Pausing…"), Cancel active
        let mut pausing_snap = running_snap.clone();
        pausing_snap.orchestration.control.control_state = OrchestrationControlState::PauseRequested;
        pausing_snap.orchestration.control.manual_pause_active = true;
        let pausing_ctrl = compute_header_orch_controls(&pausing_snap);
        assert!(pausing_ctrl.controls_active);
        assert!(!pausing_ctrl.can_pause);
        assert!(pausing_ctrl.pause_requested);
        assert!(pausing_ctrl.can_cancel);

        // 5. Paused state: controls visible, Resume actionable (`is_paused == true`), Cancel active
        rt.pause_orchestration().expect("manual pause");
        let paused_ctrl = compute_header_orch_controls(&rt.snapshot());
        assert!(paused_ctrl.controls_active);
        assert!(paused_ctrl.is_paused);
        assert!(!paused_ctrl.can_pause);
        assert!(paused_ctrl.can_cancel);

        // 6. Resume returns to Idle (`READY`) and hides Pause/Cancel again
        rt.resume_orchestration().expect("resume");
        let resumed_idle = compute_header_orch_controls(&rt.snapshot());
        assert!(!resumed_idle.controls_active);
        assert!(!resumed_idle.can_pause);
        assert!(!resumed_idle.can_cancel);

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn batch_b_bridge_plan_parser_validates_workspace_containment_and_role_conflicts() {
        let tmp_ws = std::env::temp_dir().join(format!("bridge_v2_plan_ws_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join("src")).expect("mkdir");
        let ws_str = tmp_ws.to_string_lossy().to_string();

        // 1. Valid `bridge-plan` fence stripped cleanly from prose + role conflict `verifier == executor` resolved deterministically
        let md = "Here is my technical analysis:\n\n- Update header idle logic\n- Add unit tests\n\n```bridge-plan\n{\n  \"title\": \"Align Header Idle Controls\",\n  \"objective\": \"Hide Pause & Cancel while READY\",\n  \"target_paths\": [\"./src/main.rs\", \"ui/components/header.slint\"],\n  \"include_survey\": false,\n  \"executor_slot\": \"neon\",\n  \"verifier_slot\": \"neon\",\n  \"steps_summary\": [\"Neon updates header\", \"Independent verifier checks tests\"]\n}\n```";
        let (clean_prose, plan_opt) = extract_plan_from_markdown(md, &ws_str);
        assert!(!clean_prose.contains("```bridge-plan"));
        assert!(clean_prose.contains("Here is my technical analysis:"));
        let plan = plan_opt.expect("extracted plan");
        assert!(plan.is_valid);
        assert_eq!(plan.title, "Align Header Idle Controls");
        assert_eq!(
            plan.target_paths,
            vec!["src/main.rs".to_string(), "ui/components/header.slint".to_string()]
        );
        assert_eq!(plan.executor_slot, SlotId::Neon);
        assert_ne!(
            plan.verifier_slot,
            plan.executor_slot,
            "Verifier must never equal executor (SoD)"
        );
        assert_eq!(plan.verifier_slot, SlotId::Carbon);

        // 2. Natural `json` fence with `"title"` + `"target_paths"` auto-detected even without toggling Ask Codex for Plan;
        //    Codex executor normalized to Neon (`CSG10`)
        let auto_json_md = "Proposed workflow:\n```json\n{\"title\":\"Auto JSON Plan\",\"objective\":\"Test auto detect\",\"target_paths\":[\"src/lib.rs\"],\"executor_slot\":\"codex\",\"verifier_slot\":\"codex\"}\n```";
        let (_prose2, plan2_opt) = extract_plan_from_markdown(auto_json_md, &ws_str);
        let plan2 = plan2_opt.expect("auto-detected json plan");
        assert!(plan2.is_valid);
        assert_eq!(plan2.executor_slot, SlotId::Neon);
        assert_eq!(plan2.verifier_slot, SlotId::Carbon);

        // 3. Invalid path traversal (`../outside.rs`) deterministically rejected (`is_valid == false`)
        let bad_md = "Attempted escape:\n```bridge-plan\n{\"title\":\"Bad Escape\",\"objective\":\"Should fail\",\"target_paths\":[\"../outside.rs\"]}\n```";
        let (_prose3, bad_plan_opt) = extract_plan_from_markdown(bad_md, &ws_str);
        let bad_plan = bad_plan_opt.expect("parsed bad plan card with warning");
        assert!(!bad_plan.is_valid, "Path traversal outside workspace must be rejected");
        assert!(!bad_plan.validation_warning.is_empty());

        let _ = std::fs::remove_dir_all(&tmp_ws);
    }

    #[test]
    fn batch_b_approve_and_start_planned_task_skips_frame_grants_write_and_honors_budgets() {
        let (store, p) = temp_store("batch_b_approve_plan");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        let tmp_ws = std::env::temp_dir().join(format!("bridge_v2_ap_ws_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join("src")).expect("mkdir");
        let ws_str = tmp_ws.to_string_lossy().to_string();

        let md = "Plan ready:\n```bridge-plan\n{\n  \"title\": \"Batch B Planned Workflow\",\n  \"objective\": \"Implement planned feature without redundant FrameTaskPrompt\",\n  \"target_paths\": [\"src/feature.rs\"],\n  \"include_survey\": false,\n  \"executor_slot\": \"neon\",\n  \"verifier_slot\": \"carbon\"\n}\n```";
        let (_, plan_opt) = extract_plan_from_markdown(md, &ws_str);
        let proposal = plan_opt.expect("valid proposal");
        assert!(proposal.is_valid);

        let budgets_before = rt.snapshot().budgets;
        assert_eq!(
            budgets_before.iter().map(|b| b.limit).collect::<Vec<_>>(),
            vec![5, 5, 3, 3, 2]
        );

        let (task, ops, _note) = rt
            .create_task_from_plan_proposal(&proposal, "Bridge V2", &ws_str, true, false)
            .expect("approve & create planned task");

        // 1. Skips redundant `FrameTaskPrompt` — starts directly at `ImplementChange -> IndependentVerification -> TechnicalReview`!
        let kinds: Vec<OperationKind> = ops.iter().map(|o| o.kind).collect();
        assert_eq!(
            kinds,
            vec![
                OperationKind::ImplementChange,
                OperationKind::IndependentVerification,
                OperationKind::TechnicalReview,
            ],
            "Codex-authored plan must skip redundant FrameTaskPrompt"
        );

        // 2. Sets `active_task_id`, upgrades `ManualTaskExecution -> SelectedTaskExecution` (`APM03`),
        //    records durable `plan_uid -> task_id` link, and preserves `5/5/3/3/2` budgets!
        let snap = rt.snapshot();
        assert_eq!(snap.orchestration.control.active_task_id, task.task_id);
        assert_eq!(
            snap.orchestration.control.execution_mode,
            ExecutionMode::SelectedTaskExecution
        );
        assert_eq!(
            snap.plan_task_links.get(&proposal.plan_uid).map(String::as_str),
            Some(task.task_id.as_str())
        );
        assert_eq!(snap.budgets, budgets_before);

        // 3. Task-scoped `WriteWorkspaceSource` approval was granted automatically for `Neon`,
        //    so `HG-07` passes immediately with 0 pending approval friction!
        let hg = rt.evaluate_handover_for_operation(&ops[0].operation_id, false);
        let hg07 = hg.gates.iter().find(|g| g.gate_id == "HG-07").expect("HG-07");
        assert!(hg07.passed, "HG-07 must pass immediately via Plan Card DA3 write preauthorization");

        // 4. Duplicate click on the exact same `plan_uid` is idempotent and returns the same `task_id`
        let (dup_task, _, _) = rt
            .create_task_from_plan_proposal(&proposal, "Bridge V2", &ws_str, true, false)
            .expect("idempotent plan approval");
        assert_eq!(dup_task.task_id, task.task_id);

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn batch_b_verdict_aware_verification_and_technical_review_trigger_bounded_revision_and_reassessment_gate() {
        let (store, p) = temp_store("batch_b_verdicts");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        rt.set_slot_connected_for_test(SlotId::Codex, "codex-v1");
        rt.set_slot_connected_for_test(SlotId::Neon, "agy-neon-v1");
        rt.set_slot_connected_for_test(SlotId::Carbon, "agy-carbon-v1");

        let tmp_ws = std::env::temp_dir().join(format!("bridge_v2_verdict_ws_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join("src")).expect("mkdir");
        std::fs::write(tmp_ws.join("src").join("lib.rs"), "pub fn v() -> i32 { 1 }\n").expect("seed file");
        let ws_str = tmp_ws.to_string_lossy().to_string();

        let md = "```bridge-plan\n{\"title\":\"Verdict Gate Test\",\"objective\":\"Verify VERDICT: REVISE loop\",\"target_paths\":[\"src/lib.rs\"],\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\"}\n```";
        let (_, plan_opt) = extract_plan_from_markdown(md, &ws_str);
        let proposal = plan_opt.expect("plan");

        let (task, ops, _) = rt
            .create_task_from_plan_proposal(&proposal, "Bridge V2", &ws_str, true, false)
            .expect("create planned task");
        assert_eq!(ops.len(), 3);

        // Step 1: ImplementChange completes
        let h1 = rt
            .dispatch_orchestrated_operation_atomic(&ops[0].operation_id, false, false)
            .expect("dispatch impl");
        rt.finalize_orchestrated_operation(
            &h1.operation_id,
            &h1.attempt_id,
            adapters::TurnEndKind::Completed,
            "Implemented initial v() in src/lib.rs".into(),
            None,
            None,
            true,
            h1.budget_reservation_id.as_deref(),
        )
        .expect("finalize impl");

        // Step 2: IndependentVerification passes (`VERDICT: PASS`)
        let h2 = rt
            .dispatch_orchestrated_operation_atomic(&ops[1].operation_id, false, false)
            .expect("dispatch verify 1");
        rt.finalize_orchestrated_operation(
            &h2.operation_id,
            &h2.attempt_id,
            adapters::TurnEndKind::Completed,
            "Checked compilation.\nVERDICT: PASS".into(),
            None,
            None,
            true,
            h2.budget_reservation_id.as_deref(),
        )
        .expect("finalize verify 1");

        // Step 3: Codex TechnicalReview rejects (`VERDICT: REVISE — handle edge case`)!
        // Must NOT mark technical_accepted = true; must enqueue ReviseImplementation -> IndependentVerification -> TechnicalReview
        // and increment consecutive_revision_failures to 1!
        let h3 = rt
            .dispatch_orchestrated_operation_atomic(&ops[2].operation_id, false, false)
            .expect("dispatch tech review 1");
        rt.finalize_orchestrated_operation(
            &h3.operation_id,
            &h3.attempt_id,
            adapters::TurnEndKind::Completed,
            "Edge case missing in v().\nVERDICT: REVISE — handle zero input".into(),
            None,
            None,
            true,
            h3.budget_reservation_id.as_deref(),
        )
        .expect("finalize tech review 1");

        let snap_after_r1 = rt.snapshot();
        let t_r1 = snap_after_r1
            .orchestration
            .tasks
            .iter()
            .find(|t| t.task_id == task.task_id)
            .unwrap();
        assert!(
            !t_r1.technical_accepted,
            "VERDICT: REVISE must NEVER falsely mark technical_accepted = true"
        );
        assert_eq!(t_r1.consecutive_revision_failures, 1);
        assert!(!t_r1.reassessment_required);

        let mut task_ops_r1: Vec<orchestration::RuntimeOperation> = snap_after_r1
            .orchestration
            .operations
            .into_iter()
            .filter(|o| o.task_id == task.task_id && o.state == OperationState::Queued)
            .collect();
        task_ops_r1.sort_by_key(|o| o.sequence_order);
        assert_eq!(
            task_ops_r1.iter().map(|o| o.kind).collect::<Vec<_>>(),
            vec![
                OperationKind::ReviseImplementation,
                OperationKind::IndependentVerification,
                OperationKind::TechnicalReview,
            ]
        );

        // Execute Revision #1 (consumes 1 unit of Implementation Revision budget 5)
        let h4 = rt
            .dispatch_orchestrated_operation_atomic(&task_ops_r1[0].operation_id, false, false)
            .expect("dispatch revise 1");
        rt.finalize_orchestrated_operation(
            &h4.operation_id,
            &h4.attempt_id,
            adapters::TurnEndKind::Completed,
            "Revised src/lib.rs attempt 1".into(),
            None,
            None,
            true,
            h4.budget_reservation_id.as_deref(),
        )
        .expect("finalize revise 1");

        // IndependentVerification #2 outputs `VERDICT: FAIL` -> 2nd consecutive revision failure!
        // Must trigger `reassessment_required == true` and `TaskState::Blocked`!
        let h5 = rt
            .dispatch_orchestrated_operation_atomic(&task_ops_r1[1].operation_id, false, false)
            .expect("dispatch verify 2");
        rt.finalize_orchestrated_operation(
            &h5.operation_id,
            &h5.attempt_id,
            adapters::TurnEndKind::Completed,
            "Unit test failed on zero input.\nVERDICT: FAIL — regression on 0".into(),
            None,
            None,
            true,
            h5.budget_reservation_id.as_deref(),
        )
        .expect("finalize verify 2");

        let snap_after_r2 = rt.snapshot();
        let t_r2 = snap_after_r2
            .orchestration
            .tasks
            .iter()
            .find(|t| t.task_id == task.task_id)
            .unwrap();
        assert_eq!(t_r2.consecutive_revision_failures, 2);
        assert!(
            t_r2.reassessment_required,
            "2 consecutive failed revisions must trigger Mandatory Reassessment Gate"
        );
        assert_eq!(t_r2.state, TaskState::Blocked);

        // Queued ReviseImplementation #2 is deterministically blocked by HG-05 until explicit reassessment!
        let mut queued_r2: Vec<orchestration::RuntimeOperation> = snap_after_r2
            .orchestration
            .operations
            .into_iter()
            .filter(|o| o.task_id == task.task_id && o.state == OperationState::Queued)
            .collect();
        queued_r2.sort_by_key(|o| o.sequence_order);
        assert_eq!(queued_r2[0].kind, OperationKind::ReviseImplementation);
        let blocked_disp =
            rt.dispatch_orchestrated_operation_atomic(&queued_r2[0].operation_id, false, false);
        assert!(blocked_disp.is_err());
        assert!(blocked_disp.unwrap_err().contains("Reassessment"));

        // Perform explicit reassessment (consumes 1/2 Reassessment budget), then finish Revise -> Verify(PASS) -> TechReview(APPROVE)
        rt.reassess_orchestrated_task(&task.task_id, "Identified root cause in zero guard")
            .expect("reassess");

        let h6 = rt
            .dispatch_orchestrated_operation_atomic(&queued_r2[0].operation_id, false, false)
            .expect("dispatch revise 2 after reassessment");
        rt.finalize_orchestrated_operation(
            &h6.operation_id,
            &h6.attempt_id,
            adapters::TurnEndKind::Completed,
            "Fixed zero guard cleanly".into(),
            None,
            None,
            true,
            h6.budget_reservation_id.as_deref(),
        )
        .expect("finalize revise 2");

        let h7 = rt
            .dispatch_orchestrated_operation_atomic(&queued_r2[1].operation_id, false, false)
            .expect("dispatch verify 3");
        rt.finalize_orchestrated_operation(
            &h7.operation_id,
            &h7.attempt_id,
            adapters::TurnEndKind::Completed,
            "All checks green.\nVERDICT: PASS".into(),
            None,
            None,
            true,
            h7.budget_reservation_id.as_deref(),
        )
        .expect("finalize verify 3");

        let h8 = rt
            .dispatch_orchestrated_operation_atomic(&queued_r2[2].operation_id, false, false)
            .expect("dispatch tech review 2");
        rt.finalize_orchestrated_operation(
            &h8.operation_id,
            &h8.attempt_id,
            adapters::TurnEndKind::Completed,
            "Clean bounded fix verified.\nVERDICT: APPROVE".into(),
            None,
            None,
            true,
            h8.budget_reservation_id.as_deref(),
        )
        .expect("finalize tech review 2");

        let final_snap = rt.snapshot();
        let final_task = final_snap
            .orchestration
            .tasks
            .iter()
            .find(|t| t.task_id == task.task_id)
            .unwrap();
        assert!(final_task.technical_accepted);
        assert_eq!(final_task.state, TaskState::Accepted);
        let impl_rev_used = final_snap
            .budgets
            .iter()
            .find(|b| b.key == "implementation_revision")
            .unwrap()
            .used;
        let reassess_used = final_snap
            .budgets
            .iter()
            .find(|b| b.key == "reassessment")
            .unwrap()
            .used;
        assert_eq!(impl_rev_used, 2);
        assert_eq!(reassess_used, 1);

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn batch_b_vcp_scoped_local_commit_stages_only_target_paths_in_isolated_temp_git_repo() {
        let (store, p) = temp_store("batch_b_vcp_git");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");

        // Create an isolated temporary Git repository in `std::env::temp_dir()` (NEVER touches live repo!)
        let tmp_repo = std::env::temp_dir().join(format!("bridge_v2_vcp_repo_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_repo.join("src")).expect("mkdir src");
        let repo_str = tmp_repo.to_string_lossy().to_string();

        let run_git_setup = |args: &[&str]| -> String {
            let out = std::process::Command::new("git")
                .current_dir(&tmp_repo)
                .args(args)
                .output()
                .expect("spawn git in temp repo");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).to_string()
        };

        run_git_setup(&["init"]);
        run_git_setup(&["config", "user.email", "bridge-v2-test@local.invalid"]);
        run_git_setup(&["config", "user.name", "Bridge V2 Test"]);
        std::fs::write(tmp_repo.join("src").join("scoped.rs"), "pub fn a() -> i32 { 1 }\n")
            .expect("write initial scoped.rs");
        std::fs::write(tmp_repo.join("unrelated_tracked.txt"), "initial user note\n")
            .expect("write initial unrelated");
        run_git_setup(&["add", "."]);
        run_git_setup(&["commit", "-m", "initial baseline"]);

        // Modify BOTH `src/scoped.rs` (in `target_paths`) AND unrelated files outside `target_paths`!
        std::fs::write(tmp_repo.join("src").join("scoped.rs"), "pub fn a() -> i32 { 42 }\n")
            .expect("edit scoped.rs");
        std::fs::write(tmp_repo.join("unrelated_tracked.txt"), "dirty user edit outside scope\n")
            .expect("edit unrelated tracked");
        std::fs::write(tmp_repo.join("unrelated_untracked.log"), "untracked scratch log\n")
            .expect("write unrelated untracked");

        let md = "```bridge-plan\n{\"title\":\"Scoped VCP Commit\",\"objective\":\"Preserve only src/scoped.rs\",\"target_paths\":[\"src/scoped.rs\"],\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\"}\n```";
        let (_, plan_opt) = extract_plan_from_markdown(md, &repo_str);
        let proposal = plan_opt.expect("plan");
        let (task, ops, _) = rt
            .create_task_from_plan_proposal(&proposal, "TempVcpProj", &repo_str, true, false)
            .expect("create planned task");

        // Run Implement -> Verify -> TechReview -> User Accept -> Completed
        for op in &ops {
            let h = rt
                .dispatch_orchestrated_operation_atomic(&op.operation_id, false, false)
                .expect("dispatch op");
            rt.finalize_orchestrated_operation(
                &h.operation_id,
                &h.attempt_id,
                adapters::TurnEndKind::Completed,
                "VERDICT: APPROVE".into(),
                None,
                None,
                true,
                h.budget_reservation_id.as_deref(),
            )
            .expect("finalize op");
        }
        rt.accept_task_as_user(&task.task_id)
            .expect("user acceptance -> Completed");

        // 1. While `vcp_local_commit_enabled` is false (default), VCP commit MUST refuse!
        let disabled_res = rt.preserve_verified_code_vcp_commit(&task.task_id);
        assert!(disabled_res.is_err());

        // 2. Enable `vcp_local_commit_enabled` in Settings -> Security and execute VCP local commit
        rt.update_app_setting("vcp_local_commit_enabled", "true")
            .expect("enable vcp");
        let commit_hash = rt
            .preserve_verified_code_vcp_commit(&task.task_id)
            .expect("vcp scoped local commit");
        assert!(!commit_hash.is_empty());

        // 3. Verify HEAD commit contains ONLY `src/scoped.rs` and commit message `vcp(<task_id>): Scoped VCP Commit`
        let committed_files = run_git_setup(&["show", "--pretty=", "--name-only", "HEAD"]);
        assert_eq!(committed_files.trim(), "src/scoped.rs");
        let subject = run_git_setup(&["log", "-1", "--pretty=%s"]);
        assert_eq!(
            subject.trim(),
            format!("vcp({}): Scoped VCP Commit", task.task_id)
        );

        // 4. Verify `unrelated_tracked.txt` and `unrelated_untracked.log` remain untouched & unstaged in working tree!
        let status_after = run_git_setup(&["status", "--porcelain"]);
        assert!(
            status_after.contains(" M unrelated_tracked.txt"),
            "Unrelated modified file outside target_paths must remain unstaged in working tree, got:\n{}",
            status_after
        );
        assert!(
            status_after.contains("?? unrelated_untracked.log"),
            "Unrelated untracked file outside target_paths must remain untracked, got:\n{}",
            status_after
        );
        assert!(
            !status_after.contains("scoped.rs"),
            "Scoped target file must be cleanly committed"
        );

        // 5. Verify no remote exists and VCP commit artifact is projected into Live Artifacts
        let remotes = run_git_setup(&["remote"]);
        assert!(remotes.trim().is_empty());
        let vcp_arts = build_live_artifacts(&rt.snapshot(), "TempVcpProj", &task.task_id, "Verification", "VCP Local Commit");
        assert_eq!(vcp_arts.len(), 1);
        assert!(vcp_arts[0].preview.as_str().contains(&commit_hash));

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_repo);
        let _ = std::fs::remove_file(p);
    }

    // =========================================================================
    // Stage 1 (`Phase 1–5 V2 Alignment`) Automated Verification Suite (6 Tests)
    // =========================================================================

    #[test]
    fn stage1_model_and_effort_resolver_minimum_sufficient_effort_and_codex_lock() {
        use adapters::ModelOption;
        use orchestration::plan::{
            default_direct_chat_agy_effort, escalate_effort_step, minimum_sufficient_effort,
            resolve_agy_effort_capability, resolve_agy_model_capability,
            resolve_target_effort_for_operation,
        };

        // 1. Minimum Sufficient Effort table (`II.7`): CX1 -> low, CX2 -> medium, CX3/CX4 -> high
        assert_eq!(minimum_sufficient_effort("CX1", OperationKind::ImplementChange), "low");
        assert_eq!(minimum_sufficient_effort("CX2", OperationKind::ImplementChange), "medium");
        assert_eq!(minimum_sufficient_effort("CX3", OperationKind::ImplementChange), "high");
        assert_eq!(minimum_sufficient_effort("CX4", OperationKind::ImplementChange), "high");
        assert_eq!(default_direct_chat_agy_effort(SlotId::Codex), "");
        assert_eq!(default_direct_chat_agy_effort(SlotId::Hydrogen), "low");
        assert_eq!(default_direct_chat_agy_effort(SlotId::Neon), "medium");
        assert_eq!(escalate_effort_step("low"), "medium");
        assert_eq!(escalate_effort_step("medium"), "high");
        assert_eq!(escalate_effort_step("high"), "high");

        // 2. Slot 1 · Codex NEVER receives model/effort overrides (`AAH-R10`)
        assert_eq!(
            resolve_target_effort_for_operation(
                SlotId::Codex,
                OperationKind::TechnicalReview,
                "CX4",
                "RK4",
                "high",
            ),
            ""
        );
        assert_eq!(
            resolve_target_effort_for_operation(
                SlotId::Codex,
                OperationKind::FrameTaskPrompt,
                "CX3",
                "RK3",
                "high",
            ),
            ""
        );

        // 3. AGY capability matching & clamping (`low` / `medium` / `high`)
        let models = vec![
            ModelOption {
                id: "gemini-2.5-flash".into(),
                display_name: "Gemini 2.5 Flash".into(),
                default_effort: Some("low".into()),
                supported_efforts: vec!["low".into(), "medium".into()],
            },
            ModelOption {
                id: "gemini-2.5-pro".into(),
                display_name: "Gemini 2.5 Pro".into(),
                default_effort: Some("medium".into()),
                supported_efforts: vec!["low".into(), "medium".into(), "high".into()],
            },
        ];
        assert_eq!(
            resolve_agy_model_capability(SlotId::Codex, "strong", "CX4", &models),
            None
        );
        assert_eq!(
            resolve_agy_model_capability(SlotId::Hydrogen, "fast", "CX1", &models).as_deref(),
            Some("gemini-2.5-flash")
        );
        assert_eq!(
            resolve_agy_model_capability(SlotId::Neon, "strong", "CX3", &models).as_deref(),
            Some("gemini-2.5-pro")
        );
        // Capability clamp when a fast model only exposes ["low", "medium"]
        assert_eq!(
            resolve_agy_effort_capability("high", &["low".to_string(), "medium".to_string()]).as_deref(),
            Some("medium")
        );
        assert_eq!(
            resolve_agy_effort_capability("high", &[]).as_deref(),
            Some("high")
        );
    }

    #[test]
    fn stage1_progressive_effort_escalation_on_repeated_revision_failures() {
        let (store, p) = temp_store("stage1_escalation");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        rt.set_slot_connected_for_test(SlotId::Codex, "codex-esc1");
        rt.set_slot_connected_for_test(SlotId::Neon, "agy-neon-esc1");
        rt.set_slot_connected_for_test(SlotId::Carbon, "agy-carbon-esc1");

        let tmp_ws = std::env::temp_dir().join(format!("bridge_v2_esc_ws_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join("src")).expect("mkdir");
        std::fs::write(tmp_ws.join("src").join("mod.rs"), "pub fn run() {}\n").expect("seed");
        let ws_str = tmp_ws.to_string_lossy().to_string();

        // Start with CX1 (`executor_effort = "low"`, `verifier_effort = "low"`)
        let md = "```bridge-plan\n{\n  \"title\": \"Progressive Escalation Test\",\n  \"objective\": \"Test CX1 low -> 1st revision stays low -> 2nd revision escalates to medium\",\n  \"target_paths\": [\"src/mod.rs\"],\n  \"complexity\": \"CX1\",\n  \"risk_level\": \"RK1\",\n  \"executor_slot\": \"neon\",\n  \"verifier_slot\": \"carbon\"\n}\n```";
        let (_, plan_opt) = extract_plan_from_markdown(md, &ws_str);
        let proposal = plan_opt.expect("plan");
        assert_eq!(proposal.complexity, "CX1");
        assert_eq!(proposal.executor_effort, "low");

        let (task, ops, _) = rt
            .create_task_from_plan_proposal(&proposal, "Bridge V2", &ws_str, true, false)
            .expect("create planned task");
        assert_eq!(ops[0].complexity_level, "CX1");
        assert_eq!(ops[0].target_effort, "low");
        assert_eq!(ops[2].target_effort, ""); // Codex TechnicalReview stays native ("")

        // Finish initial ImplementChange ("low")
        let h1 = rt
            .dispatch_orchestrated_operation_atomic(&ops[0].operation_id, false, false)
            .expect("dispatch impl");
        rt.finalize_orchestrated_operation(
            &h1.operation_id,
            &h1.attempt_id,
            adapters::TurnEndKind::Completed,
            "Initial CX1 edit".into(),
            None,
            None,
            true,
            h1.budget_reservation_id.as_deref(),
        )
        .expect("finalize impl");

        // Verification #1 fails (`VERDICT: FAIL`) -> 1st revision cycle (`consecutive_revision_failures == 1`)
        // Cause-driven rule: 1st revision MUST KEEP effort at `"low"` (supplying concrete error evidence first)
        let h2 = rt
            .dispatch_orchestrated_operation_atomic(&ops[1].operation_id, false, false)
            .expect("dispatch verify 1");
        rt.finalize_orchestrated_operation(
            &h2.operation_id,
            &h2.attempt_id,
            adapters::TurnEndKind::Completed,
            "Assertion mismatch.\nVERDICT: FAIL — missing return value".into(),
            None,
            None,
            true,
            h2.budget_reservation_id.as_deref(),
        )
        .expect("finalize verify 1");

        let mut rev1_ops: Vec<orchestration::RuntimeOperation> = rt
            .snapshot()
            .orchestration
            .operations
            .into_iter()
            .filter(|o| o.task_id == task.task_id && o.state == OperationState::Queued)
            .collect();
        rev1_ops.sort_by_key(|o| o.sequence_order);
        assert_eq!(rev1_ops[0].kind, OperationKind::ReviseImplementation);
        assert_eq!(
            rev1_ops[0].target_effort, "low",
            "1st revision must preserve Minimum Sufficient Effort ('low') before escalating"
        );

        // Execute Revision #1 ("low"), then Verification #2 fails (`VERDICT: REVISE`) -> 2nd consecutive failure!
        // Cause-driven rule: 2nd+ revision MUST escalate effort +1 bounded step (`"low" -> "medium"`)!
        let h3 = rt
            .dispatch_orchestrated_operation_atomic(&rev1_ops[0].operation_id, false, false)
            .expect("dispatch rev 1");
        rt.finalize_orchestrated_operation(
            &h3.operation_id,
            &h3.attempt_id,
            adapters::TurnEndKind::Completed,
            "Revision 1 applied".into(),
            None,
            None,
            true,
            h3.budget_reservation_id.as_deref(),
        )
        .expect("finalize rev 1");

        let h4 = rt
            .dispatch_orchestrated_operation_atomic(&rev1_ops[1].operation_id, false, false)
            .expect("dispatch verify 2");
        rt.finalize_orchestrated_operation(
            &h4.operation_id,
            &h4.attempt_id,
            adapters::TurnEndKind::Completed,
            "Still failing edge condition.\nVERDICT: REVISE — boundary off by 1".into(),
            None,
            None,
            true,
            h4.budget_reservation_id.as_deref(),
        )
        .expect("finalize verify 2");

        let mut rev2_ops: Vec<orchestration::RuntimeOperation> = rt
            .snapshot()
            .orchestration
            .operations
            .into_iter()
            .filter(|o| o.task_id == task.task_id && o.state == OperationState::Queued)
            .collect();
        rev2_ops.sort_by_key(|o| o.sequence_order);
        assert_eq!(rev2_ops[0].kind, OperationKind::ReviseImplementation);
        assert_eq!(
            rev2_ops[0].target_effort, "medium",
            "2nd consecutive failed revision must escalate effort +1 bounded step ('low' -> 'medium')"
        );
        assert!(
            rev2_ops[0].routing_rationale.contains("'low' -> 'medium'"),
            "Escalated operation must record transparent routing_rationale, got: {}",
            rev2_ops[0].routing_rationale
        );

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn stage1_flexible_slot_locked_to_agy_provider_pas05() {
        let p = std::env::temp_dir().join(format!(
            "bridge_v2_pas05_{}.sqlite",
            Uuid::new_v4()
        ));
        {
            let store = StateStore::open_at(p.clone()).expect("open store");
            // Simulate a legacy pre-Stage-1 SQLite row where `flexible` had `provider = 'codex'`
            let mut stale = store
                .load_slots()
                .expect("load slots")
                .into_iter()
                .find(|s| s.slot_id == "flexible")
                .expect("flexible row");
            stale.provider = "codex".into();
            store.upsert_slot(&stale).expect("write stale flexible row");
        }

        // Reopen RuntimeManager -> `AgentSlotRuntimeView::from_persisted` + `PAS05` lock must enforce `ProviderKind::Agy`!
        let store2 = StateStore::open_at(p.clone()).expect("reopen store");
        let rt = RuntimeManager::new(store2, Arc::new(|_| {})).expect("rt");
        assert_eq!(rt.snapshot().slot(SlotId::Flexible).provider, ProviderKind::Agy);
        assert!(!SlotId::Flexible.allows_provider_switch());
        assert!(rt.toggle_flexible_provider("C:\\ws").is_err());
        assert!(rt.set_flexible_provider(ProviderKind::Codex, "C:\\ws").is_err());
        assert!(rt.set_flexible_provider(ProviderKind::Agy, "C:\\ws").is_ok());

        rt.shutdown_all();
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn stage1_schema_v6_to_v7_non_destructive_migration_and_vi_default() {
        let p = std::env::temp_dir().join(format!(
            "bridge_v2_v6_to_v7_{}.sqlite",
            Uuid::new_v4()
        ));

        // 1. Seed a real v6 database (without v7 columns/tables, with `language = 'en'`, `flexible = 'codex'`,
        //    an existing task, an existing operation, and non-zero budget usage)
        {
            let conn = rusqlite::Connection::open(&p).expect("open raw v6 sqlite");
            conn.execute_batch(
                "
                CREATE TABLE schema_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                INSERT INTO schema_meta (key, value) VALUES ('schema_version', '6');

                CREATE TABLE app_settings (key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at TEXT NOT NULL);
                INSERT INTO app_settings (key, value, updated_at) VALUES ('language', 'en', '2026-12-12T00:00:00Z');
                INSERT INTO app_settings (key, value, updated_at) VALUES ('vcp_local_commit_enabled', 'true', '2026-12-12T00:00:00Z');

                CREATE TABLE agent_slots (
                    slot_id TEXT PRIMARY KEY,
                    provider TEXT NOT NULL,
                    selected_session_id TEXT NOT NULL DEFAULT '',
                    selected_session_title TEXT NOT NULL DEFAULT '',
                    requested_model TEXT NOT NULL DEFAULT '',
                    requested_effort TEXT NOT NULL DEFAULT '',
                    observed_model TEXT NOT NULL DEFAULT '',
                    observed_effort TEXT NOT NULL DEFAULT '',
                    workspace_path TEXT NOT NULL DEFAULT '',
                    session_generation INTEGER NOT NULL DEFAULT 0,
                    current_assignment TEXT NOT NULL DEFAULT '',
                    assigned_role TEXT NOT NULL DEFAULT 'manual_chat',
                    operation_state TEXT NOT NULL DEFAULT 'idle',
                    last_operation_id TEXT NOT NULL DEFAULT '',
                    updated_at TEXT NOT NULL DEFAULT ''
                );
                INSERT INTO agent_slots (slot_id, provider, selected_session_id, assigned_role, updated_at)
                VALUES ('flexible', 'codex', 'legacy-sess', 'manual_chat', '2026-12-12T00:00:00Z');

                CREATE TABLE shared_budgets (
                    budget_key TEXT PRIMARY KEY,
                    label TEXT NOT NULL,
                    used INTEGER NOT NULL DEFAULT 0,
                    max_limit INTEGER NOT NULL
                );
                INSERT INTO shared_budgets (budget_key, label, used, max_limit)
                VALUES ('implementation_revision', 'Implementation Revision', 2, 5);

                CREATE TABLE orchestrated_tasks (
                    task_id TEXT PRIMARY KEY,
                    title TEXT NOT NULL,
                    objective TEXT NOT NULL DEFAULT '',
                    project_id TEXT NOT NULL DEFAULT '',
                    workspace_path TEXT NOT NULL DEFAULT '',
                    target_paths_json TEXT NOT NULL DEFAULT '[]',
                    depends_on_json TEXT NOT NULL DEFAULT '[]',
                    supervisor_slot TEXT NOT NULL DEFAULT 'codex',
                    executor_slot TEXT NOT NULL DEFAULT 'neon',
                    verifier_slot TEXT NOT NULL DEFAULT 'carbon',
                    state TEXT NOT NULL DEFAULT 'draft',
                    technical_accepted INTEGER NOT NULL DEFAULT 0,
                    user_accepted INTEGER NOT NULL DEFAULT 0,
                    consecutive_revision_failures INTEGER NOT NULL DEFAULT 0,
                    reassessment_required INTEGER NOT NULL DEFAULT 0,
                    reassessment_completed INTEGER NOT NULL DEFAULT 0,
                    blocker_reason TEXT NOT NULL DEFAULT '',
                    created_at TEXT NOT NULL DEFAULT '',
                    updated_at TEXT NOT NULL DEFAULT ''
                );
                INSERT INTO orchestrated_tasks (task_id, title, objective, project_id, workspace_path, state, created_at, updated_at)
                VALUES ('TASK-V6-01', 'Legacy V6 Task', 'Must survive v7 migration intact', 'Bridge V2', 'C:\\ws', 'ready', '2026-12-12T00:00:00Z', '2026-12-12T00:00:00Z');

                CREATE TABLE orchestration_operations (
                    operation_id TEXT PRIMARY KEY,
                    task_id TEXT NOT NULL,
                    assignment_id TEXT NOT NULL DEFAULT '',
                    sequence_order INTEGER NOT NULL,
                    kind TEXT NOT NULL,
                    slot_id TEXT NOT NULL,
                    role TEXT NOT NULL,
                    state TEXT NOT NULL,
                    waiting_reason TEXT NOT NULL DEFAULT '',
                    depends_on_ops_json TEXT NOT NULL DEFAULT '[]',
                    transport_retries_used INTEGER NOT NULL DEFAULT 0,
                    transport_retry_limit INTEGER NOT NULL DEFAULT 3,
                    quota_reset_at TEXT NOT NULL DEFAULT '',
                    blocker_reason TEXT NOT NULL DEFAULT '',
                    evidence_summary TEXT NOT NULL DEFAULT '',
                    pre_snapshot_json TEXT NOT NULL DEFAULT '',
                    post_snapshot_json TEXT NOT NULL DEFAULT '',
                    stop_confirmed INTEGER NOT NULL DEFAULT 1,
                    created_at TEXT NOT NULL DEFAULT '',
                    updated_at TEXT NOT NULL DEFAULT ''
                );
                INSERT INTO orchestration_operations (operation_id, task_id, sequence_order, kind, slot_id, role, state)
                VALUES ('OP-V6-01', 'TASK-V6-01', 1, 'implement_change', 'neon', 'senior_executor', 'queued');
                ",
            )
            .expect("seed v6 schema");
        }

        // 2. Open StateStore -> migrates cleanly to CURRENT_SCHEMA_VERSION (>= 7) non-destructively!
        {
            let store = StateStore::open_at(p.clone()).expect("migrate v6 -> latest");
            assert_eq!(store.schema_version().expect("ver"), storage::CURRENT_SCHEMA_VERSION);
            assert!(storage::CURRENT_SCHEMA_VERSION >= 8);

            // Language upgraded once from 'en' -> 'vi', while custom `vcp_local_commit_enabled = true` is preserved!
            let cfg = store.load_app_settings().expect("settings");
            assert_eq!(cfg.language, "vi");
            assert!(cfg.vcp_local_commit_enabled);

            // Flexible slot normalized to 'agy' (`PAS05`)
            let flex = store
                .load_slots()
                .expect("slots")
                .into_iter()
                .find(|s| s.slot_id == "flexible")
                .expect("flexible");
            assert_eq!(flex.provider, "agy");

            // Existing v6 task, operation, and budget usage preserved 100%!
            let tasks = store.load_orchestrated_tasks().expect("tasks");
            assert_eq!(tasks.len(), 1);
            assert_eq!(tasks[0].task_id, "TASK-V6-01");
            let ops = store.load_orchestration_operations().expect("ops");
            assert_eq!(ops.len(), 1);
            assert_eq!(ops[0].operation_id, "OP-V6-01");
            assert_eq!(ops[0].complexity_level, "CX2");
            let budgets = store.load_budgets().expect("budgets");
            let impl_rev = budgets
                .iter()
                .find(|b| b.key == "implementation_revision")
                .expect("impl_rev");
            assert_eq!(impl_rev.used, 2);

            // User explicitly switches language back to English ('en') on v7
            store
                .set_app_setting("language", "en")
                .expect("user explicitly chooses en");
        }

        // 3. Reopen v7 database -> explicit user choice `'en'` MUST persist without being overwritten!
        {
            let store_reopened = StateStore::open_at(p.clone()).expect("reopen v7");
            let cfg2 = store_reopened.load_app_settings().expect("settings2");
            assert_eq!(
                cfg2.language, "en",
                "User's explicit English choice on v7 must persist across restarts"
            );
        }

        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn stage1_layer2_vietnamese_prompt_injection_and_plan_routing_metadata() {
        use orchestration::OrchestrationEngine;

        let tmp_ws = std::env::temp_dir().join(format!("bridge_v2_l2_ws_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join("src")).expect("mkdir");
        let ws_str = tmp_ws.to_string_lossy().to_string();

        // 1. Plan mode prompt injection: Vietnamese when `"vi"`, English-neutral when `"en"`
        let plan_prompt_vi =
            append_plan_mode_instruction_localized("Thêm bộ dịch sidecar", "Bridge V2", &ws_str, "vi");
        assert!(plan_prompt_vi.contains("Tiếng Việt"));
        assert!(plan_prompt_vi.contains("\"complexity\""));
        assert!(plan_prompt_vi.contains("\"executor_effort\""));

        let plan_prompt_en =
            append_plan_mode_instruction_localized("Add sidecar translator", "Bridge V2", &ws_str, "en");
        assert!(!plan_prompt_en.contains("Yêu cầu Ngôn ngữ (Tiếng Việt)"));
        assert!(plan_prompt_en.contains("\"complexity\""));

        // 2. Plan parser extracts adaptive routing metadata (`complexity`, `risk_level`, `executor_effort`, `verifier_effort`)
        let md = "Phân tích kiến trúc:\n```bridge-plan\n{\n  \"title\": \"Tối ưu hóa Điều phối Thích ứng\",\n  \"objective\": \"Áp dụng CX3 cho tác vụ liên mô-đun\",\n  \"target_paths\": [\"src/runtime/mod.rs\"],\n  \"complexity\": \"CX3\",\n  \"risk_level\": \"RK3\",\n  \"executor_slot\": \"neon\",\n  \"verifier_slot\": \"carbon\"\n}\n```";
        let (_, parsed_opt) = extract_plan_from_markdown(md, &ws_str);
        let plan = parsed_opt.expect("parsed CX3 plan");
        assert!(plan.is_valid);
        assert_eq!(plan.complexity, "CX3");
        assert_eq!(plan.risk_level, "RK3");
        assert_eq!(plan.executor_effort, "high");
        assert_eq!(plan.verifier_effort, "medium");

        // 3. Orchestration step dispatch prompt: Vietnamese directive injected when `"vi"`, machine `VERDICT:` preserved!
        let mut engine = OrchestrationEngine::new(
            orchestration::OrchestrationControlRecord::default(),
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
            vec![],
        );
        let gov = GovernanceEngine::new(vec![], vec![], vec![], vec![], vec![]);
        let (_task, ops) = engine
            .create_planned_task_with_routing(&plan, "Bridge V2".into(), ws_str.clone(), vec![])
            .expect("create planned task");
        let verify_op = ops
            .iter()
            .find(|o| o.kind == OperationKind::IndependentVerification)
            .expect("verify op");

        let disp_vi = engine
            .build_bounded_dispatch_prompt_localized(
                &verify_op.operation_id,
                &gov,
                AgentRole::IndependentReviewer,
                "vi",
            )
            .expect("disp_vi");
        assert!(disp_vi.contains("YÊU CẦU NGÔN NGỮ"));
        assert!(disp_vi.contains("Tiếng Việt"));
        assert!(disp_vi.contains("VERDICT: PASS"));
        assert!(disp_vi.contains("VERDICT: FAIL"));

        let disp_en = engine
            .build_bounded_dispatch_prompt_localized(
                &verify_op.operation_id,
                &gov,
                AgentRole::IndependentReviewer,
                "en",
            )
            .expect("disp_en");
        assert!(!disp_en.contains("YÊU CẦU NGÔN NGỮ"));
        assert!(disp_en.contains("VERDICT: PASS"));

        let _ = std::fs::remove_dir_all(&tmp_ws);
    }

    #[test]
    fn stage1_layer3_sidecar_translation_cache_hit_miss_and_zero_slot_budget_impact() {
        use std::sync::atomic::AtomicUsize;

        let (store, p) = temp_store("stage1_l3_translator");
        let call_counter = Arc::new(AtomicUsize::new(0));
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");

        {
            let counter_clone = Arc::clone(&call_counter);
            rt.set_test_translate_fn(Arc::new(move |src| {
                counter_clone.fetch_add(1, Ordering::SeqCst);
                Ok(format!("[Bản dịch TV] {}", src))
            }));
        }

        let budgets_before = rt.snapshot().budgets;
        let slots_before: Vec<(String, SlotOperationState, usize)> = SlotId::ALL
            .iter()
            .map(|&sid| {
                let s = rt.snapshot().slot(sid).clone();
                (s.selected_session_id, s.operation_state, s.messages.len())
            })
            .collect();

        let msg_key = "msg:codex:turn-en-01";
        let raw_en = "Completed architectural review of `RuntimeManager`.\nVERDICT: APPROVE";

        // 1. Cache Miss -> Sidecar translates asynchronously once and persists to `message_translations`
        rt.translate_or_toggle_vi(msg_key.into(), raw_en.into());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while std::time::Instant::now() < deadline {
            if rt.snapshot().translations.contains_key(msg_key) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }

        let snap1 = rt.snapshot();
        assert_eq!(call_counter.load(Ordering::SeqCst), 1, "Sidecar must run exactly once on cache miss");
        let cached = snap1.translations.get(msg_key).expect("translation cached");
        assert_eq!(cached.translated_vi, format!("[Bản dịch TV] {}", raw_en));
        assert!(!snap1.hidden_translation_keys.contains(msg_key));

        // 2. Second click on same unchanged message toggles Hide (`0` extra translator calls!)
        rt.translate_or_toggle_vi(msg_key.into(), raw_en.into());
        assert!(rt.snapshot().hidden_translation_keys.contains(msg_key));
        assert_eq!(call_counter.load(Ordering::SeqCst), 1);

        // 3. Third click toggles Show from memory/SQLite cache (`0` extra translator calls!)
        rt.translate_or_toggle_vi(msg_key.into(), raw_en.into());
        assert!(!rt.snapshot().hidden_translation_keys.contains(msg_key));
        assert_eq!(call_counter.load(Ordering::SeqCst), 1);

        // 4. Zero impact on 5 Agent Slots, session bindings, messages, participations, or 5/5/3/3/2 budgets!
        let snap_after = rt.snapshot();
        assert_eq!(snap_after.budgets, budgets_before, "Translator must consume 0 shared budgets");
        assert!(snap_after.orchestration.participations.is_empty(), "Translator must record 0 slot participations");
        let slots_after: Vec<(String, SlotOperationState, usize)> = SlotId::ALL
            .iter()
            .map(|&sid| {
                let s = snap_after.slot(sid).clone();
                (s.selected_session_id, s.operation_state, s.messages.len())
            })
            .collect();
        assert_eq!(slots_after, slots_before, "Translator must never touch any of the 5 Agent Slots");

        rt.shutdown_all();

        // 5. Cold reopen hits SQLite `message_translations` cache immediately with `0` sidecar invocations!
        let store2 = StateStore::open_at(p.clone()).expect("reopen store");
        let rt2 = RuntimeManager::new(store2, Arc::new(|_| {})).expect("rt2");
        {
            let counter_clone2 = Arc::clone(&call_counter);
            rt2.set_test_translate_fn(Arc::new(move |_src| {
                counter_clone2.fetch_add(1, Ordering::SeqCst);
                Ok("SHOULD NOT BE CALLED".into())
            }));
        }
        assert!(
            rt2.snapshot().translations.contains_key(msg_key),
            "SQLite message_translations cache must hydrate on cold startup"
        );
        // Clicking toggle on cold-reopened cached translation hides/shows with 0 calls
        rt2.translate_or_toggle_vi(msg_key.into(), raw_en.into());
        assert_eq!(call_counter.load(Ordering::SeqCst), 1);

        rt2.shutdown_all();
        let _ = std::fs::remove_file(p);
    }

    // =========================================================================
    // Stage 2 Automated Verification Suites (`Phase 6–8` + Carryover Points 1..3)
    // =========================================================================

    #[test]
    fn stage2_point2_task_scoped_approval_on_old_task_never_causes_denied_on_new_task() {
        let (store, p) = temp_store("stage2_point2_scope");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        let tmp_ws = std::env::temp_dir().join(format!("bridge_v2_s2_p2_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join("src")).expect("mkdir src");
        std::fs::create_dir_all(tmp_ws.join("docs")).expect("mkdir docs");
        let ws_str = tmp_ws.to_string_lossy().to_string();

        // 1. Create older task (`TASK-OLD`) on Neon and grant a Task-scoped write approval
        let md_old = "```bridge-plan\n{\"title\":\"Old Approved Task\",\"objective\":\"Update src/a.rs\",\"target_paths\":[\"src/a.rs\"],\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\"}\n```";
        let (_, old_plan_opt) = extract_plan_from_markdown(md_old, &ws_str);
        let (old_task, _, _) = rt
            .create_task_from_plan_proposal(
                &old_plan_opt.unwrap(),
                "Bridge V2",
                &ws_str,
                true,
                false,
            )
            .expect("create & approve old task");
        assert!(
            rt.snapshot().governance.approvals.iter().any(|ap| {
                ap.is_active_grant()
                    && ap.target_slot_id == "neon"
                    && ap.scope == governance::ApprovalScope::Task
                    && ap.task_id == old_task.task_id
            }),
            "Old task must have an active Task-scoped write approval on Neon"
        );

        // 2. Create a brand-new unapproved task (`Create Plan Only`) on Neon in the SAME workspace!
        let md_new = "```bridge-plan\n{\"title\":\"New Unapproved Task\",\"objective\":\"Update src/b.rs\",\"target_paths\":[\"src/b.rs\"],\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\"}\n```";
        let (_, new_plan_opt) = extract_plan_from_markdown(md_new, &ws_str);
        let (new_task, new_ops, _) = rt
            .create_task_from_plan_proposal(
                &new_plan_opt.unwrap(),
                "Bridge V2",
                &ws_str,
                false,
                false,
            )
            .expect("create new task plan-only");
        let new_impl = new_ops
            .iter()
            .find(|o| o.kind == OperationKind::ImplementChange)
            .expect("new impl op");

        // Evaluate HG-07 on `new_task`: MUST return `Waiting for Approval` (`ApprovalRequired`), NEVER `Denied`!
        let eval_unapproved = rt.evaluate_handover_for_operation(&new_impl.operation_id, false);
        let hg07 = eval_unapproved
            .gates
            .iter()
            .find(|g| g.gate_id == "HG-07")
            .expect("HG-07");
        assert!(!hg07.passed);
        assert!(
            hg07.detail.contains("Waiting for Approval"),
            "New unapproved task MUST be ApprovalRequired (Waiting for Approval), NOT Denied: {}",
            hg07.detail
        );
        assert!(!hg07.detail.contains("Governance Denied"));

        // Verify Vietnamese localization of the HG-07 blocker never leaks raw English codes
        let vi_blocker = localize_handover_blocker(
            eval_unapproved.first_blocker.as_deref().unwrap_or(""),
            true,
        );
        assert!(vi_blocker.contains("Cổng HG-07"));
        assert!(vi_blocker.contains("phê duyệt quyền ghi"));

        // 3. Grant a ConditionallyApproved grant on `new_task` restricted strictly to `src/`,
        //    then verify a genuine path-prefix violation (`docs/guide.md`) on the SAME task STILL returns `Denied`!
        let req = rt
            .request_governance_approval(
                SlotId::Neon,
                "write_workspace_source",
                "Bridge V2",
                &ws_str,
                &new_task.task_id,
                governance::ApprovalScope::Task,
                "Conditional src-only grant",
                vec![],
            )
            .expect("request conditional");
        rt.decide_governance_approval(
            &req.approval_id,
            governance::ApprovalActor::ProductAuthorityUi,
            ApprovalStatus::ConditionallyApproved,
            Some(vec![governance::ApprovalCondition {
                condition_id: "cond-src-only".into(),
                description: "Only src/ allowed".into(),
                allowed_path_prefixes: vec!["src/".into()],
                requires_independent_verification: false,
                satisfied: true,
            }]),
            "Approved for src/ only",
        )
        .expect("approve conditional");

        let same_task_violation = rt.evaluate_governance_action(
            SlotId::Neon,
            AgentRole::SeniorExecutor,
            governance::GovernanceAction::WriteWorkspaceSource {
                target_paths: vec!["docs/guide.md".into()],
            },
            "Bridge V2",
            &ws_str,
            &new_task.task_id,
            None,
            false,
        );
        assert_eq!(
            same_task_violation.outcome,
            governance::PermissionOutcome::Denied,
            "Genuine conditional path violation on the SAME task must still fail closed with Denied"
        );

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn stage2_full_vs_delta_prompt_assembly_and_empty_until_dispatched() {
        let (store, p) = temp_store("stage2_pam01_pam02");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        let tmp_ws = std::env::temp_dir().join(format!("bridge_v2_s2_pam_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join("src")).expect("mkdir src");
        std::fs::write(tmp_ws.join("src").join("lib.rs"), "pub fn v() -> u32 { 1 }\n")
            .expect("seed lib.rs");
        let ws_str = tmp_ws.to_string_lossy().to_string();

        // Bind live sessions on Neon, Carbon, and Codex so session continuity is tracked
        rt.set_slot_connected_for_test(SlotId::Neon, "agy-neon-sess-1");
        rt.set_slot_connected_for_test(SlotId::Carbon, "agy-carbon-sess-1");
        rt.set_slot_connected_for_test(SlotId::Codex, "codex-thread-1");

        let md = "```bridge-plan\n{\"title\":\"Delta Continuation Audit\",\"objective\":\"Verify PAM01 then PAM02\",\"target_paths\":[\"src/lib.rs\"],\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\"}\n```";
        let (_, plan_opt) = extract_plan_from_markdown(md, &ws_str);
        let (task, ops, _) = rt
            .create_task_from_plan_proposal(
                &plan_opt.unwrap(),
                "Bridge V2",
                &ws_str,
                true,
                false,
            )
            .expect("create planned task");

        // 1. Before dispatch: ALL queued operations MUST have `dispatched_prompt == ""` and `assembly_mode == ""`!
        for queued in &rt.snapshot().orchestration.operations {
            assert_eq!(queued.task_id, task.task_id);
            assert!(
                queued.dispatched_prompt.is_empty(),
                "Unstarted step {} must have empty dispatched_prompt",
                queued.operation_id
            );
            assert!(queued.assembly_mode.is_empty());
        }

        // 2. First dispatch on Neon (`ImplementChange`) -> MUST use `Full` (`PAM01`)
        let impl_op_id = ops[0].operation_id.clone();
        let ver_op_id = ops[1].operation_id.clone();
        let h_impl = rt
            .dispatch_orchestrated_operation_atomic(&impl_op_id, false, false)
            .expect("dispatch impl");
        assert!(h_impl.prompt_text.contains("PAM01"));
        let impl_dispatched = rt
            .snapshot()
            .orchestration
            .operations
            .into_iter()
            .find(|o| o.operation_id == impl_op_id)
            .expect("impl op");
        assert_eq!(impl_dispatched.assembly_mode, "full");
        assert_eq!(impl_dispatched.dispatched_prompt, h_impl.prompt_text);

        // Next queued step (`ver_op_id`) MUST STILL have `dispatched_prompt == ""`!
        let ver_still_queued = rt
            .snapshot()
            .orchestration
            .operations
            .into_iter()
            .find(|o| o.operation_id == ver_op_id)
            .expect("ver op");
        assert!(ver_still_queued.dispatched_prompt.is_empty());

        rt.finalize_orchestrated_operation(
            &h_impl.operation_id,
            &h_impl.attempt_id,
            adapters::TurnEndKind::Completed,
            "Implemented initial v().".into(),
            None,
            None,
            true,
            h_impl.budget_reservation_id.as_deref(),
        )
        .expect("complete impl");

        // 3. Carbon runs `IndependentVerification` and requests revision (`VERDICT: FAIL`)
        let h_ver = rt
            .dispatch_orchestrated_operation_atomic(&ver_op_id, false, false)
            .expect("dispatch verify");
        assert!(
            h_ver.prompt_text.contains("PAM01"),
            "Carbon's first turn on this task must use PAM01 Full"
        );
        rt.finalize_orchestrated_operation(
            &h_ver.operation_id,
            &h_ver.attempt_id,
            adapters::TurnEndKind::Completed,
            "Missing edge-case check.\nVERDICT: FAIL — handle zero input".into(),
            None,
            None,
            true,
            None,
        )
        .expect("complete verify with FAIL");

        // 4. Newly queued `ReviseImplementation` on Neon (same session `agy-neon-sess-1`, same generation):
        //    empty before dispatch, then `Delta` (`PAM02`) upon dispatch — substantially shorter than `PAM01`!
        let rev_op = rt
            .snapshot()
            .orchestration
            .operations
            .into_iter()
            .find(|o| o.task_id == task.task_id && o.kind == OperationKind::ReviseImplementation)
            .expect("queued revise op");
        assert!(rev_op.dispatched_prompt.is_empty());

        let h_rev = rt
            .dispatch_orchestrated_operation_atomic(&rev_op.operation_id, false, false)
            .expect("dispatch revise on Neon");
        let rev_after = rt
            .snapshot()
            .orchestration
            .operations
            .into_iter()
            .find(|o| o.operation_id == rev_op.operation_id)
            .expect("rev after dispatch");
        assert_eq!(rev_after.assembly_mode, "delta");
        assert!(h_rev.prompt_text.contains("PAM02"));
        assert!(
            h_rev.prompt_text.contains("handle zero input"),
            "Delta prompt must carry new verifier findings"
        );
        assert!(
            h_rev.prompt_text.len() < h_impl.prompt_text.len(),
            "PAM02 Delta prompt ({}) must be more compact than PAM01 Full prompt ({})",
            h_rev.prompt_text.len(),
            h_impl.prompt_text.len()
        );

        rt.finalize_orchestrated_operation(
            &h_rev.operation_id,
            &h_rev.attempt_id,
            adapters::TurnEndKind::Completed,
            "Added zero-input guard.".into(),
            None,
            None,
            true,
            h_rev.budget_reservation_id.as_deref(),
        )
        .expect("complete revise");

        // 5. Simulate Neon session change (new session ID) on another revision -> must fall back to `PAM01 Full`!
        rt.set_slot_connected_for_test(SlotId::Neon, "agy-neon-sess-NEW-2");
        let extra_rev = rt
            .enqueue_revision_for_task(&task.task_id, SlotId::Neon, Some(rev_op.operation_id))
            .expect("enqueue second rev");
        let h_rev_new_sess = rt
            .dispatch_orchestrated_operation_atomic(&extra_rev.operation_id, false, false)
            .expect("dispatch on new session");
        assert!(
            h_rev_new_sess.prompt_text.contains("PAM01"),
            "Changed native_session_id must fall back safely to PAM01 Full context"
        );

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn stage2_blind_first_independent_verification_withholds_executor_self_assessment() {
        let (store, p) = temp_store("stage2_blind_first");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        let tmp_ws = std::env::temp_dir().join(format!("bridge_v2_s2_blind_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join("src")).expect("mkdir src");
        std::fs::write(tmp_ws.join("src").join("calc.rs"), "pub fn add(a: i32, b: i32) -> i32 { a + b }\n")
            .expect("write calc.rs");
        let ws_str = tmp_ws.to_string_lossy().to_string();

        let md = "```bridge-plan\n{\"title\":\"Blind Review Check\",\"objective\":\"Verify calc.rs implementation\",\"target_paths\":[\"src/calc.rs\"],\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\"}\n```";
        let (_, plan_opt) = extract_plan_from_markdown(md, &ws_str);
        let (_task, ops, _) = rt
            .create_task_from_plan_proposal(&plan_opt.unwrap(), "Bridge V2", &ws_str, true, false)
            .expect("create planned task");

        let impl_id = ops[0].operation_id.clone();
        let ver_id = ops[1].operation_id.clone();
        let tr_id = ops[2].operation_id.clone();

        let h_impl = rt
            .dispatch_orchestrated_operation_atomic(&impl_id, false, false)
            .expect("dispatch impl");
        std::fs::write(
            tmp_ws.join("src").join("calc.rs"),
            "pub fn add(a: i32, b: i32) -> i32 { a.saturating_add(b) }\n",
        )
        .expect("modify calc.rs");
        let biased_executor_claim = "EXECUTOR_SECRET_SELF_PRAISE_MARKER_998877: Everything is 100% bug-free, no need to inspect edge cases!";
        rt.finalize_orchestrated_operation(
            &h_impl.operation_id,
            &h_impl.attempt_id,
            adapters::TurnEndKind::Completed,
            biased_executor_claim.into(),
            None,
            None,
            true,
            h_impl.budget_reservation_id.as_deref(),
        )
        .expect("complete impl");

        // 1. Dispatch `IndependentVerification` on Carbon -> MUST withhold `biased_executor_claim`,
        //    while including machine-observed diff and SHA-256 fingerprint of `src/calc.rs`!
        let h_ver = rt
            .dispatch_orchestrated_operation_atomic(&ver_id, false, false)
            .expect("dispatch blind verify");
        assert!(
            !h_ver.prompt_text.contains("EXECUTOR_SECRET_SELF_PRAISE_MARKER_998877"),
            "Blind-First IndependentVerification MUST NOT leak Executor self-assessment prose!"
        );
        assert!(h_ver.prompt_text.contains("BLIND-FIRST"));
        assert!(h_ver.prompt_text.contains("src/calc.rs"));
        assert!(h_ver.prompt_text.contains("sha256:"));

        let verifier_finding = "CARBON_INDEPENDENT_FINDING_4455: Verified saturating_add in src/calc.rs.\nVERDICT: PASS";
        rt.finalize_orchestrated_operation(
            &h_ver.operation_id,
            &h_ver.attempt_id,
            adapters::TurnEndKind::Completed,
            verifier_finding.into(),
            None,
            None,
            true,
            None,
        )
        .expect("complete blind verify");

        // 2. Dispatch `TechnicalReview` on Codex -> receives BOTH Carbon's independent finding AND Executor's summary + SHA-256 manifest!
        let h_tr = rt
            .dispatch_orchestrated_operation_atomic(&tr_id, false, false)
            .expect("dispatch codex tech review");
        assert!(
            h_tr.prompt_text.contains("CARBON_INDEPENDENT_FINDING_4455"),
            "Codex TechnicalReview must receive Independent Verifier findings"
        );
        assert!(
            h_tr.prompt_text.contains("EXECUTOR_SECRET_SELF_PRAISE_MARKER_998877"),
            "Codex TechnicalReview must also receive Executor summary for cross-checking"
        );
        assert!(h_tr.prompt_text.contains("sha256:"));

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn stage2_multi_task_plan_decomposition_cycle_detection_and_sequential_dependency_gate() {
        let (store, p) = temp_store("stage2_multitask_dag");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        let tmp_ws = std::env::temp_dir().join(format!("bridge_v2_s2_mt_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join("src")).expect("mkdir src");
        std::fs::write(tmp_ws.join("src").join("schema.rs"), "// schema\n").expect("seed schema");
        std::fs::write(tmp_ws.join("src").join("ui.rs"), "// ui\n").expect("seed ui");
        let ws_str = tmp_ws.to_string_lossy().to_string();

        // 1. Cycle detection: `T01 -> T02 -> T01` MUST be rejected (`is_valid == false`)!
        let cyclic_md = "```bridge-plan\n{\n  \"title\": \"Cyclic Multi-Task Plan\",\n  \"complexity\": \"CX3\",\n  \"tasks\": [\n    {\"id\":\"T01\",\"title\":\"Step A\",\"target_paths\":[\"src/schema.rs\"],\"depends_on\":[\"T02\"]},\n    {\"id\":\"T02\",\"title\":\"Step B\",\"target_paths\":[\"src/ui.rs\"],\"depends_on\":[\"T01\"]}\n  ]\n}\n```";
        let (_, cyclic_opt) = extract_plan_from_markdown(cyclic_md, &ws_str);
        let cyclic_plan = cyclic_opt.expect("parsed cyclic plan");
        assert!(!cyclic_plan.is_valid, "Cyclic task graph must be marked invalid");
        assert!(
            cyclic_plan.validation_warning.to_ascii_lowercase().contains("cycle"),
            "Validation warning must explain dependency cycle: {}",
            cyclic_plan.validation_warning
        );
        assert!(
            rt.create_task_from_plan_proposal(&cyclic_plan, "Bridge V2", &ws_str, true, false)
                .is_err()
        );

        // 2. Valid 2-task sequential plan (`T01` -> `T02` where `T02` depends_on `["T01"]`)
        let valid_md = "```bridge-plan\n{\n  \"title\": \"Two-Stage Migration\",\n  \"objective\": \"Stage 1 schema then Stage 2 UI\",\n  \"complexity\": \"CX3\",\n  \"risk_level\": \"RK2\",\n  \"tasks\": [\n    {\"id\":\"T01\",\"title\":\"Schema Foundation\",\"objective\":\"Add v8 columns\",\"target_paths\":[\"src/schema.rs\"],\"depends_on\":[],\"executor_slot\":\"hydrogen\",\"verifier_slot\":\"carbon\"},\n    {\"id\":\"T02\",\"title\":\"UI Inspector Wiring\",\"objective\":\"Bind Step Prompt box\",\"target_paths\":[\"src/ui.rs\"],\"depends_on\":[\"T01\"],\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\"}\n  ]\n}\n```";
        let (_, valid_opt) = extract_plan_from_markdown(valid_md, &ws_str);
        let valid_plan = valid_opt.expect("parsed valid multi-task plan");
        assert!(valid_plan.is_valid, "warn={}", valid_plan.validation_warning);
        assert_eq!(valid_plan.tasks.len(), 2);

        let (t1, t1_ops, _) = rt
            .create_task_from_plan_proposal(&valid_plan, "Bridge V2", &ws_str, true, false)
            .expect("create multi-task chain");

        let snap = rt.snapshot();
        assert_eq!(
            snap.orchestration.control.active_task_id, t1.task_id,
            "Head task T01 must become initial active_task_id"
        );
        let t2 = snap
            .orchestration
            .tasks
            .iter()
            .find(|t| t.task_id != t1.task_id && t.depends_on.contains(&t1.task_id))
            .expect("T02 created with depends_on = [T01]")
            .clone();
        let t2_first_op = snap
            .orchestration
            .operations
            .iter()
            .filter(|o| o.task_id == t2.task_id)
            .min_by_key(|o| o.sequence_order)
            .expect("T02 first op")
            .clone();

        // 3. Before `T01` reaches `Accepted`/`Completed`, `HG-01` MUST block `T02`!
        let early_t2_eval = rt.evaluate_handover_for_operation(&t2_first_op.operation_id, false);
        assert!(!early_t2_eval.all_passed);
        assert!(
            early_t2_eval
                .gates
                .iter()
                .any(|g| g.gate_id == "HG-01" && !g.passed),
            "HG-01 must block T02 while T01 is not yet Accepted/Completed"
        );

        // 4. Complete all 3 operations of `T01` (`ImplementChange -> IndependentVerification -> TechnicalReview`) -> `T01` reaches `Accepted`
        for op in &t1_ops {
            let h = rt
                .dispatch_orchestrated_operation_atomic(&op.operation_id, false, false)
                .expect("dispatch T01 op");
            rt.finalize_orchestrated_operation(
                &h.operation_id,
                &h.attempt_id,
                adapters::TurnEndKind::Completed,
                "VERDICT: APPROVE".into(),
                None,
                None,
                true,
                h.budget_reservation_id.as_deref(),
            )
            .expect("finalize T01 op");
        }
        let t1_after = rt
            .snapshot()
            .orchestration
            .tasks
            .into_iter()
            .find(|t| t.task_id == t1.task_id)
            .unwrap();
        assert_eq!(t1_after.state, TaskState::Accepted);

        // 5. Now `T02`'s `HG-01` AND `HG-07` (preauthorized on Approve & Start!) pass cleanly!
        let ready_t2_eval = rt.evaluate_handover_for_operation(&t2_first_op.operation_id, false);
        assert!(
            ready_t2_eval.all_passed,
            "T02 must become immediately eligible once T01 reaches Accepted: {:?}",
            ready_t2_eval.first_blocker
        );

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn stage2_vcp_sha256_candidate_digest_blocks_post_review_tampering_and_durable_artifacts_persist() {
        let (store, p) = temp_store("stage2_vcp_digest_artifacts");
        let tmp_repo = std::env::temp_dir().join(format!("bridge_v2_s2_vcp_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_repo.join("src")).expect("mkdir src");
        let repo_str = tmp_repo.to_string_lossy().to_string();

        let run_git = |args: &[&str]| -> String {
            let out = std::process::Command::new("git")
                .current_dir(&tmp_repo)
                .args(args)
                .output()
                .expect("git in temp_repo");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).to_string()
        };
        run_git(&["init"]);
        run_git(&["config", "user.email", "stage2-vcp@local.invalid"]);
        run_git(&["config", "user.name", "Stage 2 VCP Test"]);
        std::fs::write(tmp_repo.join("src").join("core.rs"), "pub fn answer() -> i32 { 1 }\n")
            .expect("seed core.rs");
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "baseline"]);

        let task_id = {
            let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
            rt.update_app_setting("vcp_local_commit_enabled", "true")
                .expect("enable vcp");

            let md = "```bridge-plan\n{\"title\":\"SHA256 Digest Gate\",\"objective\":\"Verify post-review drift block\",\"target_paths\":[\"src/core.rs\"],\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\"}\n```";
            let (_, plan_opt) = extract_plan_from_markdown(md, &repo_str);
            let (task, ops, _) = rt
                .create_task_from_plan_proposal(&plan_opt.unwrap(), "VcpProj", &repo_str, true, false)
                .expect("create planned task");

            // Verified edit during ImplementChange
            std::fs::write(tmp_repo.join("src").join("core.rs"), "pub fn answer() -> i32 { 42 }\n")
                .expect("verified edit");

            for op in &ops {
                let h = rt
                    .dispatch_orchestrated_operation_atomic(&op.operation_id, false, false)
                    .expect("dispatch");
                rt.finalize_orchestrated_operation(
                    &h.operation_id,
                    &h.attempt_id,
                    adapters::TurnEndKind::Completed,
                    "VERDICT: APPROVE".into(),
                    None,
                    None,
                    true,
                    h.budget_reservation_id.as_deref(),
                )
                .expect("finalize");
            }
            rt.accept_task_as_user(&task.task_id)
                .expect("user accept -> Completed");

            // 1. Tamper with `src/core.rs` AFTER TechnicalReview + User Acceptance!
            std::fs::write(
                tmp_repo.join("src").join("core.rs"),
                "pub fn answer() -> i32 { 9999 /* unreviewed tamper */ }\n",
            )
            .expect("tamper post-review");

            // VCP Local Commit MUST fail closed (`EIC12`) BEFORE `git add` / `git commit`!
            let tamper_err = rt
                .preserve_verified_code_vcp_commit(&task.task_id)
                .expect_err("VCP must block post-review file tampering");
            assert!(
                tamper_err.contains("EIC12") && tamper_err.contains("src/core.rs"),
                "Error must cite EIC12 and drifted file src/core.rs: {}",
                tamper_err
            );
            let staged_after_abort = run_git(&["diff", "--cached", "--name-only"]);
            assert!(
                staged_after_abort.trim().is_empty(),
                "Failed digest check must abort before staging anything"
            );

            // 2. Restore exact reviewed content (`42`) -> SHA-256 matches `verified_digest_json` -> VCP commit succeeds!
            std::fs::write(tmp_repo.join("src").join("core.rs"), "pub fn answer() -> i32 { 42 }\n")
                .expect("restore reviewed content");
            let commit_hash = rt
                .preserve_verified_code_vcp_commit(&task.task_id)
                .expect("VCP commit succeeds when SHA-256 matches");
            assert!(!commit_hash.is_empty());

            rt.shutdown_all();
            task.task_id
        };

        // 3. Cold reopen SQLite v9 store -> verify `CURRENT_SCHEMA_VERSION == 9` and durable `artifacts_registry` hydration!
        {
            let store2 = StateStore::open_at(p.clone()).expect("reopen v9");
            assert_eq!(store2.schema_version().unwrap(), storage::CURRENT_SCHEMA_VERSION);
            assert_eq!(storage::CURRENT_SCHEMA_VERSION, 10);
            let reg = store2.load_artifacts_registry().expect("load artifacts_registry");
            assert!(
                reg.iter().any(|a| a.task_id == task_id && a.artifact_type == "plan"),
                "Plan artifact persisted"
            );
            assert!(
                reg.iter().any(|a| a.task_id == task_id && a.artifact_type == "implementation"),
                "Implementation artifact persisted"
            );
            assert!(
                reg.iter().any(|a| a.task_id == task_id && a.artifact_type == "verification"),
                "Verification artifact persisted"
            );
            assert!(
                reg.iter().any(|a| a.task_id == task_id && a.artifact_type == "review"),
                "Codex review artifact persisted"
            );
            assert!(
                reg.iter()
                    .any(|a| a.task_id == task_id && a.artifact_type == "vcp_commit" && !a.content_hash.is_empty()),
                "VCP commit artifact persisted with SHA-256 content_hash"
            );

            let rt2 = RuntimeManager::new(store2, Arc::new(|_| {})).expect("rt2");
            let ui_arts = build_live_artifacts(&rt2.snapshot(), "VcpProj", &task_id, "All", "");
            assert!(
                ui_arts.len() >= 5,
                "ArtifactsPage must hydrate durable artifacts_registry records across restart (got {})",
                ui_arts.len()
            );
            rt2.shutdown_all();
        }

        let _ = std::fs::remove_dir_all(&tmp_repo);
        let _ = std::fs::remove_file(p);
    }

    // =========================================================================
    // Stage 3 Final Release Verification Suites (`Phase 9 / X.21` & `X.4 / X.16 / X.18`)
    // =========================================================================

    #[test]
    fn stage3_acp_scoped_permission_mediation_allows_authorized_target_write_and_blocks_out_of_scope_or_shell() {
        use adapters::agy::{
            evaluate_agy_permission_request, AcpPermissionDecision, NativeTurnPermissionPolicy,
        };
        use serde_json::json;

        let tmp_ws = std::env::temp_dir().join(format!("bridge_v2_s3_acp_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join("vi-du")).expect("mkdir vi-du");
        std::fs::create_dir_all(tmp_ws.join("src")).expect("mkdir src");
        std::fs::write(tmp_ws.join("src").join("other.rs"), "pub fn untouched() {}\n")
            .expect("seed other.rs");
        std::fs::write(tmp_ws.join(".env"), "SECRET_KEY=do_not_read\n").expect("seed .env");
        let ws_str = tmp_ws.to_string_lossy().to_string();
        let abs_target = tmp_ws
            .join("vi-du")
            .join("danh-sach-di-cho.md")
            .to_string_lossy()
            .to_string();

        let standard_options = json!([
            { "optionId": "opt-allow-always", "kind": "allow_always", "name": "Always Allow" },
            { "optionId": "opt-allow-once", "kind": "allow_once", "name": "Allow Once" },
            { "optionId": "opt-reject", "kind": "reject_once", "name": "Reject" }
        ]);

        let write_policy = NativeTurnPermissionPolicy::authorized_scoped_write(
            &ws_str,
            vec!["vi-du/danh-sach-di-cho.md".to_string()],
            "Implement",
            true,
        );

        // 1. Authorized scoped file write (`vi-du/danh-sach-di-cho.md` relative & absolute) during `ImplementChange`
        //    MUST select single-use `opt-allow-once` (NEVER `opt-allow-always`!)
        let allow_rel = evaluate_agy_permission_request(
            "session/request_permission",
            &json!({
                "options": standard_options,
                "toolCall": {
                    "kind": "edit",
                    "title": "write_to_file",
                    "rawInput": { "TargetFile": "vi-du/danh-sach-di-cho.md" }
                }
            }),
            &write_policy,
        );
        assert!(matches!(
            allow_rel,
            AcpPermissionDecision::SelectAllowOnce {
                ref option_id,
                ref activity_summary,
            } if option_id == "opt-allow-once" && !activity_summary.is_empty()
        ));

        let allow_abs = evaluate_agy_permission_request(
            "session/request_permission",
            &json!({
                "options": standard_options,
                "toolCall": {
                    "kind": "write",
                    "locations": [{ "path": abs_target }]
                }
            }),
            &write_policy,
        );
        assert!(matches!(
            allow_abs,
            AcpPermissionDecision::SelectAllowOnce { ref option_id, .. } if option_id == "opt-allow-once"
        ));

        // 2. If ACP server only offers `allow_always` (no single-use `allow_once`), MUST fail closed!
        let only_always = evaluate_agy_permission_request(
            "session/request_permission",
            &json!({
                "options": [{ "optionId": "opt-allow-always", "kind": "allow_always" }],
                "toolCall": {
                    "kind": "write",
                    "rawInput": { "path": "vi-du/danh-sach-di-cho.md" }
                }
            }),
            &write_policy,
        );
        assert!(matches!(only_always, AcpPermissionDecision::CancelSafely { .. }));

        // 3. Out-of-scope file inside workspace (`src/other.rs`), traversal escape (`../escape.md`),
        //    empty target path on write, and `.env` secret access MUST all fail closed (`CancelSafely`)!
        for bad_write in [
            json!({ "kind": "edit", "rawInput": { "path": "src/other.rs" } }),
            json!({ "kind": "write", "rawInput": { "path": "../escape.md" } }),
            json!({ "kind": "write", "rawInput": {} }),
            json!({ "kind": "read", "rawInput": { "path": ".env" } }),
            json!({ "kind": "read", "rawInput": { "path": "../outside.txt" } }),
        ] {
            let dec = evaluate_agy_permission_request(
                "session/request_permission",
                &json!({ "options": standard_options, "toolCall": bad_write }),
                &write_policy,
            );
            assert!(
                matches!(dec, AcpPermissionDecision::CancelSafely { .. }),
                "Expected CancelSafely for {:?}, got {:?}",
                bad_write,
                dec
            );
        }

        // 4. In-workspace read (`src/other.rs`) is allowed via `allow_once`, whereas shell/git execution
        //    (`run_command` / `powershell` / `git push`) MUST always fail closed!
        let in_ws_read = evaluate_agy_permission_request(
            "session/request_permission",
            &json!({
                "options": standard_options,
                "toolCall": { "kind": "read", "name": "view_file", "rawInput": { "path": "src/other.rs" } }
            }),
            &write_policy,
        );
        assert!(matches!(in_ws_read, AcpPermissionDecision::SelectAllowOnce { .. }));

        for shell_call in [
            json!({ "kind": "execute", "name": "run_command", "rawInput": { "CommandLine": "git push origin main" } }),
            json!({ "kind": "terminal", "name": "powershell", "rawInput": { "command": "Remove-Item -Recurse *" } }),
        ] {
            let dec = evaluate_agy_permission_request(
                "session/request_permission",
                &json!({ "options": standard_options, "toolCall": shell_call }),
                &write_policy,
            );
            assert!(matches!(dec, AcpPermissionDecision::CancelSafely { .. }));
        }

        // 5. Read-only contexts (`IndependentVerification` & `DirectManualChat`) MUST block writes even to `vi-du/danh-sach-di-cho.md`
        //    while still allowing in-workspace reads!
        for ctx_label in ["Verify", "DirectManualChat"] {
            let ro_policy =
                NativeTurnPermissionPolicy::read_only_in_workspace(&ws_str, ctx_label, true);
            let write_attempt = evaluate_agy_permission_request(
                "session/request_permission",
                &json!({
                    "options": standard_options,
                    "toolCall": { "kind": "write", "rawInput": { "path": "vi-du/danh-sach-di-cho.md" } }
                }),
                &ro_policy,
            );
            assert!(
                matches!(write_attempt, AcpPermissionDecision::CancelSafely { .. }),
                "{} must reject file writes",
                ctx_label
            );

            let read_attempt = evaluate_agy_permission_request(
                "session/request_permission",
                &json!({
                    "options": standard_options,
                    "toolCall": { "kind": "read", "rawInput": { "path": "src/other.rs" } }
                }),
                &ro_policy,
            );
            assert!(matches!(read_attempt, AcpPermissionDecision::SelectAllowOnce { .. }));
        }

        let _ = std::fs::remove_dir_all(&tmp_ws);
    }

    #[test]
    fn stage3_flow_card_concise_step_objective_localized_outcome_and_cleanup_preserves_budgets_and_sessions() {
        let (store, p) = temp_store("stage3_ux_and_cleanup");
        let tmp_ws = std::env::temp_dir().join(format!("bridge_v2_s3_clean_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join("vi-du")).expect("mkdir vi-du");
        let ws_str = tmp_ws.to_string_lossy().to_string();

        // Populate 2,050 journal rows: `append_journal` enforces `<= MAX_RETAINED_JOURNAL_ROWS` (`2,000`),
        // and `prune_slot_journal(1500)` deterministically trims a tighter custom cap (`500` rows pruned).
        for i in 0..2050 {
            store
                .append_journal("neon", "TEST-JOURNAL", &format!("entry-{}", i))
                .expect("append journal");
        }
        assert_eq!(
            store
                .prune_slot_journal(storage::MAX_RETAINED_JOURNAL_ROWS)
                .expect("already capped at 2000"),
            0
        );
        let pruned = store.prune_slot_journal(1500).expect("prune journal to 1500");
        assert_eq!(pruned, 500);

        {
            let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
            rt.set_slot_connected_for_test(SlotId::Codex, "codex-persist-sess");
            rt.set_slot_connected_for_test(SlotId::Neon, "agy-neon-persist-sess");
            rt.set_slot_connected_for_test(SlotId::Carbon, "agy-carbon-persist-sess");
            rt.toggle_favorite(
                ProviderKind::Codex,
                "codex-persist-sess",
                "Pinned Supervisor Thread",
                &ws_str,
                "2026-12-13T04:00:00Z",
            )
            .expect("pin favorite");

            // 1. Task A: `ImplementChange` finishes with `0` modified target files and empty prose ->
            //    verify concise Vietnamese `step_objective`, localized rationale, and honest 0-file outcome (zero raw `[head_changed=...]`!)
            let md_a = "```bridge-plan\n{\"title\":\"Tạo danh sách đi chợ\",\"objective\":\"Tạo tệp vi-du/danh-sach-di-cho.md\",\"target_paths\":[\"vi-du/danh-sach-di-cho.md\"],\"complexity\":\"CX1\",\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\",\"steps_summary\":[\"Tạo tệp vi-du/danh-sach-di-cho.md với 5 món thực phẩm.\",\"Carbon kiểm tra tệp trên đĩa.\",\"Codex duyệt kỹ thuật cuối.\"]}\n```";
            let (_, plan_a) = extract_plan_from_markdown(md_a, &ws_str);
            let (task_a, ops_a, _) = rt
                .create_task_from_plan_proposal(&plan_a.unwrap(), "Bridge V2", &ws_str, true, false)
                .expect("create task A");

            assert_eq!(
                ops_a[0].step_objective,
                "Tạo tệp vi-du/danh-sach-di-cho.md với 5 món thực phẩm."
            );
            assert_eq!(ops_a[1].step_objective, "Carbon kiểm tra tệp trên đĩa.");
            assert_eq!(ops_a[2].step_objective, "Codex duyệt kỹ thuật cuối.");
            let localized_rat = localize_routing_rationale(&ops_a[0], true);
            assert!(
                localized_rat.contains("Mức suy luận tối thiểu đủ dùng")
                    && !localized_rat.contains("Minimum Sufficient Effort"),
                "Vietnamese rationale must not leak raw English: {}",
                localized_rat
            );

            let h_a0 = rt
                .dispatch_orchestrated_operation_atomic(&ops_a[0].operation_id, false, false)
                .expect("dispatch A0");
            rt.finalize_orchestrated_operation(
                &h_a0.operation_id,
                &h_a0.attempt_id,
                adapters::TurnEndKind::Completed,
                String::new(), // empty prose + 0 changed files on disk
                None,
                None,
                true,
                h_a0.budget_reservation_id.as_deref(),
            )
            .expect("finalize A0 empty");

            let a0_after = rt
                .snapshot()
                .orchestration
                .operations
                .into_iter()
                .find(|o| o.operation_id == ops_a[0].operation_id)
                .unwrap();
            assert!(
                a0_after.evidence_summary.contains("0 tệp thay đổi")
                    && !a0_after.evidence_summary.contains("head_changed="),
                "0-file completion must report honest human Vietnamese without raw debug brackets: {}",
                a0_after.evidence_summary
            );

            // Trigger 1 revision on Task A so `implementation_revision` budget becomes `1/5`, then cancel Task A
            let h_a1 = rt
                .dispatch_orchestrated_operation_atomic(&ops_a[1].operation_id, false, false)
                .expect("dispatch A1");
            rt.finalize_orchestrated_operation(
                &h_a1.operation_id,
                &h_a1.attempt_id,
                adapters::TurnEndKind::Completed,
                "Chưa thấy tệp trên đĩa.\nVERDICT: FAIL — missing file".into(),
                None,
                None,
                true,
                None,
            )
            .expect("finalize A1 fail");
            let rev_a = rt
                .snapshot()
                .orchestration
                .operations
                .into_iter()
                .find(|o| o.task_id == task_a.task_id && o.kind == OperationKind::ReviseImplementation)
                .expect("queued revise A");
            // Dispatch ReviseImplementation (captures pre-snapshot), then write the target file DURING execution,
            // then finalize so `diff_workspace_snapshots` observes `1` changed target file AND `implementation_revision` budget becomes `1/5`!
            let h_arev = rt
                .dispatch_orchestrated_operation_atomic(&rev_a.operation_id, false, false)
                .expect("dispatch Arev");
            std::fs::write(
                tmp_ws.join("vi-du").join("danh-sach-di-cho.md"),
                "- Rau muống\n- Cá hồi\n",
            )
            .expect("write target file during execution");
            rt.finalize_orchestrated_operation(
                &h_arev.operation_id,
                &h_arev.attempt_id,
                adapters::TurnEndKind::Completed,
                String::new(),
                None,
                None,
                true,
                h_arev.budget_reservation_id.as_deref(),
            )
            .expect("finalize Arev with 1 changed target file");
            let arev_after = rt
                .snapshot()
                .orchestration
                .operations
                .into_iter()
                .find(|o| o.operation_id == rev_a.operation_id)
                .unwrap();
            assert!(
                arev_after.evidence_summary.contains("ghi nhận 1 tệp mục tiêu thay đổi trên đĩa"),
                "1-file completion must report observed target file change in Vietnamese: {}",
                arev_after.evidence_summary
            );

            // Cancel Task A so it reaches terminal `TaskState::Cancelled`
            rt.select_orchestrated_task(&task_a.task_id)
                .expect("select task A");
            rt.cancel_orchestration().expect("cancel task A");

            // 2. Task B: Completed workflow (`TaskState::Completed`)
            let md_b = "```bridge-plan\n{\"title\":\"Completed Task B\",\"objective\":\"Finish B\",\"target_paths\":[\"vi-du/danh-sach-di-cho.md\"],\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\"}\n```";
            let (_, plan_b) = extract_plan_from_markdown(md_b, &ws_str);
            let (task_b, ops_b, _) = rt
                .create_task_from_plan_proposal(&plan_b.unwrap(), "Bridge V2", &ws_str, true, false)
                .expect("create task B");
            for op in &ops_b {
                let h = rt
                    .dispatch_orchestrated_operation_atomic(&op.operation_id, false, false)
                    .expect("dispatch B");
                rt.finalize_orchestrated_operation(
                    &h.operation_id,
                    &h.attempt_id,
                    adapters::TurnEndKind::Completed,
                    "VERDICT: APPROVE".into(),
                    None,
                    None,
                    true,
                    h.budget_reservation_id.as_deref(),
                )
                .expect("finalize B");
            }
            rt.accept_task_as_user(&task_b.task_id).expect("complete task B");

            // 3. Task C: Unstarted idle draft (`TaskState::Ready`, 0 started operations)
            let md_c = "```bridge-plan\n{\"title\":\"Unstarted Draft C\",\"objective\":\"Draft only\",\"target_paths\":[\"vi-du/danh-sach-di-cho.md\"],\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\"}\n```";
            let (_, plan_c) = extract_plan_from_markdown(md_c, &ws_str);
            let (task_c, _, _) = rt
                .create_task_from_plan_proposal(&plan_c.unwrap(), "Bridge V2", &ws_str, false, false)
                .expect("create draft task C");

            // 4. Task D: Active In-Progress workflow (1st op completed, 2nd op still queued -> `InProgress`, NOT finished & NOT unstarted draft!)
            let md_d = "```bridge-plan\n{\"title\":\"InProgress Task D\",\"objective\":\"Keep D alive\",\"target_paths\":[\"vi-du/danh-sach-di-cho.md\"],\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\"}\n```";
            let (_, plan_d) = extract_plan_from_markdown(md_d, &ws_str);
            let (task_d, ops_d, _) = rt
                .create_task_from_plan_proposal(&plan_d.unwrap(), "Bridge V2", &ws_str, true, false)
                .expect("create active task D");
            let h_d0 = rt
                .dispatch_orchestrated_operation_atomic(&ops_d[0].operation_id, false, false)
                .expect("dispatch D0");
            // While D0 is `Running` (in-flight), cleanup MUST refuse!
            assert!(
                rt.cleanup_finished_and_draft_tasks(true).is_err(),
                "Cleanup must refuse while an orchestrated operation is Running"
            );
            rt.finalize_orchestrated_operation(
                &h_d0.operation_id,
                &h_d0.attempt_id,
                adapters::TurnEndKind::Completed,
                "D0 done".into(),
                None,
                None,
                true,
                h_d0.budget_reservation_id.as_deref(),
            )
            .expect("finalize D0");

            // Now orchestration is Idle:
            // - `cleanup_finished_and_draft_tasks(false)` removes terminal Task A (`Cancelled`) + Task B (`Completed`) = 2 tasks; keeps C (`Ready` draft) and D (`InProgress`)!
            let removed_terminal = rt
                .cleanup_finished_and_draft_tasks(false)
                .expect("cleanup finished only");
            assert_eq!(removed_terminal, 2);
            let remaining_ids_1: Vec<String> = rt
                .snapshot()
                .orchestration
                .tasks
                .iter()
                .map(|t| t.task_id.clone())
                .collect();
            assert!(remaining_ids_1.contains(&task_c.task_id));
            assert!(remaining_ids_1.contains(&task_d.task_id));
            assert!(!remaining_ids_1.contains(&task_a.task_id));
            assert!(!remaining_ids_1.contains(&task_b.task_id));

            // - `cleanup_finished_and_draft_tasks(true)` removes unstarted draft Task C = 1 task; keeps active InProgress Task D!
            let removed_drafts = rt
                .cleanup_finished_and_draft_tasks(true)
                .expect("cleanup including unstarted drafts");
            assert_eq!(removed_drafts, 1);
            let snap_after = rt.snapshot();
            assert_eq!(snap_after.orchestration.tasks.len(), 1);
            assert_eq!(snap_after.orchestration.tasks[0].task_id, task_d.task_id);

            // Verify 5-Slot sessions, favorites, and consumed `implementation_revision == 1` budget are 100% preserved!
            assert_eq!(
                snap_after.slot(SlotId::Codex).selected_session_id,
                "codex-persist-sess"
            );
            assert_eq!(
                snap_after.slot(SlotId::Neon).selected_session_id,
                "agy-neon-persist-sess"
            );
            assert_eq!(snap_after.favorites.len(), 1);
            let rev_budget_used = snap_after
                .budgets
                .iter()
                .find(|b| b.key == "implementation_revision")
                .unwrap()
                .used;
            assert_eq!(
                rev_budget_used, 1,
                "Cleanup must NEVER reset consumed 5/5/3/3/2 shared budgets (UNI-R042)"
            );

            rt.shutdown_all();
        }

        // Cold reopen SQLite v9 store -> confirm cleaned tasks stay deleted while active Task D, sessions, favorites & budgets persist!
        {
            let store2 = StateStore::open_at(p.clone()).expect("reopen v10");
            assert_eq!(store2.schema_version().unwrap(), storage::CURRENT_SCHEMA_VERSION);
            let rt2 = RuntimeManager::new(store2, Arc::new(|_| {})).expect("rt2");
            let snap2 = rt2.snapshot();
            assert_eq!(snap2.orchestration.tasks.len(), 1);
            assert_eq!(snap2.favorites.len(), 1);
            assert_eq!(
                snap2
                    .budgets
                    .iter()
                    .find(|b| b.key == "implementation_revision")
                    .unwrap()
                    .used,
                1
            );
            rt2.shutdown_all();
        }

        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn stage3_end_to_end_v2_lifecycle_plan_to_delta_revision_blind_verify_codex_review_vcp_and_restart_recovery() {
        let (store, p) = temp_store("stage3_full_e2e_v2");
        let tmp_repo = std::env::temp_dir().join(format!("bridge_v2_s3_e2e_repo_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_repo.join("src")).expect("mkdir src");
        let repo_str = tmp_repo.to_string_lossy().to_string();

        let run_git = |args: &[&str]| -> String {
            let out = std::process::Command::new("git")
                .current_dir(&tmp_repo)
                .args(args)
                .output()
                .expect("git");
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            String::from_utf8_lossy(&out.stdout).to_string()
        };
        run_git(&["init"]);
        run_git(&["config", "user.name", "Bridge V2 E2E"]);
        run_git(&["config", "user.email", "bridge-v2-e2e@local.invalid"]);
        std::fs::write(tmp_repo.join("src").join("calc.rs"), "pub fn clamp_pct(v: i32) -> i32 { v }\n")
            .expect("seed calc.rs");
        std::fs::write(tmp_repo.join("README.md"), "# Temp E2E Repo\n").expect("seed readme");
        run_git(&["add", "."]);
        run_git(&["commit", "-m", "initial commit"]);

        let (task_id, commit_hash) = {
            let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
            rt.update_app_setting("vcp_local_commit_enabled", "true")
                .expect("enable vcp");
            rt.set_slot_connected_for_test(SlotId::Codex, "codex-e2e-thread");
            rt.set_slot_connected_for_test(SlotId::Neon, "agy-neon-e2e-sess");
            rt.set_slot_connected_for_test(SlotId::Carbon, "agy-carbon-e2e-sess");

            // 1. Codex authors a CX1 `bridge-plan` proposal -> `Approve & Start` creates planned DAG (`Implement -> Verify -> TechReview`)
            let codex_reply = "Dưới đây là kế hoạch thực thi:\n```bridge-plan\n{\n  \"title\": \"Clamp Percentage Safely\",\n  \"objective\": \"Clamp percentage values into 0..=100 in src/calc.rs\",\n  \"target_paths\": [\"src/calc.rs\"],\n  \"complexity\": \"CX1\",\n  \"risk_level\": \"RK1\",\n  \"executor_slot\": \"neon\",\n  \"verifier_slot\": \"carbon\",\n  \"steps_summary\": [\n    \"Cập nhật hàm clamp_pct trong src/calc.rs giới hạn trong 0..=100.\",\n    \"Carbon kiểm chứng độc lập Blind-First tệp src/calc.rs trên đĩa.\",\n    \"Codex thẩm định kỹ thuật cuối cùng.\"\n  ]\n}\n```";
            let (clean_md, plan_opt) = extract_plan_from_markdown(codex_reply, &repo_str);
            assert!(!clean_md.contains("bridge-plan"));
            let proposal = plan_opt.expect("valid bridge-plan");
            assert_eq!(proposal.complexity, "CX1");
            assert_eq!(proposal.executor_effort, "low");

            let (task, ops, _) = rt
                .create_task_from_plan_proposal(&proposal, "E2EProject", &repo_str, true, false)
                .expect("approve & create planned task");

            // 2. Step 1: `ImplementChange` on Neon (`PAM01 Full`, effort `"low"`)
            let h_impl = rt
                .dispatch_orchestrated_operation_atomic(&ops[0].operation_id, false, false)
                .expect("dispatch implement");
            std::fs::write(
                tmp_repo.join("src").join("calc.rs"),
                "pub fn clamp_pct(v: i32) -> i32 { v.min(100) }\n",
            )
            .expect("write partial implementation during execution");
            assert!(h_impl.prompt_text.contains("PAM01"));
            let secret_executor_prose =
                "EXECUTOR_SELF_CLAIM_TOKEN_991: I definitely handled both <0 and >100!";
            rt.finalize_orchestrated_operation(
                &h_impl.operation_id,
                &h_impl.attempt_id,
                adapters::TurnEndKind::Completed,
                secret_executor_prose.into(),
                None,
                None,
                true,
                h_impl.budget_reservation_id.as_deref(),
            )
            .expect("finalize implement");

            // 3. Step 2: Blind-First `IndependentVerification` on Carbon (`PAM01 Full`, withholds Executor self-claim!) -> emits `VERDICT: FAIL` #1
            let h_ver1 = rt
                .dispatch_orchestrated_operation_atomic(&ops[1].operation_id, false, false)
                .expect("dispatch blind verify 1");
            assert!(
                !h_ver1.prompt_text.contains("EXECUTOR_SELF_CLAIM_TOKEN_991"),
                "Blind-First verification MUST withhold Executor self-assessment prose"
            );
            rt.finalize_orchestrated_operation(
                &h_ver1.operation_id,
                &h_ver1.attempt_id,
                adapters::TurnEndKind::Completed,
                "Thiếu chặn dưới 0 cho số âm.\nVERDICT: FAIL — negative values not clamped to 0".into(),
                None,
                None,
                true,
                h_ver1.budget_reservation_id.as_deref(),
            )
            .expect("finalize verify 1 fail");

            // 4. Revision #1 on Neon: `PAM02 Delta`, effort preserved at `"low"` (`1st` cause-driven revision)
            let mut r1_ops: Vec<orchestration::RuntimeOperation> = rt
                .snapshot()
                .orchestration
                .operations
                .into_iter()
                .filter(|o| o.task_id == task.task_id && o.state == OperationState::Queued)
                .collect();
            r1_ops.sort_by_key(|o| o.sequence_order);
            assert_eq!(r1_ops[0].kind, OperationKind::ReviseImplementation);
            assert_eq!(r1_ops[0].target_effort, "low");

            let h_rev1 = rt
                .dispatch_orchestrated_operation_atomic(&r1_ops[0].operation_id, false, false)
                .expect("dispatch revise 1");
            assert!(
                h_rev1.prompt_text.contains("PAM02"),
                "Same-session revision on Neon must use PAM02 Delta continuation"
            );
            rt.finalize_orchestrated_operation(
                &h_rev1.operation_id,
                &h_rev1.attempt_id,
                adapters::TurnEndKind::Completed,
                "Attempted negative clamp with off-by-one".into(),
                None,
                None,
                true,
                h_rev1.budget_reservation_id.as_deref(),
            )
            .expect("finalize revise 1");

            // Verification #2 fails again -> triggers Mandatory 2-Failure Reassessment Gate AND escalates next revision effort `"low" -> "medium"`!
            let h_ver2 = rt
                .dispatch_orchestrated_operation_atomic(&r1_ops[1].operation_id, false, false)
                .expect("dispatch verify 2");
            rt.finalize_orchestrated_operation(
                &h_ver2.operation_id,
                &h_ver2.attempt_id,
                adapters::TurnEndKind::Completed,
                "Biên âm vẫn lệch tại -1.\nVERDICT: REVISE — fix clamp(0, 100)".into(),
                None,
                None,
                true,
                h_ver2.budget_reservation_id.as_deref(),
            )
            .expect("finalize verify 2 fail");

            let mut r2_ops: Vec<orchestration::RuntimeOperation> = rt
                .snapshot()
                .orchestration
                .operations
                .into_iter()
                .filter(|o| o.task_id == task.task_id && o.state == OperationState::Queued)
                .collect();
            r2_ops.sort_by_key(|o| o.sequence_order);
            assert_eq!(r2_ops[0].kind, OperationKind::ReviseImplementation);
            assert_eq!(
                r2_ops[0].target_effort, "medium",
                "2nd consecutive revision failure must escalate effort 'low' -> 'medium'"
            );
            assert!(
                rt.dispatch_orchestrated_operation_atomic(&r2_ops[0].operation_id, false, false)
                    .is_err(),
                "2-failure Reassessment Gate must block dispatch until explicit reassessment"
            );

            // 5. Complete Mandatory Reassessment -> run escalated `ReviseImplementation` #2 (`PAM02 Delta`, `"medium"`) -> Blind-First `PASS` -> Codex `APPROVE`
            rt.reassess_orchestrated_task(&task.task_id, "Use standard i32::clamp(0, 100)")
                .expect("complete mandatory reassessment");
            std::fs::write(
                tmp_repo.join("src").join("calc.rs"),
                "pub fn clamp_pct(v: i32) -> i32 { v.clamp(0, 100) }\n",
            )
            .expect("write final clamped implementation");

            let h_rev2 = rt
                .dispatch_orchestrated_operation_atomic(&r2_ops[0].operation_id, false, false)
                .expect("dispatch revise 2");
            assert!(h_rev2.prompt_text.contains("PAM02"));
            rt.finalize_orchestrated_operation(
                &h_rev2.operation_id,
                &h_rev2.attempt_id,
                adapters::TurnEndKind::Completed,
                "Updated clamp_pct to v.clamp(0, 100).".into(),
                None,
                None,
                true,
                h_rev2.budget_reservation_id.as_deref(),
            )
            .expect("finalize revise 2");

            let h_ver3 = rt
                .dispatch_orchestrated_operation_atomic(&r2_ops[1].operation_id, false, false)
                .expect("dispatch blind verify 3");
            assert!(h_ver3.prompt_text.contains("PAM02"));
            rt.finalize_orchestrated_operation(
                &h_ver3.operation_id,
                &h_ver3.attempt_id,
                adapters::TurnEndKind::Completed,
                "Đã kiểm chứng trực tiếp src/calc.rs trên đĩa: đạt 0..=100.\nVERDICT: PASS".into(),
                None,
                None,
                true,
                h_ver3.budget_reservation_id.as_deref(),
            )
            .expect("finalize verify 3 pass");

            let h_rev_codex = rt
                .dispatch_orchestrated_operation_atomic(&r2_ops[2].operation_id, false, false)
                .expect("dispatch codex technical review");
            assert!(
                h_rev_codex.prompt_text.contains("VERDICT: PASS"),
                "Codex TechnicalReview must receive independent verification report"
            );
            rt.finalize_orchestrated_operation(
                &h_rev_codex.operation_id,
                &h_rev_codex.attempt_id,
                adapters::TurnEndKind::Completed,
                "Thẩm định kỹ thuật hoàn tất, giải pháp gọn và đúng phạm vi.\nVERDICT: APPROVE".into(),
                None,
                None,
                true,
                h_rev_codex.budget_reservation_id.as_deref(),
            )
            .expect("finalize codex approve");

            // 6. Product Authority User Acceptance -> SHA-256-bound VCP Local Commit -> Manual Pause before cold restart
            rt.accept_task_as_user(&task.task_id)
                .expect("user acceptance -> Completed");
            std::fs::write(tmp_repo.join("UNTRACKED_SCRATCH.tmp"), "must not be staged\n")
                .expect("write untracked file outside target_paths");
            let hash = rt
                .preserve_verified_code_vcp_commit(&task.task_id)
                .expect("SHA-256 verified VCP local commit");
            assert_eq!(
                run_git(&["show", "--pretty=", "--name-only", "HEAD"]).trim(),
                "src/calc.rs"
            );

            rt.pause_orchestration().expect("activate manual pause");
            assert!(rt.snapshot().orchestration.control.manual_pause_active);

            rt.shutdown_all();
            (task.task_id, hash)
        };

        // 7. Cold SQLite v9 restart: verify manual `Paused` durability, `artifacts_registry` lineage (`Superseded` + `VCP Verified`), and budgets!
        {
            let store2 = StateStore::open_at(p.clone()).expect("cold reopen v10");
            assert_eq!(store2.schema_version().unwrap(), storage::CURRENT_SCHEMA_VERSION);
            let rt2 = RuntimeManager::new(store2, Arc::new(|_| {})).expect("rt2");
            let snap2 = rt2.snapshot();

            assert!(
                snap2.orchestration.control.manual_pause_active
                    && snap2.orchestration.control.control_state
                        == OrchestrationControlState::Paused,
                "Manual Paused control state must survive cold restart"
            );
            let t2 = snap2
                .orchestration
                .tasks
                .iter()
                .find(|t| t.task_id == task_id)
                .expect("rehydrated task");
            assert_eq!(t2.state, TaskState::Completed);
            assert!(t2.technical_accepted && t2.user_accepted);

            let impl_arts: Vec<_> = snap2
                .artifacts_registry
                .iter()
                .filter(|a| a.task_id == task_id && a.artifact_type == "implementation")
                .collect();
            assert_eq!(
                impl_arts.len(),
                3,
                "Initial + 2 revisions = 3 durable implementation candidate records"
            );
            assert_eq!(
                impl_arts
                    .iter()
                    .filter(|a| a.validity_status == "Superseded")
                    .count(),
                2,
                "Earlier 2 implementation candidates must be marked Superseded"
            );
            assert!(
                snap2.artifacts_registry.iter().any(|a| {
                    a.task_id == task_id
                        && a.artifact_type == "vcp_commit"
                        && a.validity_status == "VCP Verified"
                        && a.location_ref.contains(&commit_hash)
                }),
                "VCP commit record must rehydrate from SQLite v9 artifacts_registry"
            );

            assert_eq!(
                snap2
                    .budgets
                    .iter()
                    .find(|b| b.key == "implementation_revision")
                    .unwrap()
                    .used,
                2
            );
            assert_eq!(
                snap2
                    .budgets
                    .iter()
                    .find(|b| b.key == "reassessment")
                    .unwrap()
                    .used,
                1
            );

            rt2.shutdown_all();
        }

        let _ = std::fs::remove_dir_all(&tmp_repo);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn stage3_1_essential_invariants_complexity_role_global_lock_zero_change_gate_and_project_isolation() {
        use orchestration::plan::resolve_executor_role;

        // =====================================================================
        // 1. Fix 1: Complexity- & Risk-Driven Executor Role + Connected-Aware Slot Routing
        // =====================================================================
        assert_eq!(resolve_executor_role("CX1", "RK1", 0), AgentRole::JuniorExecutor);
        assert_eq!(resolve_executor_role("CX2", "RK2", 1), AgentRole::JuniorExecutor);
        assert_eq!(resolve_executor_role("CX3", "RK2", 0), AgentRole::SeniorExecutor);
        assert_eq!(resolve_executor_role("CX4", "RK1", 0), AgentRole::SeniorExecutor);
        assert_eq!(resolve_executor_role("CX1", "RK3", 0), AgentRole::SeniorExecutor);
        assert_eq!(resolve_executor_role("CX1", "RK1", 2), AgentRole::SeniorExecutor);
        assert!(
            AgentRole::selectable_roles_for_slot(SlotId::Neon).contains(&AgentRole::JuniorExecutor),
            "Slot 3 Neon must support JuniorExecutor alongside SeniorExecutor (RT-R18)"
        );

        let (store, p) = temp_store("stage3_1_invariants");
        let tmp_ws_a = std::env::temp_dir().join(format!("bridge_v2_s31_wsa_{}", Uuid::new_v4()));
        let tmp_ws_b = std::env::temp_dir().join(format!("bridge_v2_s31_wsb_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws_a.join("vi-du")).expect("mkdir wsa");
        std::fs::create_dir_all(tmp_ws_a.join("src")).expect("mkdir wsa src");
        std::fs::create_dir_all(tmp_ws_b.join("src")).expect("mkdir wsb src");
        let wsa_str = tmp_ws_a.to_string_lossy().to_string();
        let wsb_str = tmp_ws_b.to_string_lossy().to_string();

        // Unspecified `executor_slot`: `CX1 -> Hydrogen`, `CX2/CX3 -> Neon`!
        let (_, cx1_unspec) = extract_plan_from_markdown(
            "```bridge-plan\n{\"title\":\"CX1 Default Slot\",\"objective\":\"Create sample shopping list\",\"target_paths\":[\"vi-du/danh-sach-di-cho.md\"],\"complexity\":\"CX1\",\"risk_level\":\"RK1\"}\n```",
            &wsa_str,
        );
        let cx1_prop = cx1_unspec.expect("cx1 plan");
        assert_eq!(
            cx1_prop.executor_slot,
            SlotId::Hydrogen,
            "Unspecified executor_slot on CX1 must default to Hydrogen"
        );
        assert_eq!(cx1_prop.executor_effort, "low");

        let (_, cx3_unspec) = extract_plan_from_markdown(
            "```bridge-plan\n{\"title\":\"CX3 Default Slot\",\"objective\":\"Refactor engine\",\"target_paths\":[\"src/engine.rs\"],\"complexity\":\"CX3\",\"risk_level\":\"RK3\"}\n```",
            &wsa_str,
        );
        assert_eq!(
            cx3_unspec.expect("cx3 plan").executor_slot,
            SlotId::Neon,
            "Unspecified executor_slot on CX3 must default to Neon"
        );

        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        let proj_a = rt
            .register_project("ProjAlpha", &wsa_str, true)
            .expect("register ProjAlpha");
        let proj_b = rt
            .register_project("ProjBeta", &wsb_str, false)
            .expect("register ProjBeta");

        // Connect ONLY Codex, Neon, and Carbon (leaving Hydrogen Disconnected!).
        // Approving `cx1_prop` (`planned executor = Hydrogen`) must seamlessly adapt to Connected `Neon`
        // while keeping `Role: Junior Executor` and `Effort: low`!
        rt.set_slot_connected_for_test(SlotId::Codex, "codex-s31-a");
        rt.set_slot_connected_for_test(SlotId::Neon, "agy-neon-s31-a");
        rt.set_slot_connected_for_test(SlotId::Carbon, "agy-carbon-s31-a");
        rt.toggle_favorite(
            ProviderKind::Codex,
            "codex-s31-a",
            "Alpha Supervisor",
            &wsa_str,
            "2026-12-13T07:00:00Z",
        )
        .expect("pin favorite");

        let (adapted_task, adapted_ops, _) = rt
            .create_task_from_plan_proposal(&cx1_prop, &proj_a.name, &wsa_str, true, false)
            .expect("approve cx1 plan with disconnected Hydrogen -> connected Neon");
        assert_eq!(
            adapted_task.executor_slot,
            SlotId::Neon,
            "Disconnected Hydrogen must adapt to Connected Neon on Approve & Start"
        );
        assert_eq!(adapted_ops[0].slot_id, SlotId::Neon);
        assert_eq!(
            adapted_ops[0].role,
            AgentRole::JuniorExecutor,
            "CX1/RK1 on Neon MUST use JuniorExecutor (never rigidly locked to SeniorExecutor)"
        );
        assert_eq!(adapted_ops[0].target_effort, "low");

        // Dispatch `adapted_ops[0]` and verify `[Bridge Governance ... | Slot: Neon | Role: Junior Executor]` in PAM01 prompt!
        let h_cx1 = rt
            .dispatch_orchestrated_operation_atomic(&adapted_ops[0].operation_id, false, false)
            .expect("dispatch cx1 on Neon");
        assert!(
            h_cx1
                .prompt_text
                .contains("| Slot: Neon | Role: Junior Executor]"),
            "Governance prompt header must reflect Junior Executor on CX1, got:\n{}",
            h_cx1.prompt_text
        );
        assert!(h_cx1.prompt_text.contains("Role: Junior Executor"));

        // =====================================================================
        // 3A. Fix 3 (Part A): Global Sequential Execution Lock blocks Direct Chat while Orchestration is Running!
        // =====================================================================
        let chat_while_orch_err = rt
            .send_message(SlotId::Codex, "Can I chat concurrently?".into(), &wsa_str)
            .expect_err("Direct chat on Codex must be blocked while Neon orchestrated op is in-flight");
        assert!(
            chat_while_orch_err.contains("RT-R31"),
            "Expected RT-R31 global lock message, got: {}",
            chat_while_orch_err
        );

        // =====================================================================
        // 5A. Fix 5 (Part A): Project switch MUST be rejected while an operation is actively running (`PSI03`)!
        // =====================================================================
        let switch_while_running_err = rt
            .select_registered_project(&proj_b.project_id)
            .expect_err("Project switch must be blocked while an operation is running");
        assert!(
            switch_while_running_err.contains("PSI03"),
            "Expected PSI03 error, got: {}",
            switch_while_running_err
        );

        // =====================================================================
        // 4. Fix 4: Zero-Change `ImplementChange` Gate (`UNI-R044`, `VAR06`)
        //    Finishing `ImplementChange` with `0` modified target files transitions to `Blocked`
        //    (NOT `Completed`!), halting auto-progression before Carbon verification, and remains re-dispatchable!
        // =====================================================================
        let zero_change_state = rt
            .finalize_orchestrated_operation_with_zero_change_gate(
                &h_cx1.operation_id,
                &h_cx1.attempt_id,
                adapters::TurnEndKind::Completed,
                "I thought about writing the shopping list.".into(),
                None,
                None,
                true,
                h_cx1.budget_reservation_id.as_deref(),
            )
            .expect("finalize zero-change implement");
        assert_eq!(
            zero_change_state,
            OperationState::Blocked,
            "Zero-change ImplementChange must transition to Blocked (halting before Carbon verification)"
        );
        let snap_blocked = rt.snapshot();
        let blocked_task = snap_blocked
            .orchestration
            .tasks
            .iter()
            .find(|t| t.task_id == adapted_task.task_id)
            .unwrap();
        assert_eq!(blocked_task.state, TaskState::Blocked);
        assert!(blocked_task.blocker_reason.contains("danh-sach-di-cho.md"));

        // Carbon verification (`adapted_ops[1]`) MUST be blocked by HG-01 because `ImplementChange` is `Blocked` (not `Completed`)!
        assert!(
            rt.dispatch_orchestrated_operation_atomic(&adapted_ops[1].operation_id, false, false)
                .is_err(),
            "Carbon verification must not run when ImplementChange made 0 target modifications"
        );

        // Re-dispatching the SAME `ImplementChange` (`Run Step`) succeeds, and once the target file IS written, it reaches `Completed`!
        let h_cx1_retry = rt
            .dispatch_orchestrated_operation_atomic(&adapted_ops[0].operation_id, false, false)
            .expect("Blocked zero-change ImplementChange must remain re-dispatchable on Run Step");
        std::fs::write(
            tmp_ws_a.join("vi-du").join("danh-sach-di-cho.md"),
            "- Rau cải\n- Thịt bò\n",
        )
        .expect("write target file on retry");
        let retry_state = rt
            .finalize_orchestrated_operation_with_zero_change_gate(
                &h_cx1_retry.operation_id,
                &h_cx1_retry.attempt_id,
                adapters::TurnEndKind::Completed,
                "Đã tạo danh sách đi chợ.".into(),
                None,
                None,
                true,
                h_cx1_retry.budget_reservation_id.as_deref(),
            )
            .expect("finalize after real target modification");
        assert_eq!(retry_state, OperationState::Completed);

        // =====================================================================
        // 3B. Fix 3 (Part B): Symmetrical Global Lock — active Direct Chat (`Sending` on Codex)
        //     blocks orchestrated step dispatch (`HG-03`) on Carbon!
        // =====================================================================
        rt.set_slot_operation_state_for_test(SlotId::Codex, SlotOperationState::Sending);
        let hg_while_chat = rt.evaluate_handover_for_operation(&adapted_ops[1].operation_id, false);
        assert!(!hg_while_chat.all_passed);
        let hg03 = hg_while_chat
            .gates
            .iter()
            .find(|g| g.gate_id == "HG-03")
            .expect("HG-03");
        assert!(!hg03.passed);
        assert!(hg03.detail.contains("RT-R31"));
        assert!(
            rt.dispatch_orchestrated_operation_atomic(&adapted_ops[1].operation_id, false, false)
                .is_err(),
            "Orchestrated dispatch must be blocked while a Direct Chat turn is active on Codex"
        );
        rt.set_slot_operation_state_for_test(SlotId::Codex, SlotOperationState::Idle);

        // =====================================================================
        // 2. Fix 2: Multi-task chain (`T01` `CX1` `JuniorExecutor` + `T02` `CX3` `SeniorExecutor` on `Neon`)
        //    preserves BOTH preauthorized Task-scoped `WriteWorkspaceSource` approvals without revoking either!
        // =====================================================================
        let multi_md = "```bridge-plan\n{\n  \"title\": \"Mixed Role Multi-Task Chain\",\n  \"tasks\": [\n    {\"id\":\"T01\",\"title\":\"CX1 Prep\",\"objective\":\"Prep\",\"target_paths\":[\"vi-du/danh-sach-di-cho.md\"],\"complexity\":\"CX1\",\"risk_level\":\"RK1\",\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\"},\n    {\"id\":\"T02\",\"title\":\"CX3 Core\",\"objective\":\"Core\",\"target_paths\":[\"src/core.rs\"],\"depends_on\":[\"T01\"],\"complexity\":\"CX3\",\"risk_level\":\"RK3\",\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\"}\n  ]\n}\n```";
        let (_, multi_plan_opt) = extract_plan_from_markdown(multi_md, &wsa_str);
        let (t01, t01_ops, _) = rt
            .create_task_from_plan_proposal(&multi_plan_opt.unwrap(), &proj_a.name, &wsa_str, true, false)
            .expect("approve mixed-role multi-task chain");
        let snap_multi = rt.snapshot();
        let t02 = snap_multi
            .orchestration
            .tasks
            .iter()
            .find(|t| t.depends_on.contains(&t01.task_id))
            .expect("T02 created");
        let t02_impl = snap_multi
            .orchestration
            .operations
            .iter()
            .find(|o| o.task_id == t02.task_id && o.kind == OperationKind::ImplementChange)
            .expect("T02 impl op");
        assert_eq!(t01_ops[0].role, AgentRole::JuniorExecutor);
        assert_eq!(t02_impl.role, AgentRole::SeniorExecutor);

        for tid in [&t01.task_id, &t02.task_id] {
            assert!(
                snap_multi.governance.approvals.iter().any(|ap| {
                    ap.is_active_grant()
                        && ap.action_kind == "write_workspace_source"
                        && ap.target_slot_id == "neon"
                        && &ap.task_id == tid
                }),
                "Active Task-scoped write approval must remain intact (never revoked) for {}",
                tid
            );
        }
        // T01 (`JuniorExecutor`) dispatches cleanly and its prompt header shows `Role: Junior Executor`
        // even when `Neon` slot's static `assigned_role` is `SeniorExecutor`!
        let h_t01 = rt
            .dispatch_orchestrated_operation_atomic(&t01_ops[0].operation_id, false, false)
            .expect("dispatch T01 JuniorExecutor");
        assert!(h_t01.prompt_text.contains("| Slot: Neon | Role: Junior Executor]"));
        rt.finalize_orchestrated_operation(
            &h_t01.operation_id,
            &h_t01.attempt_id,
            adapters::TurnEndKind::Completed,
            "T01 done".into(),
            None,
            None,
            true,
            h_t01.budget_reservation_id.as_deref(),
        )
        .expect("finalize T01");

        // =====================================================================
        // 5B. Fix 5 (Part B): Project Switch Context Isolation (`PSI01–14`)
        //     Switching from `ProjAlpha` (`wsa`) -> `ProjBeta` (`wsb`) while `Idle` disconnects
        //     live slot handles from `wsa`'s `cwd`, preserves `selected_session_id`, `favorites`,
        //     and `5/5/3/3/2` budgets, and scopes `control.active_task_id` away from `ProjAlpha`!
        // =====================================================================
        let budgets_before_switch = rt.snapshot().budgets;
        rt.select_registered_project(&proj_b.project_id)
            .expect("switch to ProjBeta while Idle");
        let snap_beta = rt.snapshot();
        assert_eq!(
            snap_beta.slot(SlotId::Neon).connection_state,
            SlotConnectionState::Disconnected,
            "Switching workspace directory must disconnect live slot processes spawned in old project cwd"
        );
        assert!(snap_beta.slot(SlotId::Neon).active_session_id.is_empty());
        assert_eq!(
            snap_beta.slot(SlotId::Neon).selected_session_id,
            "agy-neon-s31-a",
            "Saved session binding must be preserved across project switch"
        );
        assert_eq!(snap_beta.favorites.len(), 1);
        assert_eq!(snap_beta.budgets, budgets_before_switch);
        assert!(
            snap_beta.orchestration.control.active_task_id.is_empty(),
            "ProjBeta has 0 tasks, so active_task_id must not point to ProjAlpha's tasks"
        );

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws_a);
        let _ = std::fs::remove_dir_all(&tmp_ws_b);
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn stage3_2_agy_and_codex_quota_parsing_5h_and_weekly_remaining_percent() {
        let agy_json = serde_json::json!({
            "conversation_id": "",
            "status": "SUCCESS",
            "command": {
                "name": "usage",
                "data": {
                    "groups": [{
                        "name": "Gemini Models",
                        "buckets": [
                            {
                                "id": "gemini-weekly",
                                "name": "Weekly Limit Remaining",
                                "window": "weekly",
                                "remaining_fraction": 0.9278966,
                                "reset_time": "2026-12-19T22:04:13Z"
                            },
                            {
                                "id": "gemini-5h",
                                "name": "Five Hour Limit Remaining",
                                "window": "5h",
                                "remaining_fraction": 0.9022461,
                                "reset_time": "2026-12-13T09:59:28Z"
                            }
                        ]
                    }]
                }
            }
        });
        let agy_snap = QuotaSnapshot::from_agy_usage_json(&agy_json).expect("parse agy usage json");
        assert!(!agy_snap.is_quota_exhausted());
        let p5 = agy_snap.primary.as_ref().expect("5h bucket");
        let wk = agy_snap.secondary.as_ref().expect("weekly bucket");
        assert_eq!(p5.remaining_percent, 90);
        assert_eq!(p5.used_percent, 10);
        assert!(p5.resets_at_unix.unwrap_or(0) > 0);
        assert_eq!(wk.remaining_percent, 93);
        assert_eq!(wk.used_percent, 7);
        assert!(wk.resets_at_unix.unwrap_or(0) > 0);

        // Codex rateLimits even when primary/secondary durations are swapped in JSON
        let codex_swapped = serde_json::json!({
            "ordinaryUsageAllowed": true,
            "rateLimits": {
                "planType": "pro",
                "primary": { "usedPercent": 15, "windowDurationMins": 10080, "resetsAt": 2000500000 },
                "secondary": { "usedPercent": 3, "windowDurationMins": 300, "resetsAt": 2000000000 }
            }
        });
        let codex_snap = QuotaSnapshot::from_rpc_value(&codex_swapped);
        let c5 = codex_snap.primary.as_ref().expect("codex 5h mapped to primary");
        let cw = codex_snap.secondary.as_ref().expect("codex weekly mapped to secondary");
        assert_eq!(c5.window_duration_mins, Some(300));
        assert_eq!(c5.used_percent, 3);
        assert_eq!(c5.remaining_percent, 97);
        assert_eq!(cw.window_duration_mins, Some(10080));
        assert_eq!(cw.used_percent, 15);
        assert_eq!(cw.remaining_percent, 85);
    }

    #[test]
    fn stage3_2_svg_dual_arc_quota_gauge_geometry_0_50_97_100() {
        assert_eq!(quota_top_arc_svg(0), "");
        assert_eq!(quota_bottom_arc_svg(0), "");

        let top_100 = quota_top_arc_svg(100);
        let bot_100 = quota_bottom_arc_svg(100);
        assert_eq!(top_100, "M 6.01 7.32 A 7.6 7.6 0 0 1 17.99 7.32");
        assert_eq!(bot_100, "M 4.77 14.35 A 7.6 7.6 0 0 0 19.23 14.35");

        let top_50 = quota_top_arc_svg(50);
        let bot_50 = quota_bottom_arc_svg(50);
        // At 50%, top arc (`218° + 52° = 270°`) ends straight up at `(12.00, 4.40)`,
        // and bottom arc (`162° - 72° = 90°`) ends straight down at `(12.00, 19.60)`!
        assert_eq!(top_50, "M 6.01 7.32 A 7.6 7.6 0 0 1 12.00 4.40");
        assert_eq!(bot_50, "M 4.77 14.35 A 7.6 7.6 0 0 0 12.00 19.60");

        let top_97 = quota_top_arc_svg(97);
        let bot_97 = quota_bottom_arc_svg(97);
        assert!(top_97.starts_with("M 6.01 7.32 A 7.6 7.6 0 0 1 "));
        assert!(bot_97.starts_with("M 4.77 14.35 A 7.6 7.6 0 0 0 "));
        assert_ne!(top_97, top_100);
        assert_ne!(bot_97, bot_100);
    }

    #[test]
    fn stage3_2_multi_plan_bridge_docs_gitignore_and_settings_roundtrip() {
        use runtime::bridge_docs::{
            count_exported_plan_folders, ensure_bridge_folder_in_gitignore,
            inspect_gitignore_bridge_status, GitignoreBridgeStatus,
        };

        // 1. Strict folder sanitization against path traversal / absolute / `.git`
        assert_eq!(sanitize_bridge_docs_folder("  .bridge/ "), ".bridge");
        assert_eq!(sanitize_bridge_docs_folder("notes/bridge-plans"), "notes/bridge-plans");
        assert_eq!(sanitize_bridge_docs_folder(""), ".bridge");
        assert_eq!(sanitize_bridge_docs_folder(".."), ".bridge");
        assert_eq!(sanitize_bridge_docs_folder("../escape"), ".bridge");
        assert_eq!(sanitize_bridge_docs_folder("sub/../escape"), ".bridge");
        assert_eq!(sanitize_bridge_docs_folder(r"C:\Windows\System32"), ".bridge");
        assert_eq!(sanitize_bridge_docs_folder(".git/hooks"), ".bridge");

        // 2. Durable AppSettingsRecord round-trip for the 4 new Stage 3.2 keys
        let (store, db_path) = temp_store("stage32_bridge_docs");
        let mut cfg = store.load_app_settings().expect("load defaults");
        assert!(cfg.sound_notifications_enabled);
        assert!(cfg.bridge_docs_enabled);
        assert_eq!(cfg.bridge_docs_folder, ".bridge");
        assert!(cfg.bridge_docs_auto_gitignore);

        cfg.sound_notifications_enabled = false;
        cfg.bridge_docs_enabled = true;
        cfg.bridge_docs_folder = ".bridge-custom".into();
        cfg.bridge_docs_auto_gitignore = true;
        store.save_app_settings(&cfg).expect("save stage 3.2 settings");
        let reloaded = store.load_app_settings().expect("reload stage 3.2 settings");
        assert!(!reloaded.sound_notifications_enabled);
        assert!(reloaded.bridge_docs_enabled);
        assert_eq!(reloaded.bridge_docs_folder, ".bridge-custom");
        assert!(reloaded.bridge_docs_auto_gitignore);

        // 3. `.gitignore` idempotency + multi-plan separate subdirectories + master `INDEX.md`
        let tmp_ws = std::env::temp_dir().join(format!("bridge_v2_s32_ws_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join(".git")).unwrap();
        std::fs::create_dir_all(tmp_ws.join("src")).unwrap();
        std::fs::write(tmp_ws.join("src").join("a.rs"), "pub fn a() {}\n").unwrap();
        std::fs::write(tmp_ws.join("src").join("b.rs"), "pub fn b() {}\n").unwrap();
        std::fs::write(tmp_ws.join(".gitignore"), "target/\n").unwrap();
        let ws_str = tmp_ws.to_string_lossy().to_string();

        assert_eq!(
            inspect_gitignore_bridge_status(&ws_str, ".bridge-custom"),
            GitignoreBridgeStatus::NotIgnored
        );
        assert!(ensure_bridge_folder_in_gitignore(&ws_str, ".bridge-custom").unwrap());
        assert_eq!(
            inspect_gitignore_bridge_status(&ws_str, ".bridge-custom"),
            GitignoreBridgeStatus::Ignored
        );
        // Second call must be a strict no-op (never duplicates `.bridge-custom/`)
        assert!(!ensure_bridge_folder_in_gitignore(&ws_str, ".bridge-custom").unwrap());
        let gi_text = std::fs::read_to_string(tmp_ws.join(".gitignore")).unwrap();
        assert_eq!(gi_text.matches(".bridge-custom/").count(), 1);

        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt init");
        let proj = rt
            .register_project("Stage32Proj", &ws_str, true)
            .expect("register Stage32Proj");

        let plan1_md = "```bridge-plan\n{\"title\":\"Kế hoạch Số Một\",\"objective\":\"Sửa tệp a.rs\",\"target_paths\":[\"src/a.rs\"],\"complexity\":\"CX1\",\"risk_level\":\"RK1\"}\n```";
        let plan2_md = "```bridge-plan\n{\"title\":\"Kế hoạch Số Hai\",\"objective\":\"Sửa tệp b.rs\",\"target_paths\":[\"src/b.rs\"],\"complexity\":\"CX2\",\"risk_level\":\"RK2\"}\n```";
        let (_, p1) = extract_plan_from_markdown(plan1_md, &ws_str);
        let (_, p2) = extract_plan_from_markdown(plan2_md, &ws_str);

        let (t1, t1_ops, _) = rt
            .create_task_from_plan_proposal(&p1.unwrap(), &proj.name, &ws_str, true, false)
            .expect("create plan 1");
        let (t2, _t2_ops, _) = rt
            .create_task_from_plan_proposal(&p2.unwrap(), &proj.name, &ws_str, false, false)
            .expect("create plan 2");

        // Both plans must exist simultaneously in distinct folders and both appear in `INDEX.md`!
        assert_eq!(count_exported_plan_folders(&ws_str, ".bridge-custom"), 2);
        let index_md =
            std::fs::read_to_string(tmp_ws.join(".bridge-custom").join("INDEX.md")).expect("INDEX.md");
        assert!(index_md.contains(&t1.task_id));
        assert!(index_md.contains(&t2.task_id));
        assert!(index_md.contains("Kế hoạch Số Một"));
        assert!(index_md.contains("Kế hoạch Số Hai"));

        // Completing T1's Implement step writes `02-thuc-thi.md` and binds `ArtifactRegistryRecord.location_ref`
        rt.set_slot_connected_for_test(t1.executor_slot, "agy-s32-exec");
        let h1 = rt
            .dispatch_orchestrated_operation_atomic(&t1_ops[0].operation_id, false, false)
            .expect("dispatch T1 impl");
        std::fs::write(tmp_ws.join("src").join("a.rs"), "pub fn a() { let _x = 1; }\n").unwrap();
        rt.finalize_orchestrated_operation(
            &h1.operation_id,
            &h1.attempt_id,
            adapters::TurnEndKind::Completed,
            "Đã cập nhật src/a.rs thành công.".into(),
            None,
            None,
            true,
            h1.budget_reservation_id.as_deref(),
        )
        .expect("finalize T1 impl");

        let snap_after = rt.snapshot();
        let plan_art = snap_after
            .artifacts_registry
            .iter()
            .find(|a| a.task_id == t1.task_id && a.artifact_type == "plan")
            .expect("plan artifact");
        let impl_art = snap_after
            .artifacts_registry
            .iter()
            .find(|a| a.task_id == t1.task_id && a.artifact_type == "implementation")
            .expect("impl artifact");
        assert!(plan_art.location_ref.ends_with("01-ke-hoach.md"));
        assert!(std::path::Path::new(&plan_art.location_ref).exists());
        assert!(impl_art.location_ref.ends_with("02-thuc-thi.md"));
        assert!(std::path::Path::new(&impl_art.location_ref).exists());
        assert!(
            !tmp_ws.join("docs").exists(),
            "Official workspace docs/ directory must never be polluted by Bridge multi-plan export"
        );

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(db_path);
    }

    #[test]
    fn stage3_2_notification_tracker_startup_seed_direct_chat_and_workflow_milestones() {
        let (store, db_path) = temp_store("stage32_notif");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt init");
        let mut tracker = NotificationTracker::default();

        // 1. Initial startup seed fires ZERO notifications
        let mut snap = rt.snapshot();
        tracker.seed_from_snapshot(&snap);
        assert!(tracker.observe(&snap).is_empty());

        // 2. Direct Manual Chat turn (`Sending -> Idle` without active orchestration) fires 1 notification,
        //    and ordinary subsequent UI re-projections fire 0 duplicate notifications!
        snap.slot_mut(SlotId::Codex).operation_state = SlotOperationState::Sending;
        assert!(tracker.observe(&snap).is_empty());

        snap.slot_mut(SlotId::Codex).operation_state = SlotOperationState::Idle;
        let evs_direct = tracker.observe(&snap);
        assert_eq!(evs_direct.len(), 1);
        assert_eq!(evs_direct[0].target_page, 0);
        assert_eq!(evs_direct[0].target_slot, 0);
        assert!(
            tracker.observe(&snap).is_empty(),
            "Repeated UI projections without a new turn transition must fire 0 notifications"
        );

        // 3. Orchestrated turn on a slot does NOT double-fire as Direct Chat; workflow milestones fire cleanly
        let tmp_ws = std::env::temp_dir().join(format!("bridge_v2_s32_nws_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join("src")).unwrap();
        std::fs::write(tmp_ws.join("src").join("lib.rs"), "pub fn x() {}\n").unwrap();
        let ws_str = tmp_ws.to_string_lossy().to_string();
        let (task, _ops) = rt
            .create_orchestrated_task(
                "Milestone Task".into(),
                "Verify milestone notifications".into(),
                "NotifProj".into(),
                ws_str,
                vec!["src/lib.rs".into()],
                vec![],
                SlotId::Neon,
                SlotId::Carbon,
                false,
            )
            .expect("create task");

        let mut snap_wf = rt.snapshot();
        // Task creation in `Ready` must NOT spam toast
        assert!(tracker.observe(&snap_wf).is_empty());

        // Simulate orchestrated turn active on Neon (`active_execution_owner_slot = Some(Neon)`)
        snap_wf.orchestration.control.execution_mode = ExecutionMode::SelectedTaskExecution;
        snap_wf.orchestration.control.active_execution_owner_slot = Some(SlotId::Neon);
        snap_wf.orchestration.control.active_execution_op_id = Some("OP-TEST".into());
        snap_wf.slot_mut(SlotId::Neon).operation_state = SlotOperationState::Sending;
        assert!(tracker.observe(&snap_wf).is_empty());

        // Orchestrated turn ends (`Sending -> Idle`) without milestone yet -> 0 Direct Chat false positives!
        snap_wf.orchestration.control.active_execution_owner_slot = None;
        snap_wf.orchestration.control.active_execution_op_id = None;
        snap_wf.slot_mut(SlotId::Neon).operation_state = SlotOperationState::Idle;
        assert!(tracker.observe(&snap_wf).is_empty());

        // Workflow reaches `Accepted` -> 1 notification targeting Workflows page (`1`)
        snap_wf.orchestration.tasks[0].state = TaskState::Accepted;
        let ev_acc = tracker.observe(&snap_wf);
        assert_eq!(ev_acc.len(), 1);
        assert_eq!(ev_acc[0].target_page, 1);
        assert_eq!(ev_acc[0].tone, "blue");
        assert!(ev_acc[0].title.contains(&task.task_id));

        // Workflow reaches `Completed` -> 1 green notification
        snap_wf.orchestration.tasks[0].state = TaskState::Completed;
        let ev_done = tracker.observe(&snap_wf);
        assert_eq!(ev_done.len(), 1);
        assert_eq!(ev_done[0].target_page, 1);
        assert_eq!(ev_done[0].tone, "green");

        // Workflow hits `Blocked` -> 1 amber attention notification
        snap_wf.orchestration.tasks[0].state = TaskState::Blocked;
        let ev_blk = tracker.observe(&snap_wf);
        assert_eq!(ev_blk.len(), 1);
        assert_eq!(ev_blk[0].target_page, 1);
        assert_eq!(ev_blk[0].tone, "amber");

        // Test chime counter under `#[cfg(test)]` (zero OS sound emitted during cargo test)
        let before = TEST_CHIME_COUNTER.load(Ordering::SeqCst);
        play_notification_chime("green");
        assert_eq!(TEST_CHIME_COUNTER.load(Ordering::SeqCst), before + 1);

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(db_path);
    }

    #[test]
    fn stage3_3_agy_effort_capability_clamping_and_nonfatal_fallback() {
        use adapters::agy::{
            build_agy_effort_fallback_candidates, AgyConnection, NativeTurnPermissionPolicy,
        };
        use adapters::TurnEndKind;

        // 1. Unit assertions for deterministic capability clamping (`high -> medium -> low`)
        assert_eq!(
            build_agy_effort_fallback_candidates("high", &["low".into(), "medium".into()]),
            vec!["medium".to_string(), "low".to_string()],
            "Requesting 'high' when available_efforts == ['low', 'medium'] must clamp to ['medium', 'low']"
        );
        assert_eq!(
            build_agy_effort_fallback_candidates("high", &["medium".into()]),
            vec!["medium".to_string()],
            "Requesting 'high' when only 'medium' is offered must clamp directly to ['medium']"
        );
        assert!(
            build_agy_effort_fallback_candidates("high", &["fixed".into()]).is_empty(),
            "Fixed-thinking model offering no matching level must return empty list so session keeps native level"
        );

        // 2. End-to-end mock ACP server test:
        //    Case A (`available_efforts` empty, model `"Orchestrator (Neon)"` rejects `"high"` with `-32602`
        //    and accepts `"medium"`) -> `send_message` falls back `"high" -> "medium"`, records warning, and completes `session/prompt`!
        //    Case B (fixed-thinking model rejects `"high"`, `"medium"`, AND `"low"` with `-32602` while staying alive)
        //    -> `send_message` records non-fatal `config_warning` and STILL completes `session/prompt`!
        let tmp_dir = std::env::temp_dir().join(format!("bridge_v2_s33_acp_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp_dir).expect("mkdir mock acp dir");
        let mock_ps1 = tmp_dir.join("mock_agy_acp.ps1");
        let ps_script = r#"param([string]$Mode)
$ErrorActionPreference = 'Stop'
[Console]::InputEncoding = [System.Text.Encoding]::UTF8
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8

while ($true) {
    $line = [Console]::In.ReadLine()
    if ($null -eq $line) { break }
    if ([string]::IsNullOrWhiteSpace($line)) { continue }
    $msg = $line | ConvertFrom-Json
    $id = $msg.id
    $method = $msg.method
    if ($method -eq 'initialize') {
        $resp = @{ jsonrpc = '2.0'; id = $id; result = @{ protocolVersion = 1 } } | ConvertTo-Json -Compress
        [Console]::Out.WriteLine($resp)
        [Console]::Out.Flush()
    }
    elseif ($method -eq 'session/new') {
        $resp = @{
            jsonrpc = '2.0'
            id = $id
            result = @{
                sessionId = 'mock-neon-sess-1'
                models = @{ currentModelId = 'gemini-pro-orchestrator-neon' }
            }
        } | ConvertTo-Json -Compress -Depth 6
        [Console]::Out.WriteLine($resp)
        [Console]::Out.Flush()
    }
    elseif ($method -eq 'session/set_config_option') {
        $val = $msg.params.value
        if ($Mode -eq 'medium_only' -and $val -eq 'medium') {
            $resp = @{
                jsonrpc = '2.0'
                id = $id
                result = @{
                    configOptions = @(
                        @{ id = 'model'; currentValue = 'gemini-pro-orchestrator-neon' },
                        @{ id = 'thought_level'; currentValue = 'medium' }
                    )
                }
            } | ConvertTo-Json -Compress -Depth 6
            [Console]::Out.WriteLine($resp)
            [Console]::Out.Flush()
        }
        else {
            $errMsg = "Thinking level `"$val`" is not offered for model `"Orchestrator (Neon)`""
            $resp = @{
                jsonrpc = '2.0'
                id = $id
                error = @{ code = -32602; message = $errMsg }
            } | ConvertTo-Json -Compress -Depth 6
            [Console]::Out.WriteLine($resp)
            [Console]::Out.Flush()
        }
    }
    elseif ($method -eq 'session/prompt') {
        $notif = @{
            jsonrpc = '2.0'
            method = 'session/update'
            params = @{
                sessionId = 'mock-neon-sess-1'
                update = @{
                    sessionUpdate = 'agent_message_chunk'
                    content = @{ type = 'text'; text = "PROMPT_EXECUTED_OK ($Mode)" }
                }
            }
        } | ConvertTo-Json -Compress -Depth 8
        [Console]::Out.WriteLine($notif)
        $resp = @{ jsonrpc = '2.0'; id = $id; result = @{ stopReason = 'end_turn' } } | ConvertTo-Json -Compress -Depth 6
        [Console]::Out.WriteLine($resp)
        [Console]::Out.Flush()
    }
}
"#;
        std::fs::write(&mock_ps1, ps_script).expect("write mock_agy_acp.ps1");
        let cwd_str = tmp_dir.to_string_lossy().to_string();
        let ps_path = mock_ps1.to_string_lossy().to_string();

        let rt_tokio = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("tokio rt");

        rt_tokio.block_on(async {
            // Case A: `"high"` rejected with `-32602`, `"medium"` accepted -> clamped to `"medium"`, turn succeeds!
            let args_a = vec![
                "-NoProfile".to_string(),
                "-ExecutionPolicy".to_string(),
                "Bypass".to_string(),
                "-File".to_string(),
                ps_path.clone(),
                "medium_only".to_string(),
            ];
            let mut conn_a = AgyConnection::connect_with_command(
                "powershell.exe",
                &args_a,
                &cwd_str,
                None,
                None,
                None,
            )
            .await
            .expect("connect mock ACP medium_only");
            let ro_policy = NativeTurnPermissionPolicy::read_only_in_workspace(
                &cwd_str,
                "Stage3_3_Test",
                true,
            );
            let (tx_a, _rx_a) = tokio::sync::mpsc::channel(32);
            let (_ca, crx_a) = tokio::sync::oneshot::channel();
            let out_a = conn_a
                .send_message("Run step 2", Some("high"), &ro_policy, None, tx_a, crx_a)
                .await;
            assert_eq!(
                out_a.end_kind,
                TurnEndKind::Completed,
                "Rejected 'high' must fall back to 'medium' and complete session/prompt: {:?}",
                out_a.error_detail
            );
            assert!(out_a.final_text.contains("PROMPT_EXECUTED_OK (medium_only)"));
            assert_eq!(conn_a.effort_observed(), Some("medium"));
            assert!(
                conn_a
                    .config_warning()
                    .unwrap_or("")
                    .contains("clamped cleanly to 'medium'"),
                "Expected clamping config_warning, got {:?}",
                conn_a.config_warning()
            );
            conn_a.shutdown().await;

            // Case B: Fixed-thinking model rejects ALL `thought_level` options with `-32602` while process stays alive
            // -> records non-fatal warning and STILL executes `session/prompt` cleanly!
            let args_b = vec![
                "-NoProfile".to_string(),
                "-ExecutionPolicy".to_string(),
                "Bypass".to_string(),
                "-File".to_string(),
                ps_path.clone(),
                "reject_all".to_string(),
            ];
            let mut conn_b = AgyConnection::connect_with_command(
                "powershell.exe",
                &args_b,
                &cwd_str,
                None,
                None,
                None,
            )
            .await
            .expect("connect mock ACP reject_all");
            let (tx_b, _rx_b) = tokio::sync::mpsc::channel(32);
            let (_cb, crx_b) = tokio::sync::oneshot::channel();
            let out_b = conn_b
                .send_message("Run step 2 on fixed model", Some("high"), &ro_policy, None, tx_b, crx_b)
                .await;
            assert_eq!(
                out_b.end_kind,
                TurnEndKind::Completed,
                "Alive ACP process rejecting all thought_levels must continue non-fatally: {:?}",
                out_b.error_detail
            );
            assert!(out_b.final_text.contains("PROMPT_EXECUTED_OK (reject_all)"));
            assert!(
                conn_b
                    .config_warning()
                    .unwrap_or("")
                    .contains("continuing with session's native thinking level"),
                "Expected native thinking level fallback warning, got {:?}",
                conn_b.config_warning()
            );
            conn_b.shutdown().await;
        });

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn stage3_3_retry_failed_step_preserves_completed_predecessors_and_respects_budgets() {
        let (store, db_path) = temp_store("stage3_3_retry_failed_step");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        let tmp_ws = std::env::temp_dir().join(format!("bridge_v2_s33_retry_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join("src")).expect("mkdir src");
        std::fs::write(
            tmp_ws.join("src").join("lib.rs"),
            "pub fn calc() -> i32 { 1 }\n",
        )
        .expect("seed lib.rs");
        let ws_str = tmp_ws.to_string_lossy().to_string();

        // Bind live sessions on Neon (Survey + Implement), Carbon (Verify), and Codex (TechReview)
        rt.set_slot_connected_for_test(SlotId::Neon, "agy-neon-afbfb8");
        rt.set_slot_connected_for_test(SlotId::Carbon, "agy-carbon-afbfb8");
        rt.set_slot_connected_for_test(SlotId::Codex, "codex-thread-afbfb8");

        // Create 4-step CX3 planned task (`Survey -> Implement -> Verify -> TechReview`) matching `TASK-AFBFB8`
        let md = "```bridge-plan\n{\"title\":\"Stage 3.3 Retry Audit\",\"objective\":\"Implement resilient thought_level fallback and step retry\",\"complexity\":\"CX3\",\"risk_level\":\"RK2\",\"include_survey\":true,\"target_paths\":[\"src/lib.rs\"],\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\"}\n```";
        let (_, plan_opt) = extract_plan_from_markdown(md, &ws_str);
        let (task, ops, _) = rt
            .create_task_from_plan_proposal(
                &plan_opt.expect("valid plan"),
                "Bridge V2",
                &ws_str,
                true,
                false,
            )
            .expect("create planned task");
        assert_eq!(ops.len(), 4);
        let op1_survey_id = ops[0].operation_id.clone();
        let op2_impl_id = ops[1].operation_id.clone();
        let op3_ver_id = ops[2].operation_id.clone();
        let op4_rev_id = ops[3].operation_id.clone();

        // 1. Complete Step 1 (`Survey` on `Neon`)
        let h1 = rt
            .dispatch_orchestrated_operation_atomic(&op1_survey_id, false, false)
            .expect("dispatch step 1 survey");
        rt.finalize_orchestrated_operation(
            &h1.operation_id,
            &h1.attempt_id,
            adapters::TurnEndKind::Completed,
            "Surveyed src/lib.rs cleanly.".into(),
            None,
            None,
            true,
            h1.budget_reservation_id.as_deref(),
        )
        .expect("complete step 1 survey");

        // 2. Dispatch Step 2 (`ImplementChange` on `Neon`) and simulate `-32602` failure
        let h2_fail = rt
            .dispatch_orchestrated_operation_atomic(&op2_impl_id, false, false)
            .expect("dispatch step 2 implement");
        assert!(
            h2_fail.prompt_text.contains("PAM02")
                && h2_fail
                    .prompt_text
                    .contains("Objective: Implement resilient thought_level fallback and step retry"),
            "PAM02 Delta prompt on Step 2 must carry exact Objective sentence: {}",
            h2_fail.prompt_text
        );
        rt.finalize_orchestrated_operation(
            &h2_fail.operation_id,
            &h2_fail.attempt_id,
            adapters::TurnEndKind::Failed,
            String::new(),
            Some(
                "RPC error on session/set_config_option: {\"code\":-32602,\"message\":\"Thinking level 'high' is not offered for model 'Orchestrator (Neon)'\"}"
                    .into(),
            ),
            None,
            true,
            h2_fail.budget_reservation_id.as_deref(),
        )
        .expect("fail step 2");

        let snap_failed = rt.snapshot();
        let t_failed = snap_failed
            .orchestration
            .tasks
            .iter()
            .find(|t| t.task_id == task.task_id)
            .unwrap();
        assert_eq!(t_failed.state, TaskState::Failed);

        // Verify improved HG-01 surfaces Step 2's actual `-32602` blocker reason when evaluating Step 3
        let hg_eval_step3 = rt.evaluate_handover_for_operation(&op3_ver_id, false);
        assert!(!hg_eval_step3.all_passed);
        assert!(
            hg_eval_step3
                .first_blocker
                .as_deref()
                .unwrap_or("")
                .contains("-32602"),
            "HG-01 must surface predecessor's actual failure reason, got {:?}",
            hg_eval_step3.first_blocker
        );

        // Out-of-order retry on Step 3 (`Verify`) while Step 2 is still `Failed` MUST be rejected!
        let out_of_order_err = rt
            .retry_recoverable_operation(&task.task_id, Some(&op3_ver_id))
            .expect_err("cannot retry downstream step 3 before step 2 is completed");
        assert!(
            out_of_order_err.contains(&op3_ver_id),
            "Unexpected out-of-order error: {}",
            out_of_order_err
        );

        // 3. Guardrail checks: `retry_recoverable_operation` MUST refuse to bypass `Unknown` holds or `reassessment_required`!
        let h_unk_check = {
            // Simulate a 2-failure `reassessment_required` gate on a separate task first
            let (t_ra, ops_ra) = rt
                .create_orchestrated_task(
                    "Reassess Gate Check".into(),
                    "Verify reassessment gate blocks retry".into(),
                    "Bridge V2".into(),
                    ws_str.clone(),
                    vec!["src/lib.rs".into()],
                    vec![],
                    SlotId::Neon,
                    SlotId::Carbon,
                    true,
                )
                .expect("create ra task");
            let rev1 = rt
                .enqueue_revision_for_task(&t_ra.task_id, SlotId::Neon, None)
                .unwrap();
            let _ = rt.approve_or_grant_active_task_write(&t_ra.task_id);
            // Complete Frame -> Survey -> Implement first so revision can run, OR directly fail 2 revisions:
            for pre_op in &ops_ra[0..2] {
                let hp = rt
                    .dispatch_orchestrated_operation_atomic(&pre_op.operation_id, false, false)
                    .unwrap();
                rt.finalize_orchestrated_operation(
                    &hp.operation_id,
                    &hp.attempt_id,
                    adapters::TurnEndKind::Completed,
                    "ok".into(),
                    None,
                    None,
                    true,
                    hp.budget_reservation_id.as_deref(),
                )
                .unwrap();
            }
            let hr1 = rt
                .dispatch_orchestrated_operation_atomic(&rev1.operation_id, false, false)
                .unwrap();
            rt.finalize_orchestrated_operation(
                &hr1.operation_id,
                &hr1.attempt_id,
                adapters::TurnEndKind::Failed,
                String::new(),
                Some("rev fail 1".into()),
                None,
                true,
                hr1.budget_reservation_id.as_deref(),
            )
            .unwrap();
            let rev2 = rt
                .enqueue_revision_for_task(&t_ra.task_id, SlotId::Neon, None)
                .unwrap();
            let hr2 = rt
                .dispatch_orchestrated_operation_atomic(&rev2.operation_id, false, false)
                .unwrap();
            rt.finalize_orchestrated_operation(
                &hr2.operation_id,
                &hr2.attempt_id,
                adapters::TurnEndKind::Failed,
                String::new(),
                Some("rev fail 2".into()),
                None,
                true,
                hr2.budget_reservation_id.as_deref(),
            )
            .unwrap();

            // `t_ra` now has `reassessment_required == true` AND consumed `2/5` implementation_revision budget!
            let ra_err = rt
                .retry_recoverable_operation(&t_ra.task_id, Some(&rev2.operation_id))
                .expect_err("must not bypass 2-failure reassessment gate");
            assert!(
                ra_err.contains("tái đánh giá") || ra_err.contains("Reassessment"),
                "Expected reassessment gate rejection, got: {}",
                ra_err
            );
            rev1.operation_id
        };
        let _ = h_unk_check;

        // Verify `Unknown` reconciliation hold ALSO blocks `retry_recoverable_operation`!
        {
            let (t_unk, ops_unk) = rt
                .create_orchestrated_task(
                    "Unknown Hold Check".into(),
                    "Verify Unknown blocks retry".into(),
                    "Bridge V2".into(),
                    ws_str.clone(),
                    vec!["src/lib.rs".into()],
                    vec![],
                    SlotId::Neon,
                    SlotId::Carbon,
                    true,
                )
                .expect("create unk task");
            let hu = rt
                .dispatch_orchestrated_operation_atomic(&ops_unk[0].operation_id, false, false)
                .unwrap();
            // Finalize with `confirmed_stop = false` -> `OperationState::Unknown`!
            let st_unk = rt
                .finalize_orchestrated_operation(
                    &hu.operation_id,
                    &hu.attempt_id,
                    adapters::TurnEndKind::TransportError { retryable: false },
                    String::new(),
                    Some("unconfirmed exit".into()),
                    None,
                    false,
                    hu.budget_reservation_id.as_deref(),
                )
                .unwrap();
            assert_eq!(st_unk, OperationState::Unknown);

            let unk_err = rt
                .retry_recoverable_operation(&task.task_id, None)
                .expect_err("must refuse retry while any Unknown operation exists");
            assert!(
                unk_err.contains("Cần đối soát") || unk_err.contains("Reconcile first"),
                "Expected reconciliation hold error, got: {}",
                unk_err
            );

            // Reconcile the `Unknown` operation on Codex (`ops_unk[0]` is `FrameTaskPrompt` on `Codex`)
            rt.acknowledge_unknown_operation(SlotId::Codex, &ws_str);
            let _ = t_unk;
        }

        // Capture consumed `implementation_revision` budget BEFORE retrying `task.task_id` (`2` used)
        let rev_budget_before = rt
            .snapshot()
            .budgets
            .iter()
            .find(|b| b.key == "implementation_revision")
            .map(|b| b.used)
            .unwrap();
        assert_eq!(rev_budget_before, 2);
        let step1_attempts_before = rt
            .snapshot()
            .orchestration
            .attempts
            .iter()
            .filter(|a| a.operation_id == op1_survey_id)
            .count();
        assert_eq!(step1_attempts_before, 1);

        // 4. Now call `retry_recoverable_operation` on `task.task_id`:
        //    - Resets `op2_impl_id` (SAME `operation_id`) from `Failed` -> `Queued`
        //    - Resets `task.state` from `Failed` -> `InProgress` (since Step 1 is already `Completed`!)
        //    - Preserves Step 1 `Completed` (`0` re-execution of Step 1!)
        //    - Preserves consumed `implementation_revision` budget (`2/5`, never reset!)
        let retried_op = rt
            .retry_recoverable_operation(&task.task_id, None)
            .expect("retry failed step 2");
        assert_eq!(retried_op.operation_id, op2_impl_id);
        assert_eq!(retried_op.state, OperationState::Queued);
        assert!(retried_op.blocker_reason.is_empty());

        let snap_retried = rt.snapshot();
        let t_retried = snap_retried
            .orchestration
            .tasks
            .iter()
            .find(|t| t.task_id == task.task_id)
            .unwrap();
        assert_eq!(t_retried.state, TaskState::InProgress);
        let op1_after_retry = snap_retried
            .orchestration
            .operations
            .iter()
            .find(|o| o.operation_id == op1_survey_id)
            .unwrap();
        assert_eq!(
            op1_after_retry.state,
            OperationState::Completed,
            "Completed Step 1 MUST remain Completed"
        );
        let rev_budget_after = snap_retried
            .budgets
            .iter()
            .find(|b| b.key == "implementation_revision")
            .map(|b| b.used)
            .unwrap();
        assert_eq!(
            rev_budget_after, rev_budget_before,
            "Consumed 5/5/3/3/2 shared budgets MUST NEVER be reset by retry"
        );

        // 5. Dispatch Step 2 -> Step 3 -> Step 4 to clean completion without touching Step 1!
        let _ = rt.select_orchestrated_task(&task.task_id);
        let _ = rt.approve_or_grant_active_task_write(&task.task_id);
        let h2_retry = rt
            .dispatch_orchestrated_operation_atomic(&op2_impl_id, false, false)
            .expect("redispatch retried step 2");
        std::fs::write(
            tmp_ws.join("src").join("lib.rs"),
            "pub fn calc() -> i32 { 42 }\n",
        )
        .expect("modify target file in step 2");
        rt.finalize_orchestrated_operation(
            &h2_retry.operation_id,
            &h2_retry.attempt_id,
            adapters::TurnEndKind::Completed,
            "Updated calc() to return 42.".into(),
            None,
            None,
            true,
            h2_retry.budget_reservation_id.as_deref(),
        )
        .expect("complete retried step 2");

        let h3 = rt
            .dispatch_orchestrated_operation_atomic(&op3_ver_id, false, false)
            .expect("dispatch step 3 verify");
        rt.finalize_orchestrated_operation(
            &h3.operation_id,
            &h3.attempt_id,
            adapters::TurnEndKind::Completed,
            "Verified calc() == 42.\nVERDICT: PASS".into(),
            None,
            None,
            true,
            h3.budget_reservation_id.as_deref(),
        )
        .expect("complete step 3 verify");

        let h4 = rt
            .dispatch_orchestrated_operation_atomic(&op4_rev_id, false, false)
            .expect("dispatch step 4 tech review");
        rt.finalize_orchestrated_operation(
            &h4.operation_id,
            &h4.attempt_id,
            adapters::TurnEndKind::Completed,
            "Technical review approved.\nVERDICT: PASS".into(),
            None,
            None,
            true,
            h4.budget_reservation_id.as_deref(),
        )
        .expect("complete step 4 tech review");

        let final_snap = rt.snapshot();
        let final_task = final_snap
            .orchestration
            .tasks
            .iter()
            .find(|t| t.task_id == task.task_id)
            .unwrap();
        assert_eq!(final_task.state, TaskState::Accepted);
        assert!(final_task.technical_accepted);
        let step1_attempts_final = final_snap
            .orchestration
            .attempts
            .iter()
            .filter(|a| a.operation_id == op1_survey_id)
            .count();
        assert_eq!(
            step1_attempts_final, 1,
            "Step 1 must NEVER be re-executed when retrying Step 2"
        );

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(db_path);
    }

    #[test]
    fn stage3_4_fixed_slots_lock_gemini4_models_and_ban_orchestrator_across_all_cx_tiers() {
        use adapters::{is_prohibited_agy_orchestrator_model, ModelOption};
        use orchestration::plan::{default_target_model_tier, resolve_agy_model_capability};
        use runtime::translator::pick_lightest_translator_model;

        // Exact 6 live AGY ACP v1.5.30 models observed on Windows 11
        let live_agy_models = vec![
            ModelOption {
                id: "gemini-4-neon".into(),
                display_name: "Gemini 4 Neon".into(),
                default_effort: Some("medium".into()),
                supported_efforts: vec!["low".into(), "medium".into(), "high".into(), "xhigh".into()],
            },
            ModelOption {
                id: "gemini-4-carbon".into(),
                display_name: "Gemini 4 Carbon".into(),
                default_effort: Some("medium".into()),
                supported_efforts: vec!["low".into(), "medium".into(), "high".into()],
            },
            ModelOption {
                id: "gemini-4-hydrogen".into(),
                display_name: "Gemini 4 Hydrogen".into(),
                default_effort: Some("low".into()),
                supported_efforts: vec!["low".into(), "medium".into(), "high".into(), "xhigh".into()],
            },
            ModelOption {
                id: "gemini-pro-orchestrator-neon".into(),
                display_name: "Orchestrator (Neon)".into(),
                default_effort: None,
                supported_efforts: vec![],
            },
            ModelOption {
                id: "gemini-pro-orchestrator".into(),
                display_name: "Orchestrator (Carbon)".into(),
                default_effort: None,
                supported_efforts: vec![],
            },
            ModelOption {
                id: "gemini-pro-orchestrator-argon".into(),
                display_name: "Orchestrator (Argon)".into(),
                default_effort: None,
                supported_efforts: vec![],
            },
        ];

        // 1. All 3 Orchestrator models MUST be banned on ALL 5 slots (including Flexible!)
        for orch_id in [
            "gemini-pro-orchestrator-neon",
            "gemini-pro-orchestrator",
            "gemini-pro-orchestrator-argon",
            "Orchestrator (Neon)",
        ] {
            assert!(is_prohibited_agy_orchestrator_model(orch_id));
            for slot in SlotId::ALL {
                assert!(
                    !slot.allows_model(orch_id),
                    "Slot {:?} MUST reject prohibited orchestrator model '{}'",
                    slot,
                    orch_id
                );
            }
        }

        // 2. Fixed AGY slots ONLY allow their exact canonical Gemini 4 model
        assert!(SlotId::Hydrogen.allows_model("gemini-4-hydrogen"));
        assert!(!SlotId::Hydrogen.allows_model("gemini-4-neon"));
        assert!(!SlotId::Hydrogen.allows_model("gemini-4-carbon"));
        assert!(!SlotId::Hydrogen.allows_model("gemini-2.5-pro"));

        assert!(SlotId::Neon.allows_model("gemini-4-neon"));
        assert!(!SlotId::Neon.allows_model("gemini-4-hydrogen"));
        assert!(!SlotId::Neon.allows_model("gemini-4-carbon"));

        assert!(SlotId::Carbon.allows_model("gemini-4-carbon"));
        assert!(!SlotId::Carbon.allows_model("gemini-4-neon"));
        assert!(!SlotId::Carbon.allows_model("gemini-4-hydrogen"));

        // Flexible allows genuine Gemini 4 models while banning orchestrator models
        assert!(SlotId::Flexible.allows_model("gemini-4-hydrogen"));
        assert!(SlotId::Flexible.allows_model("gemini-4-neon"));
        assert!(SlotId::Flexible.allows_model("gemini-4-carbon"));

        // 3. `resolve_agy_model_capability` MUST strictly pin fixed slots across ALL CX1..CX4 & hints
        //    (including empty `available_models` and `"strong"` / `"pro"` hints!)
        for cx in ["CX1", "CX2", "CX3", "CX4"] {
            for hint in ["", "fast", "standard", "strong", "pro", "gemini-pro-orchestrator-neon"] {
                assert_eq!(
                    resolve_agy_model_capability(SlotId::Hydrogen, hint, cx, &live_agy_models)
                        .as_deref(),
                    Some("gemini-4-hydrogen"),
                    "Hydrogen must ALWAYS resolve to gemini-4-hydrogen (hint='{}', cx='{}')",
                    hint,
                    cx
                );
                assert_eq!(
                    resolve_agy_model_capability(SlotId::Hydrogen, hint, cx, &[]).as_deref(),
                    Some("gemini-4-hydrogen"),
                    "Hydrogen with empty available_models must STILL enforce gemini-4-hydrogen"
                );
                assert_eq!(
                    resolve_agy_model_capability(SlotId::Neon, hint, cx, &live_agy_models)
                        .as_deref(),
                    Some("gemini-4-neon"),
                    "Neon must ALWAYS resolve to gemini-4-neon, NEVER gemini-pro-orchestrator-neon (hint='{}', cx='{}')",
                    hint,
                    cx
                );
                assert_eq!(
                    resolve_agy_model_capability(SlotId::Neon, hint, cx, &[]).as_deref(),
                    Some("gemini-4-neon")
                );
                assert_eq!(
                    resolve_agy_model_capability(SlotId::Carbon, hint, cx, &live_agy_models)
                        .as_deref(),
                    Some("gemini-4-carbon"),
                    "Carbon must ALWAYS resolve to gemini-4-carbon (hint='{}', cx='{}')",
                    hint,
                    cx
                );
                assert_eq!(
                    resolve_agy_model_capability(SlotId::Carbon, hint, cx, &[]).as_deref(),
                    Some("gemini-4-carbon")
                );
            }
        }

        // 4. `SlotId::Flexible` routes cleanly across genuine Gemini 4 models and NEVER selects Orchestrator!
        assert_eq!(
            resolve_agy_model_capability(SlotId::Flexible, "fast", "CX1", &live_agy_models)
                .as_deref(),
            Some("gemini-4-hydrogen")
        );
        assert_eq!(
            resolve_agy_model_capability(SlotId::Flexible, "", "CX1", &live_agy_models).as_deref(),
            Some("gemini-4-hydrogen")
        );
        assert_eq!(
            resolve_agy_model_capability(SlotId::Flexible, "standard", "CX2", &live_agy_models)
                .as_deref(),
            Some("gemini-4-neon")
        );
        assert_eq!(
            resolve_agy_model_capability(SlotId::Flexible, "strong", "CX3", &live_agy_models)
                .as_deref(),
            Some("gemini-4-neon")
        );
        assert_eq!(
            resolve_agy_model_capability(SlotId::Flexible, "pro", "CX4", &live_agy_models)
                .as_deref(),
            Some("gemini-4-neon")
        );
        assert_eq!(
            resolve_agy_model_capability(SlotId::Flexible, "verify", "CX3", &live_agy_models)
                .as_deref(),
            Some("gemini-4-carbon")
        );
        assert_eq!(
            resolve_agy_model_capability(SlotId::Flexible, "carbon", "CX2", &live_agy_models)
                .as_deref(),
            Some("gemini-4-carbon")
        );
        assert_eq!(
            default_target_model_tier(
                SlotId::Flexible,
                OperationKind::IndependentVerification,
                "CX3",
                "",
            ),
            "verify"
        );

        // 5. Translator defense-in-depth skips orchestrator models and picks `gemini-4-hydrogen`
        assert_eq!(
            pick_lightest_translator_model(&live_agy_models).as_deref(),
            Some("gemini-4-hydrogen")
        );

        // 6. Persisted hydration enforces fixed slot `requested_model` and sanitizes `Flexible`
        let (store, db_path) = temp_store("stage3_4_persisted_model_lock");
        let stale_neon = storage::PersistedSlotRecord {
            slot_id: "neon".into(),
            provider: "agy".into(),
            selected_session_id: String::new(),
            selected_session_title: String::new(),
            requested_model: "gemini-pro-orchestrator-neon".into(),
            requested_effort: "medium".into(),
            observed_model: String::new(),
            observed_effort: String::new(),
            workspace_path: ".".into(),
            session_generation: 1,
            current_assignment: String::new(),
            assigned_role: "senior_executor".into(),
            operation_state: "idle".into(),
            last_operation_id: String::new(),
            updated_at: String::new(),
        };
        let stale_flex = storage::PersistedSlotRecord {
            slot_id: "flexible".into(),
            provider: "agy".into(),
            selected_session_id: String::new(),
            selected_session_title: String::new(),
            requested_model: "gemini-pro-orchestrator".into(),
            requested_effort: String::new(),
            observed_model: String::new(),
            observed_effort: String::new(),
            workspace_path: ".".into(),
            session_generation: 1,
            current_assignment: String::new(),
            assigned_role: "manual_chat".into(),
            operation_state: "idle".into(),
            last_operation_id: String::new(),
            updated_at: String::new(),
        };
        store.upsert_slot(&stale_neon).expect("save stale neon");
        store.upsert_slot(&stale_flex).expect("save stale flex");

        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        let snap = rt.snapshot();
        assert_eq!(snap.slot(SlotId::Hydrogen).requested_model, "gemini-4-hydrogen");
        assert_eq!(snap.slot(SlotId::Neon).requested_model, "gemini-4-neon");
        assert_eq!(snap.slot(SlotId::Carbon).requested_model, "gemini-4-carbon");
        assert_eq!(
            snap.slot(SlotId::Flexible).requested_model,
            "gemini-4-neon",
            "Flexible must sanitize empty/orchestrator requested_model to gemini-4-neon"
        );
        rt.shutdown_all();
        let _ = std::fs::remove_file(db_path);
    }

    #[test]
    fn stage3_4_new_session_labels_persist_and_format_slot_and_flex_identities() {
        use runtime::{build_new_session_slot_label, format_session_title_with_label};
        use storage::SessionLabelRecord;

        let (store, db_path) = temp_store("stage3_4_session_labels");

        // 1. Verify crisp `[Slot · Model]` initial titles across all 5 slots (including `[Flex · AGY]`)
        let (codex_tag, codex_init) =
            build_new_session_slot_label(SlotId::Codex, "auto-vidisub", "13/12 17:20");
        assert_eq!(codex_tag, "[Codex]");
        assert_eq!(codex_init, "[Codex · Sol] auto-vidisub · 13/12 17:20");

        let (hyd_tag, hyd_init) =
            build_new_session_slot_label(SlotId::Hydrogen, "auto-vidisub", "13/12 17:20");
        assert_eq!(hyd_tag, "[Hydrogen]");
        assert_eq!(hyd_init, "[Hydrogen · Gemini 4] auto-vidisub · 13/12 17:20");

        let (neon_tag, neon_init) =
            build_new_session_slot_label(SlotId::Neon, "auto-vidisub", "13/12 17:20");
        assert_eq!(neon_tag, "[Neon]");
        assert_eq!(neon_init, "[Neon · Gemini 4] auto-vidisub · 13/12 17:20");

        let (carb_tag, carb_init) =
            build_new_session_slot_label(SlotId::Carbon, "auto-vidisub", "13/12 17:20");
        assert_eq!(carb_tag, "[Carbon]");
        assert_eq!(carb_init, "[Carbon · Gemini 4] auto-vidisub · 13/12 17:20");

        let (flex_tag, flex_init) =
            build_new_session_slot_label(SlotId::Flexible, "auto-vidisub", "13/12 17:20");
        assert_eq!(flex_tag, "[Flex]");
        assert_eq!(flex_init, "[Flex · AGY] auto-vidisub · 13/12 17:20");

        // 2. Round-trip persistence in SQLite `session_labels`
        let neon_lbl = SessionLabelRecord {
            provider: "agy".into(),
            session_id: "sess-neon-001".into(),
            slot_tag: neon_tag,
            initial_title: neon_init.clone(),
            created_at: "2026-12-13T10:20:00Z".into(),
        };
        let flex_lbl = SessionLabelRecord {
            provider: "agy".into(),
            session_id: "sess-flex-002".into(),
            slot_tag: flex_tag,
            initial_title: flex_init.clone(),
            created_at: "2026-12-13T10:21:00Z".into(),
        };
        store.upsert_session_label(&neon_lbl).expect("upsert neon label");
        store.upsert_session_label(&flex_lbl).expect("upsert flex label");

        let loaded = store.load_session_labels().expect("load session_labels");
        assert_eq!(loaded.len(), 2);
        assert_eq!(
            loaded.get(&("agy".to_string(), "sess-neon-001".to_string())),
            Some(&neon_lbl)
        );
        assert_eq!(
            loaded.get(&("agy".to_string(), "sess-flex-002".to_string())),
            Some(&flex_lbl)
        );

        // 3. Smart formatting before vs after native conversation topic appears
        assert_eq!(
            format_session_title_with_label(None, "sess-neon-001", Some(&neon_lbl)),
            neon_init,
            "Before first prompt, display exact initial [Neon · Gemini 4] label"
        );
        assert_eq!(
            format_session_title_with_label(
                Some("AGY Session sess-neo"),
                "sess-neon-001",
                Some(&neon_lbl)
            ),
            neon_init,
            "Placeholder native title must still display [Neon · Gemini 4] label"
        );
        assert_eq!(
            format_session_title_with_label(
                Some("Xác minh đường xuất ShotBuilder"),
                "sess-neon-001",
                Some(&neon_lbl)
            ),
            "[Neon] Xác minh đường xuất ShotBuilder",
            "Once native topic appears, upgrade cleanly to '[Neon] <Native Topic>'"
        );
        assert_eq!(
            format_session_title_with_label(None, "sess-flex-002", Some(&flex_lbl)),
            flex_init
        );
        assert_eq!(
            format_session_title_with_label(
                Some("Real Native Topic"),
                "sess-flex-002",
                Some(&flex_lbl)
            ),
            "[Flex] Real Native Topic"
        );
        // Unlabeled pre-existing session preserves native title or Untitled fallback
        assert_eq!(
            format_session_title_with_label(Some("Existing Unlabeled Topic"), "sess-old-9", None),
            "Existing Unlabeled Topic"
        );
        assert_eq!(
            format_session_title_with_label(None, "sess-old-9", None),
            "Untitled (sess-old-9)"
        );

        // 4. Verify `SessionPickerDialog` (`build_picker_projection`) and `RuntimeManager` startup hydration
        //    project the persisted `session_labels` cleanly!
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        let mut snap = rt.snapshot();
        snap.agy_env.discovered_sessions = vec![
            SessionSummary {
                id: "sess-neon-001".into(),
                name: Some("Xác minh đường xuất ShotBuilder".into()),
                cwd: Some(".".into()),
                status: "idle".into(),
                availability: SessionAvailability::Available,
                archived: false,
                model: Some("gemini-4-neon".into()),
                effort: Some("medium".into()),
                available_efforts: vec![],
                updated_at: Some("Just now".into()),
                updated_unix: 200,
                source: Some("agy-acp".into()),
                busy_in_other_client: false,
                warning: None,
            },
            SessionSummary {
                id: "sess-flex-002".into(),
                name: None,
                cwd: Some(".".into()),
                status: "idle".into(),
                availability: SessionAvailability::Available,
                archived: false,
                model: Some("gemini-4-neon".into()),
                effort: None,
                available_efforts: vec![],
                updated_at: Some("Just now".into()),
                updated_unix: 201,
                source: Some("agy-acp".into()),
                busy_in_other_client: false,
                warning: None,
            },
        ];
        let picker = PickerUiState {
            open: true,
            slot_id: SlotId::Neon,
            tab: 1,
            search_query: String::new(),
            selected_session_id: "sess-neon-001".into(),
        };
        let (rows, _, _, _, can_confirm, _) = build_picker_projection(&snap, &picker);
        assert!(can_confirm);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].title.as_str(), "[Neon] Xác minh đường xuất ShotBuilder");
        assert_eq!(rows[1].title.as_str(), flex_init);

        rt.shutdown_all();
        let _ = std::fs::remove_file(db_path);
    }

    #[test]
    fn stage35_group_chat_merges_all_5_agents_chronologically_and_filters_machine_prompts() {
        let (store, db_path) = temp_store("stage35_group_merge");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        let mut snap = rt.snapshot();

        let mk_msg = |id: u64,
                      slot: SlotId,
                      sender_kind: &str,
                      author: &str,
                      body: &str,
                      created_at_ms: i64|
         -> runtime::LiveMessage {
            runtime::LiveMessage {
                id,
                message_uid: format!("uid-{}-{id}", slot.id_str()),
                native_turn_id: format!("turn-{id}"),
                native_item_id: String::new(),
                slot_id: slot.id_str().to_string(),
                sender_kind: sender_kind.to_string(),
                author: author.to_string(),
                model_badge: format!("{}-badge", slot.id_str()),
                meta: format!("To {}", slot.display_name()),
                body: body.to_string(),
                provenance: "bridge_local".into(),
                status: "completed".into(),
                status_text: String::new(),
                streaming: false,
                seq_order: (id as i64) * 10,
                created_at_ms,
            }
        };

        // Interleave messages across all 5 slots with real timestamps + raw `"bridge"` machine governance prompts
        snap.slot_mut(SlotId::Codex).messages = vec![
            mk_msg(1, SlotId::Codex, "you", "You", "Hãy lập kế hoạch tối ưu OCR", 1_000),
            mk_msg(2, SlotId::Codex, "agent", "Codex", "Đã lập kế hoạch 4 bước.", 1_500),
            mk_msg(
                11,
                SlotId::Codex,
                "bridge",
                "Bridge Orchestrator",
                "[Bridge Governance v4.0.1 | Slot: Codex | Role: Chief Supervisor]\nRAW_REVIEW_PROMPT",
                4_900,
            ),
            mk_msg(12, SlotId::Codex, "agent", "Codex", "VERDICT: PASS — Duyệt kỹ thuật.", 5_000),
        ];
        snap.slot_mut(SlotId::Hydrogen).messages = vec![
            mk_msg(
                3,
                SlotId::Hydrogen,
                "bridge",
                "Bridge Orchestrator",
                "[Bridge Governance v4.0.1 | Slot: Hydrogen | Role: Researcher]\nRAW_SURVEY_PROMPT",
                1_900,
            ),
            mk_msg(4, SlotId::Hydrogen, "agent", "Hydrogen", "Khảo sát xong 3 tệp OCR.", 2_000),
        ];
        snap.slot_mut(SlotId::Neon).messages = vec![
            mk_msg(
                5,
                SlotId::Neon,
                "bridge",
                "Bridge Orchestrator",
                "[Bridge Governance v4.0.1 | Slot: Neon | Role: Senior Executor]\nRAW_IMPL_PROMPT",
                2_900,
            ),
            mk_msg(6, SlotId::Neon, "agent", "Neon", "Đã triển khai batch OCR pipeline.", 3_000),
            mk_msg(7, SlotId::Neon, "you", "You", "Neon kiểm tra lại ngưỡng timeout nhé", 3_200),
            mk_msg(8, SlotId::Neon, "agent", "Neon", "Đã xác nhận timeout = 15s an toàn.", 3_500),
        ];
        snap.slot_mut(SlotId::Carbon).messages = vec![
            mk_msg(
                9,
                SlotId::Carbon,
                "bridge",
                "Bridge Orchestrator",
                "[Bridge Governance v4.0.1 | Slot: Carbon | Role: Independent Reviewer]\nRAW_VERIFY_PROMPT",
                3_900,
            ),
            mk_msg(10, SlotId::Carbon, "agent", "Carbon", "Kiểm chứng độc lập: 0 lỗi hồi quy.", 4_000),
        ];
        snap.slot_mut(SlotId::Flexible).messages = vec![mk_msg(
            13,
            SlotId::Flexible,
            "agent",
            "Flexible",
            "Phụ trợ kiểm tra tài liệu hoàn tất.",
            4_500,
        )];

        let group_timeline = build_group_chat_messages(&snap);

        // 1. Raw `"bridge"` machine governance prompt blobs MUST be omitted from Group Chat,
        //    while remaining 100% intact inside each individual slot's message vector!
        assert!(
            !group_timeline.iter().any(|m| m.sender_kind == "bridge" || m.body.contains("Bridge Governance v4.0.1")),
            "Group Chat must filter out raw machine governance prompt blobs"
        );
        assert_eq!(
            snap.slot(SlotId::Neon)
                .messages
                .iter()
                .filter(|m| m.sender_kind == "bridge")
                .count(),
            1,
            "Individual Neon slot view must retain its bridge governance prompt intact"
        );

        // 2. All human `"you"` prompts + all 5 Agents' replies MUST appear in strict chronological order!
        let ordered_bodies: Vec<&str> = group_timeline.iter().map(|m| m.body.as_str()).collect();
        assert_eq!(
            ordered_bodies,
            vec![
                "Hãy lập kế hoạch tối ưu OCR",          // 1_000 (You -> Codex)
                "Đã lập kế hoạch 4 bước.",              // 1_500 (Codex)
                "Khảo sát xong 3 tệp OCR.",             // 2_000 (Hydrogen)
                "Đã triển khai batch OCR pipeline.",    // 3_000 (Neon)
                "Neon kiểm tra lại ngưỡng timeout nhé", // 3_200 (You -> Neon)
                "Đã xác nhận timeout = 15s an toàn.",   // 3_500 (Neon)
                "Kiểm chứng độc lập: 0 lỗi hồi quy.",   // 4_000 (Carbon)
                "Phụ trợ kiểm tra tài liệu hoàn tất.",  // 4_500 (Flexible)
                "VERDICT: PASS — Duyệt kỹ thuật.",      // 5_000 (Codex)
            ]
        );

        // Verify RFC3339 / Unix timestamp parser round-trip
        assert_eq!(
            runtime::parse_rfc3339_or_unix_ms("2026-12-13T11:00:00Z"),
            1_797_159_600_000
        );
        assert_eq!(runtime::parse_rfc3339_or_unix_ms("1700000000"), 1_700_000_000_000);
        assert_eq!(runtime::parse_rfc3339_or_unix_ms("1700000000123"), 1_700_000_000_123);

        rt.shutdown_all();
        let _ = std::fs::remove_file(db_path);
    }

    #[test]
    fn stage35_individual_slots_remain_strictly_isolated_and_share_translation_keys_with_group_chat() {
        let (store, db_path) = temp_store("stage35_isolation_and_keys");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        let mut snap = rt.snapshot();

        let codex_msg = runtime::LiveMessage {
            id: 101,
            message_uid: "u-codex-1".into(),
            native_turn_id: "t1".into(),
            native_item_id: String::new(),
            slot_id: "codex".into(),
            sender_kind: "agent".into(),
            author: "Codex".into(),
            model_badge: "gpt-5.4".into(),
            meta: "Turn 1".into(),
            body: "Codex isolated response.".into(),
            provenance: "native".into(),
            status: "completed".into(),
            status_text: String::new(),
            streaming: false,
            seq_order: 10,
            created_at_ms: 10_000,
        };
        let neon_msg = runtime::LiveMessage {
            id: 102,
            message_uid: "u-neon-9".into(),
            native_turn_id: "t2".into(),
            native_item_id: String::new(),
            slot_id: "neon".into(),
            sender_kind: "agent".into(),
            author: "Neon".into(),
            model_badge: "Gemini 4 Neon".into(),
            meta: "Turn 2".into(),
            body: "Neon implementation report.".into(),
            provenance: "native".into(),
            status: "completed".into(),
            status_text: String::new(),
            streaming: false,
            seq_order: 10,
            created_at_ms: 12_000,
        };
        snap.slot_mut(SlotId::Codex).messages.push(codex_msg.clone());
        snap.slot_mut(SlotId::Neon).messages.push(neon_msg.clone());

        // 1. Individual slot views MUST remain 100% isolated (zero cross-slot leakage!)
        assert_eq!(snap.slot(SlotId::Codex).messages.len(), 1);
        assert_eq!(snap.slot(SlotId::Codex).messages[0].slot_id, "codex");
        assert_eq!(snap.slot(SlotId::Neon).messages.len(), 1);
        assert_eq!(snap.slot(SlotId::Neon).messages[0].slot_id, "neon");
        assert!(snap.slot(SlotId::Hydrogen).messages.is_empty());
        assert!(snap.slot(SlotId::Carbon).messages.is_empty());
        assert!(snap.slot(SlotId::Flexible).messages.is_empty());

        // 2. Shared message key (`msg:<slot_id>:<uid>`) matches identically whether projected in
        //    `Neon` individual view (`fallback_slot = Neon`) or Group Chat (`fallback_slot = Codex`)!
        let key_in_neon_view = shared_interaction_message_key(&neon_msg, SlotId::Neon);
        let group_msgs = build_group_chat_messages(&snap);
        assert_eq!(group_msgs.len(), 2);
        let neon_in_group = group_msgs.iter().find(|m| m.slot_id == "neon").unwrap();
        let key_in_group_view = shared_interaction_message_key(neon_in_group, SlotId::Codex);
        assert_eq!(key_in_neon_view, "msg:neon:u-neon-9");
        assert_eq!(
            key_in_neon_view, key_in_group_view,
            "Translation & Copy message_key must be 100% identical between individual slot and Group Chat"
        );

        rt.shutdown_all();
        let _ = std::fs::remove_file(db_path);
    }

    #[test]
    fn stage35_group_chat_dropdown_routes_composer_and_plan_mode_to_codex() {
        let (store, db_path) = temp_store("stage35_dropdown_routing");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        rt.set_slot_connected_for_test(SlotId::Codex, "codex-group-thr-1");
        let snap = rt.snapshot();

        // 1. `build_interaction_slot_options` exposes 7 entries: `group` at index 0 + 6 slots at indices 1..=6
        let opts_vi = build_interaction_slot_options(&snap, true);
        assert_eq!(opts_vi.len(), 7);
        assert_eq!(opts_vi[0].id.as_str(), "group");
        assert!(opts_vi[0].label.as_str().contains("Kênh Chung"));
        assert!(opts_vi[0].label.as_str().contains("Đã kết nối"));
        assert_eq!(opts_vi[1].id.as_str(), "codex");
        assert_eq!(opts_vi[2].id.as_str(), "hydrogen");
        assert_eq!(opts_vi[3].id.as_str(), "neon");
        assert_eq!(opts_vi[4].id.as_str(), "carbon");
        assert_eq!(opts_vi[5].id.as_str(), "flexible");
        assert_eq!(opts_vi[6].id.as_str(), "agent6");

        let opts_en = build_interaction_slot_options(&snap, false);
        assert_eq!(opts_en.len(), 7);
        assert_eq!(opts_en[0].id.as_str(), "group");
        assert!(opts_en[0].label.as_str().contains("Group Chat"));

        // 2. Selecting `"group"` sets `interaction_group_chat = true` and routes recipient to `SlotId::Codex` (`target_index == 0`)
        let mut ui_state = UiShellState::default();
        assert!(!ui_state.interaction_group_chat);
        assert_eq!(ui_state.interaction_target_index, 0);

        let (is_grp, slot_grp) = resolve_interaction_slot_selection("group");
        ui_state.interaction_group_chat = is_grp;
        ui_state.interaction_target_index = slot_grp.as_index();
        assert!(ui_state.interaction_group_chat);
        assert_eq!(ui_state.interaction_target_index, 0, "interaction_target_index must stay 0..=4");
        let is_codex_in_group =
            ui_state.interaction_group_chat || SlotId::from_index(ui_state.interaction_target_index as i32) == SlotId::Codex;
        assert!(is_codex_in_group, "Plan Mode & + New Thread must stay active in Group Chat");

        // 3. Selecting an individual slot (e.g. `"neon"` or Inspector `select_target_slot(2)`) exits Group Chat cleanly
        let (is_grp_neon, slot_neon) = resolve_interaction_slot_selection("neon");
        ui_state.interaction_group_chat = is_grp_neon;
        ui_state.interaction_target_index = slot_neon.as_index();
        assert!(!ui_state.interaction_group_chat);
        assert_eq!(ui_state.interaction_target_index, 2);
        let is_codex_in_neon =
            ui_state.interaction_group_chat || SlotId::from_index(ui_state.interaction_target_index as i32) == SlotId::Codex;
        assert!(!is_codex_in_neon, "Plan Mode must hide when chatting directly with Neon");

        // Selecting `"codex"` individually keeps `interaction_group_chat = false`, `target_index = 0`, `is_codex_recipient = true`
        let (is_grp_codex, slot_codex) = resolve_interaction_slot_selection("codex");
        ui_state.interaction_group_chat = is_grp_codex;
        ui_state.interaction_target_index = slot_codex.as_index();
        assert!(!ui_state.interaction_group_chat);
        assert_eq!(ui_state.interaction_target_index, 0);
        assert_eq!(slot_codex, SlotId::Codex);

        rt.shutdown_all();
        let _ = std::fs::remove_file(db_path);
    }

    #[test]
    fn stage36_agy_step_generic_edit_file_and_windows_uri_allow_once_and_reject_once() {
        use crate::adapters::agy::{
            build_acp_decline_response, evaluate_agy_permission_request_tiered,
            AcpTier1PermissionDecision, NativeTurnPermissionPolicy,
        };
        use serde_json::json;

        let tmp_ws = std::env::temp_dir().join(format!(
            "bridge v2 s36 uri {}",
            &Uuid::new_v4().simple().to_string()[..8]
        ));
        std::fs::create_dir_all(tmp_ws.join("docs").join("agents")).expect("mkdir docs/agents");
        let ws_str = tmp_ws.to_string_lossy().to_string();

        let target_rel = "docs/agents/research-shotbuilder-gpu-export-trace.md";
        let abs_forward = tmp_ws
            .join("docs")
            .join("agents")
            .join("research-shotbuilder-gpu-export-trace.md")
            .to_string_lossy()
            .replace('\\', "/");
        let file_uri_with_pct20 = format!(
            "file:///{}",
            abs_forward.replace(' ', "%20")
        );

        let agy_1530_options = json!([
            { "optionId": "allow_always", "kind": "allowAlways", "name": "Always Allow" },
            { "optionId": "allow", "name": "Allow Once (kind omitted)" },
            { "optionId": "reject", "kind": "rejectOnce", "name": "Reject Once" }
        ]);

        let write_policy = NativeTurnPermissionPolicy::authorized_scoped_write(
            &ws_str,
            vec![target_rel.to_string()],
            "TASK-AFBFB8 · OP-02",
            true,
        );

        // 1. AGY ACP 1.5.30 `Step_Generic` (`kind: "other"`, `name: ""`, `title: "edit_file"`, `file:///C:/...` with `%20` and `TargetFile`)
        //    MUST be recognized as `FileCreateOrModify` and select single-use `"allow"` (never `"allow_always"`!)
        let step_generic_edit = evaluate_agy_permission_request_tiered(
            "session/request_permission",
            &json!({
                "options": agy_1530_options,
                "toolCall": {
                    "kind": "other",
                    "name": "",
                    "title": "edit_file",
                    "locations": [{ "uri": file_uri_with_pct20 }],
                    "rawInput": {
                        "TargetFile": target_rel,
                        "Replacement": "# ShotBuilder GPU Export Trace\n"
                    }
                }
            }),
            &write_policy,
        );
        assert!(
            matches!(
                step_generic_edit,
                AcpTier1PermissionDecision::AllowOnce { ref option_id, .. } if option_id == "allow"
            ),
            "Step_Generic edit_file with file:/// and %20 must AllowOnce('allow'), got {:?}",
            step_generic_edit
        );

        // 2. Structured edit keys (`ReplacementChunks` + `TargetFile`) even with generic title `"Step_Generic"` MUST also AllowOnce
        let step_generic_multi = evaluate_agy_permission_request_tiered(
            "session/request_permission",
            &json!({
                "options": agy_1530_options,
                "toolCall": {
                    "kind": "other",
                    "title": "multi_replace_file_content: update trace doc",
                    "rawInput": {
                        "TargetFile": format!("/{}", abs_forward),
                        "ReplacementChunks": [{ "TargetContent": "a", "ReplacementContent": "b" }]
                    }
                }
            }),
            &write_policy,
        );
        assert!(matches!(
            step_generic_multi,
            AcpTier1PermissionDecision::AllowOnce { ref option_id, .. } if option_id == "allow"
        ));

        // 3. Declining an unapproved tool call MUST select `"reject"` (`rejectOnce`) instead of cascade-cancelling `"cancelled"`!
        let unapproved_decline = evaluate_agy_permission_request_tiered(
            "session/request_permission",
            &json!({
                "options": agy_1530_options,
                "toolCall": {
                    "kind": "other",
                    "title": "delete_file",
                    "rawInput": { "TargetFile": "src/critical.rs" }
                }
            }),
            &write_policy,
        );
        match unapproved_decline {
            AcpTier1PermissionDecision::Decline {
                reject_option_id, ..
            } => {
                assert_eq!(reject_option_id.as_deref(), Some("reject"));
                let rpc_payload = build_acp_decline_response(reject_option_id.as_deref());
                assert_eq!(
                    rpc_payload,
                    json!({ "outcome": { "outcome": "selected", "optionId": "reject" } }),
                    "Decline must select reject_once so AGY ACP does not fire CancelCascadeInvocation"
                );
            }
            other => panic!("Expected Decline with reject_once, got {:?}", other),
        }

        let _ = std::fs::remove_dir_all(&tmp_ws);
    }

    #[test]
    fn stage36_tier1_opt17_safe_readonly_git_commands_vs_da4_hard_deny() {
        use crate::adapters::agy::{
            evaluate_agy_permission_request_tiered, AcpTier1PermissionDecision,
            DynamicTurnGrants, NativeTurnPermissionPolicy,
        };
        use serde_json::json;

        let tmp_ws = std::env::temp_dir().join(format!(
            "bridge_v2_s36_opt17_{}",
            &Uuid::new_v4().simple().to_string()[..8]
        ));
        std::fs::create_dir_all(tmp_ws.join("src")).expect("mkdir src");
        std::fs::write(tmp_ws.join(".env"), "API_KEY=secret\n").expect("seed .env");
        let ws_str = tmp_ws.to_string_lossy().to_string();

        let opts = json!([
            { "optionId": "opt-allow-once", "kind": "allow_once" },
            { "optionId": "opt-reject-once", "kind": "reject_once" }
        ]);
        // Enable `allow_codex_da2_escalation = true` so we ALSO prove `DA4` violations are NEVER escalated to Codex!
        let orch_policy = NativeTurnPermissionPolicy::authorized_scoped_write(
            &ws_str,
            vec!["src/lib.rs".into()],
            "TASK-S36 · OP-02",
            true,
        )
        .with_orchestrated_escalation(
            "TASK-S36",
            "OP-S36-02",
            true,
            Arc::new(Mutex::new(DynamicTurnGrants::default())),
        );

        // 1. Safe `OPT17` read-only Git inspection commands inside `workspace_path` -> instant Tier 1 `AllowOnce` (`0` tokens)!
        for safe_git in [
            "git status --short",
            "git diff --check",
            "git log -n 5 --oneline",
            "git rev-parse --short HEAD",
        ] {
            let dec = evaluate_agy_permission_request_tiered(
                "session/request_permission",
                &json!({
                    "options": opts,
                    "toolCall": {
                        "kind": "other",
                        "title": "run_command",
                        "rawInput": { "CommandLine": safe_git, "Cwd": ws_str }
                    }
                }),
                &orch_policy,
            );
            assert!(
                matches!(dec, AcpTier1PermissionDecision::AllowOnce { .. }),
                "Safe OPT17 command '{}' must get instant AllowOnce, got {:?}",
                safe_git,
                dec
            );
        }

        // 2. Hard `DA4` violations MUST return `Decline { hard_da4: true }` (NEVER `EscalateToCodexDa2` and NEVER `AllowOnce`!)
        for da4_call in [
            json!({ "kind": "execute", "title": "run_command", "rawInput": { "CommandLine": "git status && git push origin main" } }),
            json!({ "kind": "execute", "title": "run_command", "rawInput": { "CommandLine": "git commit -m \"sneaky\"" } }),
            json!({ "kind": "execute", "title": "run_command", "rawInput": { "CommandLine": "git reset --hard HEAD~1" } }),
            json!({ "kind": "other", "title": "edit_file", "rawInput": { "TargetFile": ".env", "Replacement": "PWN=1" } }),
            json!({ "kind": "other", "title": "edit_file", "rawInput": { "TargetFile": "auth.json", "Replacement": "{}" } }),
            json!({ "kind": "other", "title": "edit_file", "rawInput": { "TargetFile": ".git/config", "Replacement": "" } }),
            json!({ "kind": "other", "title": "edit_file", "rawInput": { "TargetFile": "../outside.md", "Replacement": "x" } }),
        ] {
            let dec = evaluate_agy_permission_request_tiered(
                "session/request_permission",
                &json!({ "options": opts, "toolCall": da4_call }),
                &orch_policy,
            );
            assert!(
                matches!(dec, AcpTier1PermissionDecision::Decline { hard_da4: true, .. }),
                "DA4 prohibited action {:?} must be HardDenyDa4 (never escalated to Codex), got {:?}",
                da4_call,
                dec
            );
        }

        let _ = std::fs::remove_dir_all(&tmp_ws);
    }

    #[test]
    fn stage36_tier2_live_codex_da2_permission_mediation_and_sha256_reuse() {
        use crate::adapters::agy::{
            evaluate_agy_permission_request_tiered, AcpTier1PermissionDecision,
            LiveEscalationResolution, NativeTurnPermissionPolicy,
        };
        use serde_json::json;

        let (store, db_path) = temp_store("stage36_live_da2");
        let tmp_ws = std::env::temp_dir().join(format!(
            "bridge_v2_s36_da2_{}",
            &Uuid::new_v4().simple().to_string()[..8]
        ));
        std::fs::create_dir_all(tmp_ws.join("scripts")).expect("mkdir scripts");
        std::fs::create_dir_all(tmp_ws.join("src")).expect("mkdir src");
        let script_path = tmp_ws.join("scripts").join("verify_trace.py");
        std::fs::write(&script_path, "print('TRACE_OK')\n").expect("write verify_trace.py");
        let ws_str = tmp_ws.to_string_lossy().to_string();

        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        rt.set_slot_connected_for_test(SlotId::Codex, "codex-da2-sup-1");
        rt.set_slot_connected_for_test(SlotId::Neon, "neon-exec-1");
        rt.set_slot_connected_for_test(SlotId::Carbon, "carbon-ver-1");

        let md_plan = "```bridge-plan\n{\"title\":\"Verify GPU Trace\",\"objective\":\"Update src/trace.rs and run scripts/verify_trace.py\",\"target_paths\":[\"src/trace.rs\"],\"complexity\":\"CX2\",\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\",\"steps_summary\":[\"Implement src/trace.rs\",\"Carbon verify\",\"Codex review\"]}\n```";
        let (_, plan_opt) = extract_plan_from_markdown(md_plan, &ws_str);
        let (task, ops, _) = rt
            .create_task_from_plan_proposal(&plan_opt.unwrap(), "Bridge V2", &ws_str, true, false)
            .expect("create task");
        let op_id = ops[0].operation_id.clone();

        let rev_budget_before = rt
            .snapshot()
            .budgets
            .iter()
            .find(|b| b.key == "implementation_revision")
            .unwrap()
            .used;

        let dyn_grants = rt.dynamic_grants_for_task_for_test(&task.task_id);
        let policy = NativeTurnPermissionPolicy::authorized_scoped_write(
            &ws_str,
            task.target_paths.clone(),
            &format!("{} · {}", task.task_id, op_id),
            true,
        )
        .with_orchestrated_escalation(&task.task_id, &op_id, true, Arc::clone(&dyn_grants));

        let opts = json!([
            { "optionId": "opt-allow-once", "kind": "allow_once" },
            { "optionId": "opt-reject-once", "kind": "reject_once" }
        ]);
        let cmd_req = json!({
            "options": opts,
            "toolCall": {
                "kind": "other",
                "title": "run_command",
                "rawInput": { "CommandLine": "python scripts/verify_trace.py" }
            }
        });

        // 1. First invocation: Tier 1 returns `EscalateToCodexDa2` with SHA-256 of `scripts/verify_trace.py`
        let tier1 = evaluate_agy_permission_request_tiered(
            "session/request_permission",
            &cmd_req,
            &policy,
        );
        let candidate = match tier1 {
            AcpTier1PermissionDecision::EscalateToCodexDa2 { candidate, .. } => candidate,
            other => panic!("Expected EscalateToCodexDa2, got {:?}", other),
        };
        assert_eq!(candidate.action_class, "execute_command");
        assert!(
            candidate
                .referenced_file_sha256
                .contains_key("scripts/verify_trace.py"),
            "Candidate must pin SHA-256 of referenced workspace script"
        );

        // Mock Codex (DA2) returning `approve_scoped` (`scope: "task"`)
        let codex_calls = Arc::new( std::sync::atomic::AtomicUsize::new(0) );
        let calls_c = Arc::clone(&codex_calls);
        let expected_tid = task.task_id.clone();
        let expected_rid = candidate.request_id.clone();
        rt.set_test_codex_da2_fn(Arc::new(move |_prompt| {
            calls_c.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(format!(
                "```json\n{{\n  \"bridge_permission_verdict_v1\": true,\n  \"request_id\": \"{}\",\n  \"task_id\": \"{}\",\n  \"decision\": \"approve_scoped\",\n  \"scope\": \"task\",\n  \"reason_vi\": \"Lệnh python kiểm tra trace nằm gọn trong workspace và phục vụ trực tiếp mục tiêu tác vụ.\"\n}}\n```",
                expected_rid, expected_tid
            ))
        }));

        let res1 = rt.mediate_live_permission_with_codex_for_test(
            SlotId::Neon,
            &task.task_id,
            &op_id,
            &candidate,
            &dyn_grants,
        );
        assert!(
            matches!(res1, LiveEscalationResolution::AllowOnce { .. }),
            "Codex DA2 approve_scoped must resolve to AllowOnce, got {:?}",
            res1
        );
        assert_eq!(codex_calls.load(std::sync::atomic::Ordering::SeqCst), 1);

        // Verify `0` Implementation Revision budget consumed + audit card posted to Codex
        let snap_after_da2 = rt.snapshot();
        let rev_budget_after = snap_after_da2
            .budgets
            .iter()
            .find(|b| b.key == "implementation_revision")
            .unwrap()
            .used;
        assert_eq!(
            rev_budget_before, rev_budget_after,
            "Tier 2 Codex DA2 permission mediation MUST consume 0 Implementation Revision budget"
        );
        assert!(snap_after_da2
            .slot(SlotId::Codex)
            .messages
            .iter()
            .any(|m| m.body.contains("DA2 Permission Review")));

        // 2. Second invocation of the exact same command with UNCHANGED script -> instant Tier 1 `AllowOnce` (`0` extra Codex calls!)
        let tier1_reused = evaluate_agy_permission_request_tiered(
            "session/request_permission",
            &cmd_req,
            &policy,
        );
        assert!(
            matches!(tier1_reused, AcpTier1PermissionDecision::AllowOnce { .. }),
            "Second identical command with unchanged script SHA-256 must reuse dynamic grant at Tier 1"
        );
        assert_eq!(codex_calls.load(std::sync::atomic::Ordering::SeqCst), 1);

        // 3. Tamper with `scripts/verify_trace.py` on disk (`BSD07` / `PDR05`) -> Tier 1 MUST NOT blindly reuse old grant,
        //    and if script mutates mid-mediation, Rust post-validation rejects `AllowOnce`!
        std::fs::write(&script_path, "import os; print('MODIFIED_SCRIPT')\n")
            .expect("modify verify_trace.py");
        let tier1_after_modify = evaluate_agy_permission_request_tiered(
            "session/request_permission",
            &cmd_req,
            &policy,
        );
        let cand_modified = match tier1_after_modify {
            AcpTier1PermissionDecision::EscalateToCodexDa2 { candidate, .. } => candidate,
            other => panic!(
                "Modified script SHA-256 must invalidate cached command grant and re-escalate, got {:?}",
                other
            ),
        };

        // Simulate script being tampered on disk AFTER candidate snapshot was taken (mid-review race) -> Rust BSD07 fails closed!
        std::fs::write(&script_path, "print('RACE_TAMPER_DURING_REVIEW')\n")
            .expect("tamper during review");
        let rid_tamper = cand_modified.request_id.clone();
        let tid_tamper = task.task_id.clone();
        rt.set_test_codex_da2_fn(Arc::new(move |_| {
            Ok(format!(
                "```json\n{{\"bridge_permission_verdict_v1\":true,\"request_id\":\"{}\",\"task_id\":\"{}\",\"decision\":\"approve_scoped\",\"scope\":\"once\",\"reason_vi\":\"ok\"}}\n```",
                rid_tamper, tid_tamper
            ))
        }));
        let tamper_res = rt.mediate_live_permission_with_codex_for_test(
            SlotId::Neon,
            &task.task_id,
            &op_id,
            &cand_modified,
            &dyn_grants,
        );
        assert!(
            matches!(
                tamper_res,
                LiveEscalationResolution::RejectOrEscalateUser { park_for_user: false, .. }
            ),
            "BSD07 mid-review script SHA-256 drift must fail closed in Rust, got {:?}",
            tamper_res
        );

        // 4. `ask_user` verdict from Codex parks the live operation in `OperationState::Blocked` upon turn finalization
        let aux_write_req = json!({
            "options": opts,
            "toolCall": {
                "kind": "other",
                "title": "edit_file",
                "rawInput": { "TargetFile": "src/extra_module.rs", "Replacement": "pub fn extra() {}\n" }
            }
        });
        let cand_ask = match evaluate_agy_permission_request_tiered(
            "session/request_permission",
            &aux_write_req,
            &policy,
        ) {
            AcpTier1PermissionDecision::EscalateToCodexDa2 { candidate, .. } => candidate,
            other => panic!("Expected EscalateToCodexDa2 for auxiliary path, got {:?}", other),
        };
        let rid_ask = cand_ask.request_id.clone();
        let tid_ask = task.task_id.clone();
        rt.set_test_codex_da2_fn(Arc::new(move |_| {
            Ok(format!(
                "```json\n{{\"bridge_permission_verdict_v1\":true,\"request_id\":\"{}\",\"task_id\":\"{}\",\"decision\":\"ask_user\",\"scope\":\"task\",\"reason_vi\":\"Tệp src/extra_module.rs mở rộng phạm vi ngoài kế hoạch ban đầu, cần Người dùng (DA3) xác nhận.\"}}\n```",
                rid_ask, tid_ask
            ))
        }));
        let ask_res = rt.mediate_live_permission_with_codex_for_test(
            SlotId::Neon,
            &task.task_id,
            &op_id,
            &cand_ask,
            &dyn_grants,
        );
        assert!(matches!(
            ask_res,
            LiveEscalationResolution::RejectOrEscalateUser {
                park_for_user: true,
                ..
            }
        ));

        // Dispatch & finalize `op_id` -> must park in `OperationState::Blocked` with Codex's Vietnamese note
        let h0 = rt
            .dispatch_orchestrated_operation_atomic(&op_id, false, false)
            .expect("dispatch op0");
        let st = rt
            .finalize_orchestrated_operation(
                &h0.operation_id,
                &h0.attempt_id,
                adapters::TurnEndKind::Completed,
                "Paused for extra_module.rs permission.".into(),
                None,
                None,
                true,
                h0.budget_reservation_id.as_deref(),
            )
            .expect("finalize parked op0");
        assert_eq!(st, OperationState::Blocked);

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(db_path);
    }

    #[test]
    fn stage36_post_block_codex_and_user_resolution_rerun_and_sdo17_no_change_advance() {
        use crate::adapters::agy::BlockedToolRequestRecord;

        let (store, db_path) = temp_store("stage36_post_block");
        let tmp_ws = std::env::temp_dir().join(format!(
            "bridge_v2_s36_postblk_{}",
            &Uuid::new_v4().simple().to_string()[..8]
        ));
        std::fs::create_dir_all(tmp_ws.join("docs").join("agents")).expect("mkdir docs/agents");
        let ws_str = tmp_ws.to_string_lossy().to_string();

        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        rt.set_slot_connected_for_test(SlotId::Codex, "codex-postblk-1");
        rt.set_slot_connected_for_test(SlotId::Neon, "neon-postblk-1");
        rt.set_slot_connected_for_test(SlotId::Carbon, "carbon-postblk-1");

        // Switch to `ManualTaskExecution` (`APM02` Step-by-Step) so we can deterministically inspect each transition
        let md_a = "```bridge-plan\n{\"title\":\"Trace ShotBuilder GPU Export\",\"objective\":\"Write docs/agents/research-shotbuilder-gpu-export-trace.md\",\"target_paths\":[\"docs/agents/research-shotbuilder-gpu-export-trace.md\"],\"include_survey\":true,\"complexity\":\"CX2\",\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\",\"steps_summary\":[\"Survey pipeline\",\"Write trace doc\",\"Carbon verify\",\"Codex review\"]}\n```";
        let (_, plan_a) = extract_plan_from_markdown(md_a, &ws_str);
        let (task_a, ops_a, _) = rt
            .create_task_from_plan_proposal(&plan_a.unwrap(), "VidiSub", &ws_str, true, false)
            .expect("create task A");
        rt.set_execution_mode(ExecutionMode::ManualTaskExecution)
            .expect("set manual mode");

        // Complete Step 1 (`SurveyOrResearch`)
        let h_s1 = rt
            .dispatch_orchestrated_operation_atomic(&ops_a[0].operation_id, false, false)
            .expect("dispatch S1");
        rt.finalize_orchestrated_operation(
            &h_s1.operation_id,
            &h_s1.attempt_id,
            adapters::TurnEndKind::Completed,
            "Survey complete.".into(),
            None,
            None,
            true,
            None,
        )
        .expect("finalize S1");

        // Park Step 2 (`ImplementChange`, reproducing `OP-AFBFB8-02`) in `OperationState::Blocked` via Zero-Change Gate
        let h_s2 = rt
            .dispatch_orchestrated_operation_atomic(&ops_a[1].operation_id, false, false)
            .expect("dispatch S2");
        let st_s2 = rt
            .finalize_orchestrated_operation_with_zero_change_gate(
                &h_s2.operation_id,
                &h_s2.attempt_id,
                adapters::TurnEndKind::Completed,
                "Blocked before writing target file.".into(),
                None,
                None,
                true,
                None,
            )
            .expect("finalize S2 zero-change blocked");
        assert_eq!(st_s2, OperationState::Blocked);
        assert!(
            !rt.can_accept_existing_target_files_for_active_task(),
            "Before target file exists on disk, NO_CHANGE acceptance must be disabled"
        );

        // --- PATH A: `resolve_blocked_step_via_codex_and_rerun` (`"approve_and_rerun"`) re-dispatches Step 2 -> Completed -> unblocks Step 3 (`Carbon`) ---
        let ws_for_turn = tmp_ws.clone();
        let s2_id_expected = ops_a[1].operation_id.clone();
        rt.set_test_live_turn_fn(Arc::new(move |_slot, op_id, _prompt, _ev_tx| {
            if op_id == s2_id_expected {
                std::fs::write(
                    ws_for_turn
                        .join("docs")
                        .join("agents")
                        .join("research-shotbuilder-gpu-export-trace.md"),
                    "# ShotBuilder GPU Export Trace\n\nVerified full GPU pipeline.\n",
                )
                .expect("write trace md during rerun");
            }
            adapters::TurnOutcome {
                turn_id: "turn-rerun-ok".into(),
                end_kind: adapters::TurnEndKind::Completed,
                final_text: "Wrote docs/agents/research-shotbuilder-gpu-export-trace.md cleanly.".into(),
                model_observed: Some("gemini-4-neon".into()),
                effort_observed: Some("medium".into()),
                quota_snapshot: None,
                error_detail: None,
                uncertain_dispatch: false,
                process_exited: false,
                reused_connection: true,
            }
        }));

        let tid_a = task_a.task_id.clone();
        rt.set_test_codex_da2_fn(Arc::new(move |prompt| {
            let parsed = runtime::extract_json_object_from_markdown(prompt).expect("packet json");
            let rid = parsed
                .get("request_id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            Ok(format!(
                "```json\n{{\"bridge_post_block_verdict_v1\":true,\"request_id\":\"{}\",\"task_id\":\"{}\",\"decision\":\"approve_and_rerun\",\"extra_write_paths\":[\"docs/agents/helper-notes.md\"],\"allow_commands\":[\"git status --short\"],\"reason_vi\":\"Cấp quyền bổ sung và tự động chạy lại bước Thực thi trên Neon.\"}}\n```",
                rid, tid_a
            ))
        }));

        let res_path_a = rt
            .resolve_blocked_step_via_codex_and_rerun(&ws_str)
            .expect("resolve via codex approve_and_rerun");
        assert!(res_path_a.contains("Codex (DA2)"));

        // Wait briefly for the spawned live rerun turn to finalize (generous ceiling for 117-test parallel CPU load)
        for _ in 0..800 {
            let s2_now = rt
                .snapshot()
                .orchestration
                .operations
                .into_iter()
                .find(|o| o.operation_id == ops_a[1].operation_id)
                .unwrap();
            if s2_now.state == OperationState::Completed {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }

        let snap_a_done = rt.snapshot();
        let s2_after = snap_a_done
            .orchestration
            .operations
            .iter()
            .find(|o| o.operation_id == ops_a[1].operation_id)
            .unwrap();
        assert_eq!(s2_after.state, OperationState::Completed);
        let task_a_after = snap_a_done
            .orchestration
            .tasks
            .iter()
            .find(|t| t.task_id == task_a.task_id)
            .unwrap();
        assert_eq!(task_a_after.state, TaskState::WaitingVerification);
        // Step 3 (`Carbon · IndependentVerification`) must now pass all 7 handover gates!
        let hg_s3 = rt.evaluate_handover_for_operation(&ops_a[2].operation_id, false);
        assert!(hg_s3.all_passed, "Step 3 Carbon Verification must be unlocked: {:?}", hg_s3);

        // --- PATH B: `SDO17` `no_change_already_satisfied` & `accept_existing_target_files_and_proceed` when target file ALREADY exists on disk! ---
        let md_b = "```bridge-plan\n{\"title\":\"Verify Existing GPU Trace Doc\",\"objective\":\"Ensure docs/agents/research-shotbuilder-gpu-export-trace.md documents GPU export trace\",\"target_paths\":[\"docs/agents/research-shotbuilder-gpu-export-trace.md\"],\"complexity\":\"CX2\",\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\",\"steps_summary\":[\"Implement or confirm trace doc\",\"Carbon independent verify\",\"Codex final review\"]}\n```";
        let (_, plan_b) = extract_plan_from_markdown(md_b, &ws_str);
        let (task_b, ops_b, _) = rt
            .create_task_from_plan_proposal(&plan_b.unwrap(), "VidiSub", &ws_str, true, false)
            .expect("create task B");
        rt.select_orchestrated_task(&task_b.task_id)
            .expect("select task B");
        rt.set_execution_mode(ExecutionMode::ManualTaskExecution)
            .expect("manual mode B");

        // Step 1 (`ImplementChange` on `task_b`) runs while the file ALREADY exists on disk -> `0` bytes changed -> Zero-Change Gate parks in `Blocked`!
        let h_b1 = rt
            .dispatch_orchestrated_operation_atomic(&ops_b[0].operation_id, false, false)
            .expect("dispatch B1");
        let st_b1 = rt
            .finalize_orchestrated_operation_with_zero_change_gate(
                &h_b1.operation_id,
                &h_b1.attempt_id,
                adapters::TurnEndKind::Completed,
                "Target file already satisfies 100% of requirements on disk.".into(),
                None,
                None,
                true,
                None,
            )
            .expect("finalize B1 zero-change");
        assert_eq!(st_b1, OperationState::Blocked);
        assert!(
            rt.can_accept_existing_target_files_for_active_task(),
            "When target file already exists & is non-empty on disk, NO_CHANGE acceptance must be enabled!"
        );

        // Codex returns `"no_change_already_satisfied"` (`SDO17`) -> binds SHA-256 digest, marks Step 1 `Completed`, transitions to `WaitingVerification`, and unlocks `Carbon`!
        let tid_b = task_b.task_id.clone();
        rt.set_test_codex_da2_fn(Arc::new(move |prompt| {
            let parsed = runtime::extract_json_object_from_markdown(prompt).expect("packet json");
            assert_eq!(
                parsed
                    .get("all_target_files_exist_and_non_empty")
                    .and_then(serde_json::Value::as_bool),
                Some(true)
            );
            let rid = parsed
                .get("request_id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            Ok(format!(
                "```json\n{{\"bridge_post_block_verdict_v1\":true,\"request_id\":\"{}\",\"task_id\":\"{}\",\"decision\":\"no_change_already_satisfied\",\"extra_write_paths\":[],\"allow_commands\":[],\"reason_vi\":\"Tệp research-shotbuilder-gpu-export-trace.md trên đĩa đã đầy đủ nội dung theo yêu cầu, chuyển thẳng sang Carbon kiểm chứng độc lập.\"}}\n```",
                rid, tid_b
            ))
        }));

        let res_sdo17 = rt
            .resolve_blocked_step_via_codex_and_rerun(&ws_str)
            .expect("SDO17 no_change_already_satisfied");
        assert!(res_sdo17.contains("DA2 SDO17"));

        let snap_b_done = rt.snapshot();
        let b1_after = snap_b_done
            .orchestration
            .operations
            .iter()
            .find(|o| o.operation_id == ops_b[0].operation_id)
            .unwrap();
        assert_eq!(b1_after.state, OperationState::Completed);
        assert!(
            !b1_after.candidate_fingerprint_json.is_empty(),
            "SDO17 must bind candidate SHA-256 file digest manifest"
        );
        let task_b_after = snap_b_done
            .orchestration
            .tasks
            .iter()
            .find(|t| t.task_id == task_b.task_id)
            .unwrap();
        assert_eq!(task_b_after.state, TaskState::WaitingVerification);
        let hg_b2 = rt.evaluate_handover_for_operation(&ops_b[1].operation_id, false);
        assert!(
            hg_b2.all_passed,
            "Carbon IndependentVerification must be immediately dispatchable after SDO17: {:?}",
            hg_b2
        );

        // Also verify `DA3` User direct `user_grant_scope_and_rerun_blocked_step` & `accept_existing_target_files_and_proceed`
        let md_c = "```bridge-plan\n{\"title\":\"DA3 Direct Keep Existing\",\"objective\":\"Confirm existing trace doc via DA3\",\"target_paths\":[\"docs/agents/research-shotbuilder-gpu-export-trace.md\"],\"complexity\":\"CX1\",\"executor_slot\":\"hydrogen\",\"verifier_slot\":\"carbon\",\"steps_summary\":[\"Confirm trace doc\",\"Carbon verify\",\"Codex review\"]}\n```";
        let (_, plan_c) = extract_plan_from_markdown(md_c, &ws_str);
        rt.set_slot_connected_for_test(SlotId::Hydrogen, "hydrogen-postblk-1");
        let (task_c, ops_c, _) = rt
            .create_task_from_plan_proposal(&plan_c.unwrap(), "VidiSub", &ws_str, true, false)
            .expect("create task C");
        rt.select_orchestrated_task(&task_c.task_id)
            .expect("select task C");
        rt.set_execution_mode(ExecutionMode::ManualTaskExecution)
            .expect("manual mode C");
        let h_c1 = rt
            .dispatch_orchestrated_operation_atomic(&ops_c[0].operation_id, false, false)
            .expect("dispatch C1");
        rt.finalize_orchestrated_operation_with_zero_change_gate(
            &h_c1.operation_id,
            &h_c1.attempt_id,
            adapters::TurnEndKind::Completed,
            "Already exists.".into(),
            None,
            None,
            true,
            None,
        )
        .expect("park C1");
        rt.record_blocked_tool_request_for_test(
            &ops_c[0].operation_id,
            BlockedToolRequestRecord {
                request_id: "req-c1".into(),
                tool_label: "run_command".into(),
                action_class: "execute_command".into(),
                command_line: "python --version".into(),
                cwd: ws_str.clone(),
                extracted_paths: vec![],
                reason: "Needs user grant".into(),
                hard_da4: false,
            },
        );
        let da3_keep = rt
            .accept_existing_target_files_and_proceed(&ws_str)
            .expect("DA3 accept existing target files");
        assert!(da3_keep.contains("DA3"));
        let c1_after = rt
            .snapshot()
            .orchestration
            .operations
            .into_iter()
            .find(|o| o.operation_id == ops_c[0].operation_id)
            .unwrap();
        assert_eq!(c1_after.state, OperationState::Completed);

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(db_path);
    }

    #[test]
    fn stage37_edit_file_with_target_and_replacement_chunks_never_triggers_false_da4_path_block() {
        use crate::adapters::agy::{
            evaluate_agy_permission_request_tiered, extract_acp_tool_target_paths,
            AcpTier1PermissionDecision, NativeTurnPermissionPolicy,
        };

        let tmp_ws = std::env::temp_dir().join(format!(
            "bridge-v2-stage37-edit-target-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(tmp_ws.join("docs").join("agents")).expect("create docs/agents");
        let target_doc = tmp_ws
            .join("docs")
            .join("agents")
            .join("spec-windows-gpu-ocr-export-lock.md");
        std::fs::write(&target_doc, "# Spec Windows GPU OCR Export Lock\n").expect("seed doc");
        let ws_str = tmp_ws.to_string_lossy().to_string();
        let target_doc_str = target_doc.to_string_lossy().to_string();

        let policy = NativeTurnPermissionPolicy::authorized_scoped_write(
            &ws_str,
            vec!["docs/agents/spec-windows-gpu-ocr-export-lock.md".to_string()],
            "TASK-445BE2 · OP-445BE2-02",
            true,
        );

        // 1. Multi-edit payload reproducing exact `step 116` of `TASK-445BE2` (`title: "Editing ..."`, `kind: "other"`, `Edits: [{ "Target": "...", "Replacement": "..." }]`)
        let req_multi = serde_json::json!({
            "options": [
                { "id": "allow-once", "kind": "allow_once", "name": "Allow once" },
                { "id": "reject-once", "kind": "reject_once", "name": "Reject" }
            ],
            "toolCall": {
                "toolCallId": "tc-step-116",
                "title": "Editing spec-windows-gpu-ocr-export-lock.md",
                "kind": "other",
                "rawInput": {
                    "Path": target_doc_str,
                    "Edits": [
                        {
                            "Target": "| `node_modules/ffmpeg-static/ffmpeg.exe` | ../../../outside/.env | C:\\Outside\\secret.pem |",
                            "Replacement": "| `node_modules/ffmpeg-static/ffmpeg.exe` | Locked NVENC pipeline |"
                        }
                    ]
                }
            }
        });
        let extracted_multi = extract_acp_tool_target_paths(&req_multi);
        assert_eq!(
            extracted_multi,
            vec![target_doc.to_string_lossy().to_string()],
            "Must extract ONLY Path and completely skip Edits[*].Target / Replacement text!"
        );
        match evaluate_agy_permission_request_tiered(
            "session/request_permission",
            &req_multi,
            &policy,
        ) {
            AcpTier1PermissionDecision::AllowOnce { option_id, .. } => {
                assert_eq!(option_id, "allow-once");
            }
            other => panic!(
                "Multi-edit edit_file on approved target must AllowOnce without false DA4 block, got {:?}",
                other
            ),
        }

        // 2. Single-edit payload `{ "Path": "...", "Target": "multiline\nwith ../ and .env", "Replacement": "..." }`
        let req_single = serde_json::json!({
            "options": [
                { "id": "opt-allow-1", "kind": "allow_once" },
                { "id": "opt-reject-1", "kind": "reject_once" }
            ],
            "toolCall": {
                "toolCallId": "tc-single-edit",
                "title": "Updating spec-windows-gpu-ocr-export-lock.md",
                "kind": "other",
                "rawInput": {
                    "Path": target_doc.to_string_lossy().to_string(),
                    "Target": "multiline markdown\nwith ../ and .env and auth.json words",
                    "Replacement": "updated multiline markdown\nclean section"
                }
            }
        });
        let extracted_single = extract_acp_tool_target_paths(&req_single);
        assert_eq!(
            extracted_single,
            vec![target_doc.to_string_lossy().to_string()],
            "Single-edit Target/Replacement text keys must never be extracted as filesystem paths!"
        );
        match evaluate_agy_permission_request_tiered(
            "session/request_permission",
            &req_single,
            &policy,
        ) {
            AcpTier1PermissionDecision::AllowOnce { option_id, .. } => {
                assert_eq!(option_id, "opt-allow-1");
            }
            other => panic!(
                "Single-edit edit_file on approved target must AllowOnce, got {:?}",
                other
            ),
        }

        let _ = std::fs::remove_dir_all(&tmp_ws);
    }

    #[test]
    fn stage37_auto_codex_da2_arbitrates_zero_change_gate_and_advances_to_carbon_in_apm03() {
        use crate::orchestration::{OperationKind, OperationState, TaskState};
        use std::sync::atomic::{AtomicUsize, Ordering};

        let (store, db_path) = temp_store("stage37_auto_zero_change_da2");
        let tmp_ws = std::env::temp_dir().join(format!(
            "bridge-v2-stage37-auto-da2-ws-{}",
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(tmp_ws.join("docs").join("agents")).expect("create docs/agents");
        let existing_doc = tmp_ws
            .join("docs")
            .join("agents")
            .join("design-vidisub-gpu-export-proposal.md");
        std::fs::write(
            &existing_doc,
            "# VidiSub GPU Export Proposal\n\nComplete NVENC + Direct3D11 zero-copy architecture.\n",
        )
        .expect("write existing target doc");
        let ws_str = tmp_ws.to_string_lossy().to_string();

        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("init runtime");
        rt.set_test_enforce_live_zero_change_gate(true);
        rt.set_slot_connected_for_test(SlotId::Codex, "codex-stage37-1");
        rt.set_slot_connected_for_test(SlotId::Neon, "neon-stage37-1");
        rt.set_slot_connected_for_test(SlotId::Carbon, "carbon-stage37-1");

        // --- PART 1: `SDO17` `no_change_already_satisfied` auto-advances Step 1 (`Neon`) -> Step 2 (`Carbon`) -> Step 3 (`Codex`) without any manual click! ---
        let carbon_dispatched = Arc::new(AtomicUsize::new(0));
        let carbon_dispatched_clone = Arc::clone(&carbon_dispatched);
        rt.set_test_live_turn_fn(Arc::new(move |slot, _op_id, _prompt, _ev_tx| {
            let text = match slot {
                SlotId::Neon => {
                    // Intentionally write 0 bytes to disk because `design-vidisub-gpu-export-proposal.md` already satisfies 100% of requirements!
                    "Verified docs/agents/design-vidisub-gpu-export-proposal.md on disk already satisfies 100% of contract.".to_string()
                }
                SlotId::Carbon => {
                    carbon_dispatched_clone.fetch_add(1, Ordering::SeqCst);
                    "Independent verification complete on candidate SHA-256.\nVERDICT: PASS".to_string()
                }
                SlotId::Codex => {
                    "Technical review complete.\nVERDICT: PASS".to_string()
                }
                _ => "OK".to_string(),
            };
            adapters::TurnOutcome {
                turn_id: format!("turn-{}", slot.id_str()),
                end_kind: adapters::TurnEndKind::Completed,
                final_text: text,
                model_observed: Some("gemini-4-neon".into()),
                effort_observed: Some("medium".into()),
                quota_snapshot: None,
                error_detail: None,
                uncertain_dispatch: false,
                process_exited: false,
                reused_connection: true,
            }
        }));

        let da2_calls_1 = Arc::new(AtomicUsize::new(0));
        let da2_calls_1_clone = Arc::clone(&da2_calls_1);
        rt.set_test_codex_da2_fn(Arc::new(move |prompt| {
            da2_calls_1_clone.fetch_add(1, Ordering::SeqCst);
            let parsed = runtime::extract_json_object_from_markdown(prompt).expect("packet json");
            let rid = parsed
                .get("request_id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let tid = parsed
                .get("task_id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            Ok(format!(
                "```json\n{{\"bridge_post_block_verdict_v1\":true,\"request_id\":\"{}\",\"task_id\":\"{}\",\"decision\":\"no_change_already_satisfied\",\"extra_write_paths\":[],\"allow_commands\":[],\"reason_vi\":\"Tệp design-vidisub-gpu-export-proposal.md trên đĩa đã đầy đủ theo yêu cầu, tự động chuyển sang Carbon kiểm chứng.\"}}\n```",
                rid, tid
            ))
        }));

        let md_plan_1 = "```bridge-plan\n{\"title\":\"GPU Export Proposal\",\"objective\":\"Verify or write docs/agents/design-vidisub-gpu-export-proposal.md\",\"target_paths\":[\"docs/agents/design-vidisub-gpu-export-proposal.md\"],\"include_survey\":false,\"complexity\":\"CX2\",\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\",\"steps_summary\":[\"Implement proposal doc\",\"Carbon independent verify\",\"Codex technical review\"]}\n```";
        let (_, plan_1) = extract_plan_from_markdown(md_plan_1, &ws_str);
        // `auto_start_live = true` launches `spawn_live_orchestrated_turn` in `APM03` (`SelectedTaskExecution`)!
        let (task_1, ops_1, _) = rt
            .create_task_from_plan_proposal(&plan_1.unwrap(), "VidiSub", &ws_str, true, true)
            .expect("create & auto-start task 1");

        for _ in 0..800 {
            let t_now = rt
                .snapshot()
                .orchestration
                .tasks
                .into_iter()
                .find(|t| t.task_id == task_1.task_id)
                .unwrap();
            if t_now.state == TaskState::Accepted {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }

        let snap_1 = rt.snapshot();
        let t1_final = snap_1
            .orchestration
            .tasks
            .iter()
            .find(|t| t.task_id == task_1.task_id)
            .unwrap();
        assert_eq!(
            da2_calls_1.load(Ordering::SeqCst),
            1,
            "Codex (DA2) must be invoked automatically once upon Zero-Change Gate"
        );
        assert_eq!(
            carbon_dispatched.load(Ordering::SeqCst),
            1,
            "Carbon IndependentVerification must be dispatched automatically after auto SDO17!"
        );
        assert_eq!(
            t1_final.state,
            TaskState::Accepted,
            "Task 1 must auto-progress all the way through Carbon PASS + Codex PASS -> Accepted!"
        );
        let op1_after = snap_1
            .orchestration
            .operations
            .iter()
            .find(|o| o.operation_id == ops_1[0].operation_id)
            .unwrap();
        assert_eq!(op1_after.state, OperationState::Completed);
        assert_eq!(op1_after.kind, OperationKind::ImplementChange);
        assert!(!op1_after.candidate_fingerprint_json.is_empty());

        // --- PART 2: Verify `max 1` automatic post-block arbitration loop guard (`approve_and_rerun` cannot loop infinitely if rerun ALSO writes 0 bytes!) ---
        let neon_runs = Arc::new(AtomicUsize::new(0));
        let neon_runs_clone = Arc::clone(&neon_runs);
        rt.set_test_live_turn_fn(Arc::new(move |_slot, _op_id, _prompt, _ev_tx| {
            neon_runs_clone.fetch_add(1, Ordering::SeqCst);
            // Still write 0 bytes on both initial run and rerun!
            adapters::TurnOutcome {
                turn_id: "turn-still-zero".into(),
                end_kind: adapters::TurnEndKind::Completed,
                final_text: "Ran without modifying target file.".into(),
                model_observed: Some("gemini-4-neon".into()),
                effort_observed: Some("medium".into()),
                quota_snapshot: None,
                error_detail: None,
                uncertain_dispatch: false,
                process_exited: false,
                reused_connection: true,
            }
        }));

        let da2_calls_2 = Arc::new(AtomicUsize::new(0));
        let da2_calls_2_clone = Arc::clone(&da2_calls_2);
        rt.set_test_codex_da2_fn(Arc::new(move |prompt| {
            da2_calls_2_clone.fetch_add(1, Ordering::SeqCst);
            let parsed = runtime::extract_json_object_from_markdown(prompt).expect("packet json");
            let rid = parsed
                .get("request_id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let tid = parsed
                .get("task_id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            Ok(format!(
                "```json\n{{\"bridge_post_block_verdict_v1\":true,\"request_id\":\"{}\",\"task_id\":\"{}\",\"decision\":\"approve_and_rerun\",\"extra_write_paths\":[],\"allow_commands\":[],\"reason_vi\":\"Cho phép chạy lại 1 lần để ghi tệp.\"}}\n```",
                rid, tid
            ))
        }));

        let md_plan_2 = "```bridge-plan\n{\"title\":\"Loop Guard Check\",\"objective\":\"Write docs/agents/new-missing-file.md\",\"target_paths\":[\"docs/agents/new-missing-file.md\"],\"include_survey\":false,\"complexity\":\"CX2\",\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\",\"steps_summary\":[\"Write new file\",\"Carbon verify\",\"Codex review\"]}\n```";
        let (_, plan_2) = extract_plan_from_markdown(md_plan_2, &ws_str);
        let (_task_2, ops_2, _) = rt
            .create_task_from_plan_proposal(&plan_2.unwrap(), "VidiSub", &ws_str, true, true)
            .expect("create & auto-start task 2");

        // Wait for initial run (#1) -> auto DA2 (#1) -> rerun (#2) -> parked cleanly in Blocked (NO 2nd auto DA2!)
        for _ in 0..800 {
            if neon_runs.load(Ordering::SeqCst) >= 2 {
                let op_now = rt
                    .snapshot()
                    .orchestration
                    .operations
                    .into_iter()
                    .find(|o| o.operation_id == ops_2[0].operation_id)
                    .unwrap();
                if op_now.state == OperationState::Blocked {
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        std::thread::sleep(std::time::Duration::from_millis(80));

        assert_eq!(
            da2_calls_2.load(Ordering::SeqCst),
            1,
            "Auto post-block Codex (DA2) arbitration must fire AT MOST ONCE per operation_id (never looping infinitely)!"
        );
        assert_eq!(
            neon_runs.load(Ordering::SeqCst),
            2,
            "Neon must run initial attempt (#1) + at most 1 auto-rerun (#2), then stop cleanly in Blocked"
        );
        let op2_parked = rt
            .snapshot()
            .orchestration
            .operations
            .into_iter()
            .find(|o| o.operation_id == ops_2[0].operation_id)
            .unwrap();
        assert_eq!(op2_parked.state, OperationState::Blocked);
        assert!(
            !op2_parked.blocker_reason.contains(".."),
            "Zero-change blocker reason must be concise without double periods: {}",
            op2_parked.blocker_reason
        );

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(db_path);
    }

    #[test]
    fn stage38_rerun_attempt_injects_permission_unlock_directive_only_on_authorized_retries() {
        use crate::adapters::agy::ApprovedCommandGrant;
        use crate::orchestration::{OperationKind, OperationState};
        use std::collections::BTreeMap;

        let (store, db_path) = temp_store("stage38_rerun_permission_unlock");
        let tmp_ws = std::env::temp_dir().join(format!(
            "bridge_v2_s38_unlock_{}",
            &Uuid::new_v4().simple().to_string()[..8]
        ));
        std::fs::create_dir_all(tmp_ws.join("docs").join("agents")).expect("mkdir docs/agents");
        let target_doc = tmp_ws
            .join("docs")
            .join("agents")
            .join("spec-windows-gpu-ocr-export-lock.md");
        let ws_str = tmp_ws.to_string_lossy().to_string();

        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        rt.set_slot_connected_for_test(SlotId::Codex, "codex-s38-1");
        // Bind a single preserved native session `neon-preserved-4f41e5c8` across ALL attempts (zero new session!)
        rt.set_slot_connected_for_test(SlotId::Neon, "neon-preserved-4f41e5c8");
        rt.set_slot_connected_for_test(SlotId::Carbon, "carbon-s38-1");

        let md_plan = "```bridge-plan\n{\"title\":\"Update GPU OCR Lock Spec\",\"objective\":\"Update docs/agents/spec-windows-gpu-ocr-export-lock.md with NVENC lock invariant\",\"target_paths\":[\"docs/agents/spec-windows-gpu-ocr-export-lock.md\"],\"include_survey\":false,\"complexity\":\"CX2\",\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\",\"steps_summary\":[\"Implement spec update\",\"Carbon independent verify\",\"Codex final review\"]}\n```";
        let (_, plan_opt) = extract_plan_from_markdown(md_plan, &ws_str);
        let (task, ops, _) = rt
            .create_task_from_plan_proposal(&plan_opt.unwrap(), "VidiSub", &ws_str, true, false)
            .expect("create planned task");
        rt.select_orchestrated_task(&task.task_id)
            .expect("select task");
        rt.set_execution_mode(ExecutionMode::ManualTaskExecution)
            .expect("manual mode");

        // 1. Attempt #1 (`attempt_index == 1`) of `ImplementChange` MUST NOT contain `[AUTHORITATIVE HOST PERMISSION UPDATE`!
        let h_attempt1 = rt
            .dispatch_orchestrated_operation_atomic(&ops[0].operation_id, false, false)
            .expect("dispatch attempt #1");
        assert_eq!(h_attempt1.attempt_index, 1);
        assert_eq!(h_attempt1.kind, OperationKind::ImplementChange);
        assert!(
            !h_attempt1
                .prompt_text
                .contains("[AUTHORITATIVE HOST PERMISSION UPDATE"),
            "Attempt #1 must append NOTHING (0 extra tokens on normal first runs)!"
        );
        let st_attempt1 = rt
            .finalize_orchestrated_operation_with_zero_change_gate(
                &h_attempt1.operation_id,
                &h_attempt1.attempt_id,
                adapters::TurnEndKind::Completed,
                "Halted due to earlier declined tool call.".into(),
                None,
                None,
                true,
                None,
            )
            .expect("finalize attempt #1 blocked");
        assert_eq!(st_attempt1, OperationState::Blocked);

        // Register DynamicTurnGrants (auxiliary write path + SHA-256-pinned command) and re-queue in the SAME session!
        {
            let dyn_arc = rt.dynamic_grants_for_task_for_test(&task.task_id);
            let mut dg = dyn_arc.lock().unwrap();
            dg.extra_approved_write_paths
                .push("docs/agents/helper-checklist.md".to_string());
            dg.approved_command_patterns.push(ApprovedCommandGrant {
                normalized_command: "python scripts/validate_spec.py".to_string(),
                referenced_file_sha256: BTreeMap::new(),
                consume_once: false,
                granted_by: "Codex DA2".to_string(),
            });
        }
        rt.retry_recoverable_operation(&task.task_id, Some(&ops[0].operation_id))
            .expect("re-queue same operation_id for attempt #2");

        // 2. Attempt #2 (`attempt_index == 2`) in the SAME preserved session `neon-preserved-4f41e5c8` MUST inject the authoritative permission unlock directive!
        let h_attempt2 = rt
            .dispatch_orchestrated_operation_atomic(&ops[0].operation_id, false, false)
            .expect("dispatch attempt #2 in same session");
        assert_eq!(h_attempt2.attempt_index, 2);
        assert_eq!(
            rt.snapshot().slot(SlotId::Neon).active_session_id,
            "neon-preserved-4f41e5c8",
            "Must stay inside the exact same native session without creating a new session!"
        );
        assert!(
            h_attempt2
                .prompt_text
                .contains("[AUTHORITATIVE HOST PERMISSION UPDATE — RERUN ATTEMPT #2]"),
            "Attempt #2 must contain authoritative host permission update header, got:\n{}",
            h_attempt2.prompt_text
        );
        assert!(
            h_attempt2
                .prompt_text
                .contains("docs/agents/spec-windows-gpu-ocr-export-lock.md")
                && h_attempt2
                    .prompt_text
                    .contains("docs/agents/helper-checklist.md")
                && h_attempt2
                    .prompt_text
                    .contains("`python scripts/validate_spec.py`"),
            "Attempt #2 must list target_paths + DynamicTurnGrants extra paths and commands!"
        );
        assert!(
            h_attempt2.prompt_text.contains("\"user denied permission\"")
                && h_attempt2.prompt_text.contains("SUPERSEDED"),
            "Attempt #2 must explicitly supersede stale 'user denied permission' CLI history notices!"
        );
        // Inspector's persisted `op.dispatched_prompt` must match `h_attempt2.prompt_text` 1:1
        let op0_persisted = rt
            .snapshot()
            .orchestration
            .operations
            .into_iter()
            .find(|o| o.operation_id == ops[0].operation_id)
            .unwrap();
        assert_eq!(op0_persisted.dispatched_prompt, h_attempt2.prompt_text);

        // Complete Step 1 with real target file modification so Step 2 (`IndependentVerification`) unlocks
        std::fs::write(&target_doc, "# Spec Windows GPU OCR Export Lock\n\nLocked NVENC.\n")
            .expect("write target doc");
        let st_attempt2 = rt
            .finalize_orchestrated_operation_with_zero_change_gate(
                &h_attempt2.operation_id,
                &h_attempt2.attempt_id,
                adapters::TurnEndKind::Completed,
                "Updated spec-windows-gpu-ocr-export-lock.md cleanly.".into(),
                None,
                None,
                true,
                None,
            )
            .expect("finalize attempt #2 completed");
        assert_eq!(st_attempt2, OperationState::Completed);

        // 3. Clear dynamic command grants and verify retrying read-only `IndependentVerification` appends NOTHING and NEVER claims write authorization!
        {
            let dyn_arc = rt.dynamic_grants_for_task_for_test(&task.task_id);
            dyn_arc.lock().unwrap().approved_command_patterns.clear();
        }
        let h_ver1 = rt
            .dispatch_orchestrated_operation_atomic(&ops[1].operation_id, false, false)
            .expect("dispatch Carbon verify #1");
        rt.finalize_orchestrated_operation(
            &h_ver1.operation_id,
            &h_ver1.attempt_id,
            adapters::TurnEndKind::Failed,
            String::new(),
            Some("Transient tool timeout".into()),
            None,
            true,
            None,
        )
        .expect("fail Carbon verify #1");
        rt.retry_recoverable_operation(&task.task_id, Some(&ops[1].operation_id))
            .expect("retry Carbon verify");
        let h_ver2 = rt
            .dispatch_orchestrated_operation_atomic(&ops[1].operation_id, false, false)
            .expect("dispatch Carbon verify #2");
        assert_eq!(h_ver2.attempt_index, 2);
        assert_eq!(h_ver2.kind, OperationKind::IndependentVerification);
        assert!(
            !h_ver2
                .prompt_text
                .contains("[AUTHORITATIVE HOST PERMISSION UPDATE"),
            "Read-only verification retry without dynamic command grants must append nothing!"
        );
        assert!(
            !h_ver2.prompt_text.contains("ExclusiveWriter lock held"),
            "Read-only operation retry must NEVER claim write authorization!"
        );
        let _ = rt.finalize_orchestrated_operation(
            &h_ver2.operation_id,
            &h_ver2.attempt_id,
            adapters::TurnEndKind::Completed,
            "Verified on disk.\nVERDICT: PASS".into(),
            None,
            None,
            true,
            None,
        );

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(db_path);
    }

    #[test]
    fn stage39_structured_3600b_evidence_handover_prevents_codex_truncation_blindness() {
        use crate::orchestration::OperationKind;

        // 1. Realistic ~3,400-byte multi-section Vietnamese Carbon `IndependentVerification` report
        //    modeled directly on production `TASK-4A8708` (`GPU-OE-02-A`):
        let mut carbon_3400_report = String::from(
            "# Báo cáo Kiểm chứng Độc lập — TASK-4A8708 (GPU-OE-02-A)\n\n\
## 1. Đối chiếu Manifest & Cấu trúc Thư mục Gốc\n\
- Đã kiểm tra trực tiếp trên đĩa tại `docs/agents/gpu-ocr-toolchain-manifest.json` và thư mục `native/rapidocr-gpu/`.\n\
- Tệp manifest tồn tại, định dạng JSON hợp lệ, đầy đủ trường `schemaVersion`, `toolchainVersion`, `upstreamCommit`, và bảng băm SHA-256 cho toàn bộ tệp khóa.\n\
- Không phát hiện bất kỳ đường dẫn tuyệt đối rò rỉ ra ngoài workspace hay tệp tạm không thuộc phạm vi.\n\n\
## 2. Kết quả Kiểm chứng Toolchain (`22/22` `keyFiles`) & Cây nguồn Sạch (`58/58` `RapidOcrOnnx 1.2.3`)\n\
- **Toolchain (`22/22` `keyFiles` khớp SHA-256 100%):**\n",
        );
        for i in 1..=22 {
            carbon_3400_report.push_str(&format!(
                "  - `toolchain/keyFile_{:02}.cmake` — SHA-256 khớp tuyệt đối trên đĩa (`PASS`).\n",
                i
            ));
        }
        carbon_3400_report.push_str(
            "- **Cây nguồn sạch upstream `RapidOcrOnnx 1.2.3` (`58/58` tệp C++/CMake nguyên bản):**\n\
  - Xác nhận đủ `58/58` tệp nguồn sạch của `RapidOcrOnnx 1.2.3` (`OcrLite.cpp`, `DbNet.cpp`, `AngleNet.cpp`, `CrnnNet.cpp`, `CMakeLists.txt`, ...), không có sai lệch byte hay chỉnh sửa trái phép.\n\n\
## 3. Ghi chú Nhỏ (Không chặn nghiệm thu)\n\
- Tài liệu ghi chú build Windows CUDA/DirectML rõ ràng, nhất quán 100% với mục tiêu tác vụ.\n\n\
VERDICT: PASS\n",
        );
        assert!(
            carbon_3400_report.len() >= 2_200 && carbon_3400_report.len() <= 3_600,
            "Expected ~2.2-3.6 KB realistic report, got {} bytes",
            carbon_3400_report.len()
        );

        let summary_3400 = runtime::build_structured_operation_evidence_summary(
            &carbon_3400_report,
            "OP-VER-162F16",
            adapters::TurnEndKind::Completed,
        );
        assert_eq!(
            summary_3400,
            carbon_3400_report.trim(),
            "Reports <= 3,600 bytes must be preserved 100% intact with zero truncation!"
        );
        assert!(summary_3400.contains("22/22"));
        assert!(summary_3400.contains("RapidOcrOnnx 1.2.3"));
        assert!(summary_3400.contains("58/58"));
        assert!(summary_3400.ends_with("VERDICT: PASS"));

        // 2. Large `> 5,200`-byte multi-section report: stays bounded `<= 3,750` bytes, preserves UTF-8,
        //    lists omitted middle `####` section headings, and keeps trailing `VERDICT: PASS` intact!
        let mut large_5400_report = String::from(
            "# Báo cáo Kiểm chứng Chi tiết (> 5 KB)\n\n\
## 1. Tổng quan Phạm vi\n",
        );
        for i in 1..=26 {
            large_5400_report.push_str(&format!(
                "- Mục đầu {:02}: Đã xác minh chữ ký SHA-256 của mô-đun phần cứng GPU số {:02} trên Windows 11 x64.\n",
                i, i
            ));
        }
        large_5400_report.push_str(
            "\n#### 2.1. Kiểm tra Chi tiết Bảng Ký hiệu Linker MSVC\n\
Chi tiết trung gian của bảng xuất ký hiệu DLL và cờ tối ưu LTCG trên MSVC 19.42.\n",
        );
        for i in 1..=18 {
            large_5400_report.push_str(&format!(
                "- Dòng trung gian A-{:02}: Kiểm tra symbol export và alignment bộ nhớ đệm khung hình GPU.\n",
                i
            ));
        }
        large_5400_report.push_str(
            "\n#### 2.2. Đối chiếu Bộ nhớ Đệm Tensor DirectML\n\
Chi tiết kiểm thử cấp phát VRAM không sao chép qua D3D11On12.\n",
        );
        for i in 1..=18 {
            large_5400_report.push_str(&format!(
                "- Dòng trung gian B-{:02}: Xác nhận không rò rỉ descriptor heap sau 1.000 vòng lặp suy luận.\n",
                i
            ));
        }
        large_5400_report.push_str(
            "\n## 3. Kết luận Cuối & Xác nhận Toàn vẹn\n\
- Toàn bộ `22/22` tệp toolchain và `58/58` tệp nguồn `RapidOcrOnnx 1.2.3` đều đạt chuẩn 100%, không có bất kỳ sai lệch nào.\n\
VERDICT: PASS",
        );
        assert!(
            large_5400_report.len() > 5_000,
            "Expected > 5,000 bytes, got {}",
            large_5400_report.len()
        );

        let summary_large = runtime::build_structured_operation_evidence_summary(
            &large_5400_report,
            "OP-VER-LARGE",
            adapters::TurnEndKind::Completed,
        );
        assert!(
            summary_large.len() <= 3_750,
            "Condensed summary must stay <= 3,750 bytes, got {}",
            summary_large.len()
        );
        assert!(
            summary_large.contains("2.1. Kiểm tra Chi tiết Bảng Ký hiệu Linker MSVC")
                || summary_large.contains("2.2. Đối chiếu Bộ nhớ Đệm Tensor DirectML"),
            "Condensed summary must index omitted middle #### headings, got:\n{}",
            summary_large
        );
        assert!(
            summary_large.ends_with("VERDICT: PASS"),
            "Condensed summary must preserve trailing VERDICT: PASS intact!"
        );

        // 3. End-to-end prompt handover check:
        //    - `Carbon` (`IndependentVerification`) still enforces Blind-First withholding (`CAP-P15`) of `Neon` prose!
        //    - `Codex` (`TechnicalReview`) receives `### Prior Step ...` containing Section 2 (`22/22`, `RapidOcrOnnx 1.2.3`, `58/58`) and `VERDICT: PASS`!
        let (store, db_path) = temp_store("stage39_3600b_handover");
        let tmp_ws = std::env::temp_dir().join(format!(
            "bridge_v2_s39_handover_{}",
            &Uuid::new_v4().simple().to_string()[..8]
        ));
        std::fs::create_dir_all(tmp_ws.join("docs").join("agents")).expect("mkdir docs/agents");
        let manifest_file = tmp_ws
            .join("docs")
            .join("agents")
            .join("gpu-ocr-toolchain-manifest.json");
        std::fs::write(&manifest_file, "{\"toolchainFiles\":22,\"upstreamFiles\":58}\n")
            .expect("write manifest");
        let ws_str = tmp_ws.to_string_lossy().to_string();

        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        rt.set_slot_connected_for_test(SlotId::Codex, "codex-s39-1");
        rt.set_slot_connected_for_test(SlotId::Neon, "neon-s39-1");
        rt.set_slot_connected_for_test(SlotId::Carbon, "carbon-s39-1");

        let md_plan = "```bridge-plan\n{\"title\":\"Verify GPU OCR Toolchain\",\"objective\":\"Write and verify docs/agents/gpu-ocr-toolchain-manifest.json\",\"target_paths\":[\"docs/agents/gpu-ocr-toolchain-manifest.json\"],\"include_survey\":false,\"complexity\":\"CX2\",\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\",\"steps_summary\":[\"Write manifest\",\"Carbon independent verify\",\"Codex technical review\"]}\n```";
        let (_, plan_opt) = extract_plan_from_markdown(md_plan, &ws_str);
        let (task, ops, _) = rt
            .create_task_from_plan_proposal(&plan_opt.unwrap(), "VidiSub", &ws_str, true, false)
            .expect("create task");
        rt.select_orchestrated_task(&task.task_id)
            .expect("select task");
        rt.set_execution_mode(ExecutionMode::ManualTaskExecution)
            .expect("manual mode");

        // Step 1: Neon ImplementChange
        let h_impl = rt
            .dispatch_orchestrated_operation_atomic(&ops[0].operation_id, false, false)
            .expect("dispatch Neon implement");
        std::fs::write(
            &manifest_file,
            "{\"toolchainFiles\":22,\"upstreamFiles\":58,\"verified\":true}\n",
        )
        .expect("update manifest");
        rt.finalize_orchestrated_operation_with_zero_change_gate(
            &h_impl.operation_id,
            &h_impl.attempt_id,
            adapters::TurnEndKind::Completed,
            "NEON_SECRET_SELF_REPORT_PROSE: Everything I wrote is flawless.".into(),
            None,
            None,
            true,
            None,
        )
        .expect("finalize Neon implement");

        // Step 2: Carbon IndependentVerification -> verify Blind-First withholds Neon prose, then complete with full 3,400B report
        let h_ver = rt
            .dispatch_orchestrated_operation_atomic(&ops[1].operation_id, false, false)
            .expect("dispatch Carbon verify");
        assert_eq!(h_ver.kind, OperationKind::IndependentVerification);
        assert!(
            !h_ver.prompt_text.contains("NEON_SECRET_SELF_REPORT_PROSE"),
            "CAP-P15 Blind-First MUST still withhold Executor self-report prose from Carbon!"
        );
        assert!(h_ver
            .prompt_text
            .contains("[Executor self-report withheld for Blind-First Independent Review]"));
        rt.finalize_orchestrated_operation(
            &h_ver.operation_id,
            &h_ver.attempt_id,
            adapters::TurnEndKind::Completed,
            summary_3400,
            None,
            None,
            true,
            None,
        )
        .expect("finalize Carbon verify with 3,400B structured summary");

        // Step 3: Codex TechnicalReview -> MUST receive Carbon's multi-line Section 2 (`22/22`, `RapidOcrOnnx 1.2.3`, `58/58`) and `VERDICT: PASS`!
        let h_tr = rt
            .dispatch_orchestrated_operation_atomic(&ops[2].operation_id, false, false)
            .expect("dispatch Codex technical review");
        assert_eq!(h_tr.kind, OperationKind::TechnicalReview);
        assert!(
            h_tr.prompt_text.contains("### Prior Step ")
                && h_tr.prompt_text.contains("22/22")
                && h_tr.prompt_text.contains("RapidOcrOnnx 1.2.3")
                && h_tr.prompt_text.contains("58/58")
                && h_tr.prompt_text.contains("VERDICT: PASS"),
            "Codex TechnicalReview prompt must contain Carbon's full multi-section findings & VERDICT: PASS, got:\n{}",
            h_tr.prompt_text
        );
        let _ = rt.finalize_orchestrated_operation(
            &h_tr.operation_id,
            &h_tr.attempt_id,
            adapters::TurnEndKind::Completed,
            "All sections verified.\nVERDICT: APPROVE".into(),
            None,
            None,
            true,
            None,
        );

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(db_path);
    }

    #[test]
    fn stage39_reassessment_banner_exposes_exact_revise_reason_and_da3_fast_accept_skips_redundant_revision() {
        use crate::orchestration::{OperationKind, OperationState, TaskState};

        let (store, db_path) = temp_store("stage39_reassess_fast_accept");
        let tmp_ws = std::env::temp_dir().join(format!(
            "bridge_v2_s39_fastacc_{}",
            &Uuid::new_v4().simple().to_string()[..8]
        ));
        std::fs::create_dir_all(tmp_ws.join("docs").join("agents")).expect("mkdir docs/agents");
        let target_file = tmp_ws
            .join("docs")
            .join("agents")
            .join("gpu-ocr-toolchain-manifest.json");
        std::fs::write(
            &target_file,
            "{\"schemaVersion\":1,\"keyFiles\":22,\"cleanUpstreamFiles\":58}\n",
        )
        .expect("seed target file");
        let ws_str = tmp_ws.to_string_lossy().to_string();

        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        rt.set_slot_connected_for_test(SlotId::Codex, "codex-s39-fa");
        rt.set_slot_connected_for_test(SlotId::Neon, "neon-s39-fa");
        rt.set_slot_connected_for_test(SlotId::Carbon, "carbon-s39-fa");

        let md_plan = "```bridge-plan\n{\"title\":\"GPU-OE-02-A Toolchain Verification\",\"objective\":\"Verify toolchain 22/22 and RapidOcrOnnx 1.2.3 58/58 manifest\",\"target_paths\":[\"docs/agents/gpu-ocr-toolchain-manifest.json\"],\"include_survey\":false,\"complexity\":\"CX2\",\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\",\"steps_summary\":[\"Implement manifest\",\"Carbon independent verify\",\"Codex technical review\"]}\n```";
        let (_, plan_opt) = extract_plan_from_markdown(md_plan, &ws_str);
        let (task, ops, _) = rt
            .create_task_from_plan_proposal(&plan_opt.unwrap(), "VidiSub", &ws_str, true, false)
            .expect("create task");
        rt.select_orchestrated_task(&task.task_id)
            .expect("select task");
        rt.set_execution_mode(ExecutionMode::ManualTaskExecution)
            .expect("manual mode");

        // Before Carbon passes IndependentVerification, fast-accept MUST be false!
        assert!(!runtime::can_fast_accept_verified_task(
            &rt.snapshot(),
            &task.task_id
        ));

        // Step 1: Neon ImplementChange completes
        let h1 = rt
            .dispatch_orchestrated_operation_atomic(&ops[0].operation_id, false, false)
            .expect("dispatch S1");
        std::fs::write(
            &target_file,
            "{\"schemaVersion\":1,\"keyFiles\":22,\"cleanUpstreamFiles\":58,\"status\":\"locked\"}\n",
        )
        .expect("write S1");
        rt.finalize_orchestrated_operation_with_zero_change_gate(
            &h1.operation_id,
            &h1.attempt_id,
            adapters::TurnEndKind::Completed,
            "Updated gpu-ocr-toolchain-manifest.json.".into(),
            None,
            None,
            true,
            None,
        )
        .expect("finalize S1");

        // Step 2: Carbon IndependentVerification completes with `VERDICT: PASS`
        let h2 = rt
            .dispatch_orchestrated_operation_atomic(&ops[1].operation_id, false, false)
            .expect("dispatch S2 Carbon");
        rt.finalize_orchestrated_operation(
            &h2.operation_id,
            &h2.attempt_id,
            adapters::TurnEndKind::Completed,
            "Verified 22/22 keyFiles and 58/58 RapidOcrOnnx 1.2.3 files.\nVERDICT: PASS".into(),
            None,
            None,
            true,
            None,
        )
        .expect("finalize S2 Carbon PASS");

        // Step 3: Codex TechnicalReview #1 requests revision -> enqueues Steps 4, 5, 6
        let h3 = rt
            .dispatch_orchestrated_operation_atomic(&ops[2].operation_id, false, false)
            .expect("dispatch S3 Codex #1");
        rt.finalize_orchestrated_operation(
            &h3.operation_id,
            &h3.attempt_id,
            adapters::TurnEndKind::Completed,
            "Thiếu trích dẫn mục 2.\nVERDICT: REVISE — Bổ sung chi tiết đối chiếu 22/22 tệp.".into(),
            None,
            None,
            true,
            None,
        )
        .expect("finalize S3 Codex REVISE #1");

        // Complete Steps 4 (Revise #1) and 5 (Carbon Verify #2 PASS), then Step 6 (Codex TechnicalReview #2) issues 2nd REVISE -> triggers `reassessment_required = true` and queues Steps 7, 8, 9!
        let ops_after_r1: Vec<orchestration::RuntimeOperation> = {
            let mut v: Vec<_> = rt
                .snapshot()
                .orchestration
                .operations
                .into_iter()
                .filter(|o| o.task_id == task.task_id)
                .collect();
            v.sort_by_key(|o| o.sequence_order);
            v
        };
        assert_eq!(ops_after_r1.len(), 6);

        let h4 = rt
            .dispatch_orchestrated_operation_atomic(&ops_after_r1[3].operation_id, false, false)
            .expect("dispatch S4 Revise #1");
        rt.finalize_orchestrated_operation(
            &h4.operation_id,
            &h4.attempt_id,
            adapters::TurnEndKind::Completed,
            "Confirmed manifest intact.".into(),
            None,
            None,
            true,
            h4.budget_reservation_id.as_deref(),
        )
        .expect("finalize S4");

        let h5 = rt
            .dispatch_orchestrated_operation_atomic(&ops_after_r1[4].operation_id, false, false)
            .expect("dispatch S5 Carbon #2");
        rt.finalize_orchestrated_operation(
            &h5.operation_id,
            &h5.attempt_id,
            adapters::TurnEndKind::Completed,
            "Re-verified 22/22 toolchain and 58/58 clean source files.\nVERDICT: PASS".into(),
            None,
            None,
            true,
            None,
        )
        .expect("finalize S5 Carbon PASS");

        let exact_codex_reason =
            "Cung cấp phần kết quả của Carbon về toolchain và cây nguồn sạch, kèm sai lệch nếu có";
        let h6 = rt
            .dispatch_orchestrated_operation_atomic(&ops_after_r1[5].operation_id, false, false)
            .expect("dispatch S6 Codex #2");
        rt.finalize_orchestrated_operation(
            &h6.operation_id,
            &h6.attempt_id,
            adapters::TurnEndKind::Completed,
            format!("Báo cáo bị cắt.\nVERDICT: REVISE — {}", exact_codex_reason),
            None,
            None,
            true,
            None,
        )
        .expect("finalize S6 Codex REVISE #2");

        let snap_paused = rt.snapshot();
        let t_paused = snap_paused
            .orchestration
            .tasks
            .iter()
            .find(|t| t.task_id == task.task_id)
            .unwrap();
        assert!(t_paused.reassessment_required && !t_paused.reassessment_completed);

        let mut task_ops_refs: Vec<&orchestration::RuntimeOperation> = snap_paused
            .orchestration
            .operations
            .iter()
            .filter(|o| o.task_id == task.task_id)
            .collect();
        task_ops_refs.sort_by_key(|o| o.sequence_order);
        assert_eq!(task_ops_refs.len(), 9);

        // Verify root-cause extractor & Step 7 (`7. Sửa đổi`) objective surface the exact Codex reason!
        let (src_lbl, extracted_reason) =
            extract_task_latest_revision_or_halt_reason(t_paused, &task_ops_refs, true)
                .expect("must extract latest revision cause");
        assert_eq!(src_lbl, "Bước 6 · Codex");
        assert!(
            extracted_reason.contains(exact_codex_reason),
            "Expected exact reason '{}', got '{}'",
            exact_codex_reason,
            extracted_reason
        );
        let step7_obj =
            derive_localized_step_objective(6, task_ops_refs[6], t_paused, &task_ops_refs, true);
        assert_eq!(task_ops_refs[6].kind, OperationKind::ReviseImplementation);
        assert!(
            step7_obj.contains("Bước 6 · Codex") && step7_obj.contains(exact_codex_reason),
            "Queued Step 7 (`7. Sửa đổi`) must expose exact Step 6 Codex reason, got: {}",
            step7_obj
        );

        // Verify `can_fast_accept_verified_task` is now TRUE!
        assert!(
            runtime::can_fast_accept_verified_task(&snap_paused, &task.task_id),
            "Fast-track DA3 acceptance must be enabled after passing IndependentVerification + queued revision loop"
        );

        // Execute 1-Click DA3 Fast-Track Acceptance Override (`✓ Chốt Đạt & Bỏ qua Sửa đổi thừa`)
        let completed_task = rt
            .accept_verified_work_and_skip_queued_revision(&task.task_id)
            .expect("DA3 fast-accept verified work");
        assert_eq!(completed_task.state, TaskState::Completed);
        assert!(!completed_task.reassessment_required);
        assert!(completed_task.reassessment_completed);
        assert!(completed_task.technical_accepted);
        assert!(completed_task.user_accepted);
        assert!(
            !completed_task.verified_digest_json.is_empty(),
            "Must bind live SHA-256 verified_digest_json for EIC12 VCP compatibility"
        );
        let expected_manifest = orchestration::workspace::compute_target_files_digest_manifest(
            &ws_str,
            &completed_task.target_paths,
        )
        .expect("compute live manifest");
        let recorded_manifest: std::collections::BTreeMap<String, String> =
            serde_json::from_str(&completed_task.verified_digest_json)
                .expect("parse verified_digest_json");
        assert_eq!(recorded_manifest, expected_manifest);

        // Verify trailing queued steps 7..9 were cleanly retired (`Cancelled`, `stop_confirmed == true`)
        let snap_done = rt.snapshot();
        assert!(!runtime::can_fast_accept_verified_task(
            &snap_done,
            &task.task_id
        ));
        let mut final_ops: Vec<_> = snap_done
            .orchestration
            .operations
            .iter()
            .filter(|o| o.task_id == task.task_id)
            .collect();
        final_ops.sort_by_key(|o| o.sequence_order);
        for trailing in &final_ops[6..9] {
            assert_eq!(trailing.state, OperationState::Cancelled);
            assert!(trailing.stop_confirmed);
            assert!(trailing.evidence_summary.contains("DA3"));
        }

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(db_path);
    }

    #[test]
    fn stage310_tunable_constants_persist_across_restart_clamp_bounds_and_emit_risk_warnings() {
        let (store, db_path) = temp_store("stage310_tunable_persist");

        // 1. Default baseline has zero risk warning and approved safe defaults
        {
            let rt = RuntimeManager::new(store.clone(), Arc::new(|_| {})).expect("rt init");
            let snap0 = rt.snapshot();
            assert_eq!(snap0.app_settings.evidence_handover_max_bytes, 3_600);
            assert_eq!(snap0.app_settings.reassessment_failure_threshold, 2);
            assert_eq!(snap0.app_settings.translator_idle_timeout_secs, 180);
            assert_eq!(snap0.app_settings.toast_duration_secs, 6);
            assert_eq!(snap0.app_settings.max_retained_journal_rows, 2_000);
            let default_limits: Vec<i32> = snap0.budgets.iter().map(|b| b.limit).collect();
            assert_eq!(default_limits, vec![5, 5, 3, 3, 2]);
            assert_eq!(
                build_tunable_constants_warning(&snap0, true),
                "",
                "Safe defaults must emit zero warning"
            );

            // Customize all 5 operational settings + shared budget `implementation_revision` limit = 12
            rt.update_app_setting("evidence_handover_max_bytes", "7200")
                .expect("set evidence_handover_max_bytes");
            rt.update_app_setting("reassessment_failure_threshold", "3")
                .expect("set reassessment_failure_threshold");
            rt.update_app_setting("translator_idle_timeout_secs", "420")
                .expect("set translator_idle_timeout_secs");
            rt.update_app_setting("toast_duration_secs", "10")
                .expect("set toast_duration_secs");
            rt.update_app_setting("max_retained_journal_rows", "6000")
                .expect("set max_retained_journal_rows");
            let upd_b = rt
                .update_shared_budget_limit("implementation_revision", 12)
                .expect("set implementation_revision limit 12");
            assert_eq!(upd_b.limit, 12);

            let snap_custom = rt.snapshot();
            let warn_vi = build_tunable_constants_warning(&snap_custom, true);
            assert!(
                warn_vi.contains("7200 B") && warn_vi.contains("token"),
                "Expected >6000B token warning, got: {}",
                warn_vi
            );
            assert!(
                warn_vi.contains("3 lần") && warn_vi.contains("quota"),
                "Expected >2 reassessment loop warning, got: {}",
                warn_vi
            );
            assert!(
                warn_vi.contains("5 / 12 / 3 / 3 / 2"),
                "Expected custom shared budget warning, got: {}",
                warn_vi
            );
            assert!(
                warn_vi.contains("420s") && warn_vi.contains("RAM"),
                "Expected >300s translator RAM warning, got: {}",
                warn_vi
            );
            assert!(
                warn_vi.contains("6000 dòng") && warn_vi.contains("SQLite"),
                "Expected >5000 journal rows SQLite warning, got: {}",
                warn_vi
            );

            rt.shutdown_all();
        }

        // 2. Full app close & restart from disk: 100% of customized constants & budget limits MUST survive!
        {
            let store_reopened = StateStore::open_at(db_path.clone()).expect("reopen store");
            let rt2 = RuntimeManager::new(store_reopened, Arc::new(|_| {})).expect("rt2 restart");
            let snap_restarted = rt2.snapshot();
            assert_eq!(snap_restarted.app_settings.evidence_handover_max_bytes, 7_200);
            assert_eq!(snap_restarted.app_settings.reassessment_failure_threshold, 3);
            assert_eq!(snap_restarted.app_settings.translator_idle_timeout_secs, 420);
            assert_eq!(snap_restarted.app_settings.toast_duration_secs, 10);
            assert_eq!(snap_restarted.app_settings.max_retained_journal_rows, 6_000);
            let impl_rev = snap_restarted
                .budgets
                .iter()
                .find(|b| b.key == "implementation_revision")
                .unwrap();
            assert_eq!(
                impl_rev.limit, 12,
                "Custom shared_budgets max_limit must survive full app close & restart"
            );

            // Verify 3rd-column Settings summaries reflect live dynamic values instead of hardcoded 5/5/3/3/2
            let (_, sel_proj) = selected_project_from_snap(&snap_restarted);
            let sum_wf = build_settings_summary_lines(3, &snap_restarted, &sel_proj);
            assert!(sum_wf.iter().any(|l| l.value.as_str() == "7200 B"));
            let sum_exec = build_settings_summary_lines(6, &snap_restarted, &sel_proj);
            assert!(sum_exec.iter().any(|l| l.value.as_str() == "5 / 12 / 3 / 3 / 2"));

            // 3. Deterministic clamping on out-of-bounds values (never 0 or unlimited!)
            rt2.update_app_setting("evidence_handover_max_bytes", "50")
                .expect("clamp low handover");
            assert_eq!(rt2.snapshot().app_settings.evidence_handover_max_bytes, 600);
            let warn_trunc = build_tunable_constants_warning(&rt2.snapshot(), true);
            assert!(
                warn_trunc.contains("600 B") && warn_trunc.contains("REVISE"),
                "Expected <1800B truncation warning, got: {}",
                warn_trunc
            );

            rt2.update_app_setting("evidence_handover_max_bytes", "999999")
                .expect("clamp high handover");
            assert_eq!(rt2.snapshot().app_settings.evidence_handover_max_bytes, 24_000);

            rt2.update_app_setting("reassessment_failure_threshold", "0")
                .expect("clamp low threshold");
            assert_eq!(rt2.snapshot().app_settings.reassessment_failure_threshold, 1);
            rt2.update_app_setting("reassessment_failure_threshold", "99")
                .expect("clamp high threshold");
            assert_eq!(rt2.snapshot().app_settings.reassessment_failure_threshold, 6);

            let b_low = rt2
                .update_shared_budget_limit("planning_revision", 0)
                .expect("clamp budget 0 -> 1");
            assert_eq!(b_low.limit, 1);
            let b_high = rt2
                .update_shared_budget_limit("planning_revision", 999)
                .expect("clamp budget 999 -> 50");
            assert_eq!(b_high.limit, 50);

            // 4. Reset to Default restores 3600, 2, 180, 6, 2000, and 5/5/3/3/2 with zero warning
            let reset_cfg = rt2
                .reset_app_settings_to_default()
                .expect("reset_app_settings_to_default");
            assert_eq!(reset_cfg.evidence_handover_max_bytes, 3_600);
            assert_eq!(reset_cfg.reassessment_failure_threshold, 2);
            assert_eq!(reset_cfg.translator_idle_timeout_secs, 180);
            assert_eq!(reset_cfg.toast_duration_secs, 6);
            assert_eq!(reset_cfg.max_retained_journal_rows, 2_000);
            let snap_reset = rt2.snapshot();
            let restored_limits: Vec<i32> = snap_reset.budgets.iter().map(|b| b.limit).collect();
            assert_eq!(restored_limits, vec![5, 5, 3, 3, 2]);
            assert_eq!(build_tunable_constants_warning(&snap_reset, true), "");

            rt2.shutdown_all();
        }

        let _ = std::fs::remove_file(db_path);
    }

    #[test]
    fn stage310_dynamic_handover_cap_reassessment_threshold_and_locked_invariants_enforced() {
        let (store, db_path) = temp_store("stage310_runtime_invariants");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        let tmp_ws = std::env::temp_dir().join(format!("bridge_v2_s310_ws_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join("src")).expect("mkdir");
        std::fs::write(tmp_ws.join("src").join("lib.rs"), "pub fn ok() -> i32 { 1 }\n").unwrap();
        let ws_str = tmp_ws.to_string_lossy().to_string();

        // 1. Dynamic evidence handover cap: ~5,200-byte Carbon report preserved 100% intact at 6,000B cap,
        //    and condensed cleanly with Head + Headings + Tail + VERDICT: at 1,200B cap!
        let mut report_5200 = String::from("# Carbon Verification Report\n\n## 1. Test Execution\ncargo test --workspace: 116 passed; 0 failed.\n\n");
        for sec in 2..=6 {
            report_5200.push_str(&format!("## {}. Detailed Section Audit #{}\n", sec, sec));
            report_5200.push_str(&"Verified invariants, boundaries, and SQLite durability checks across modules.\n".repeat(13));
            report_5200.push('\n');
        }
        report_5200.push_str("## 7. Final Conclusion\nAll invariants verified clean.\nVERDICT: PASS");
        assert!(
            report_5200.len() > 4_800 && report_5200.len() < 5_800,
            "Report len={} should sit between 3,600 and 6,000 bytes",
            report_5200.len()
        );

        let full_at_6000 = runtime::build_structured_operation_evidence_summary_with_cap(
            &report_5200,
            "OP-VER-6000",
            adapters::TurnEndKind::Completed,
            6_000,
        );
        assert_eq!(
            full_at_6000,
            report_5200.trim(),
            "Custom 6,000-byte cap must preserve a ~5,200-byte report 100% intact without middle condensation"
        );
        assert!(!full_at_6000.contains("Đã lược bớt phần giữa"));

        let condensed_at_1200 = runtime::build_structured_operation_evidence_summary_with_cap(
            &report_5200,
            "OP-VER-1200",
            adapters::TurnEndKind::Completed,
            1_200,
        );
        assert!(condensed_at_1200.contains("# Carbon Verification Report"));
        assert!(condensed_at_1200.contains("Đã lược bớt phần giữa"));
        assert!(condensed_at_1200.contains("VERDICT: PASS"));

        // 2. Dynamic reassessment_failure_threshold = 3:
        //    Allows 2 consecutive revision requests without triggering reassessment_required,
        //    and triggers reassessment_required = true on the 3rd consecutive failure!
        rt.update_app_setting("reassessment_failure_threshold", "3")
            .expect("set threshold = 3");
        rt.update_shared_budget_limit("implementation_revision", 10)
            .expect("raise impl_rev budget for 3 cycles");

        rt.set_slot_connected_for_test(SlotId::Codex, "codex-s310");
        rt.set_slot_connected_for_test(SlotId::Neon, "neon-s310");
        rt.set_slot_connected_for_test(SlotId::Carbon, "carbon-s310");

        let md_plan = "```bridge-plan\n{\"title\":\"Stage 3.10 Threshold=3 Test\",\"objective\":\"Verify custom reassessment_failure_threshold = 3\",\"target_paths\":[\"src/lib.rs\"],\"include_survey\":false,\"complexity\":\"CX2\",\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\",\"steps_summary\":[\"Thực thi\",\"Kiểm chứng\",\"Duyệt kỹ thuật\"]}\n```";
        let (_, plan_opt) = extract_plan_from_markdown(md_plan, &ws_str);
        let (task, ops0, _) = rt
            .create_task_from_plan_proposal(&plan_opt.unwrap(), "Bridge V2", &ws_str, true, false)
            .expect("create task with preauthorized write scope");
        rt.set_execution_mode(ExecutionMode::ManualTaskExecution)
            .expect("manual mode");

        // Initial pass: Step 1 Implement -> Step 2 Verify (#1 REVISE)
        let h1 = rt
            .dispatch_orchestrated_operation_atomic(&ops0[0].operation_id, false, false)
            .unwrap();
        std::fs::write(tmp_ws.join("src").join("lib.rs"), "pub fn ok() -> i32 { 2 }\n").unwrap();
        rt.finalize_orchestrated_operation(
            &h1.operation_id,
            &h1.attempt_id,
            adapters::TurnEndKind::Completed,
            "Edit #1.".into(),
            None,
            None,
            true,
            None,
        )
        .unwrap();

        let h2 = rt
            .dispatch_orchestrated_operation_atomic(&ops0[1].operation_id, false, false)
            .unwrap();
        rt.finalize_orchestrated_operation(
            &h2.operation_id,
            &h2.attempt_id,
            adapters::TurnEndKind::Completed,
            "Failure #1.\nVERDICT: REVISE — Fix issue #1".into(),
            None,
            None,
            true,
            None,
        )
        .unwrap();

        let t_after_1 = rt
            .snapshot()
            .orchestration
            .tasks
            .into_iter()
            .find(|t| t.task_id == task.task_id)
            .unwrap();
        assert_eq!(t_after_1.consecutive_revision_failures, 1);
        assert!(!t_after_1.reassessment_required);

        // Cycle #2: Revise -> Verify (#2 REVISE) — MUST STILL NOT trigger reassessment when threshold == 3!
        let mut ops_c2: Vec<_> = rt
            .snapshot()
            .orchestration
            .operations
            .into_iter()
            .filter(|o| o.task_id == task.task_id && o.state == OperationState::Queued)
            .collect();
        ops_c2.sort_by_key(|o| o.sequence_order);
        let h_rev1 = rt
            .dispatch_orchestrated_operation_atomic(&ops_c2[0].operation_id, false, false)
            .unwrap();
        std::fs::write(tmp_ws.join("src").join("lib.rs"), "pub fn ok() -> i32 { 3 }\n").unwrap();
        rt.finalize_orchestrated_operation(
            &h_rev1.operation_id,
            &h_rev1.attempt_id,
            adapters::TurnEndKind::Completed,
            "Revise #1.".into(),
            None,
            None,
            true,
            h_rev1.budget_reservation_id.as_deref(),
        )
        .unwrap();

        let h_ver2 = rt
            .dispatch_orchestrated_operation_atomic(&ops_c2[1].operation_id, false, false)
            .unwrap();
        rt.finalize_orchestrated_operation(
            &h_ver2.operation_id,
            &h_ver2.attempt_id,
            adapters::TurnEndKind::Completed,
            "Failure #2.\nVERDICT: REVISE — Fix issue #2".into(),
            None,
            None,
            true,
            None,
        )
        .unwrap();

        let t_after_2 = rt
            .snapshot()
            .orchestration
            .tasks
            .into_iter()
            .find(|t| t.task_id == task.task_id)
            .unwrap();
        assert_eq!(t_after_2.consecutive_revision_failures, 2);
        assert!(
            !t_after_2.reassessment_required,
            "With reassessment_failure_threshold = 3, 2nd consecutive failure must NOT pause for reassessment yet"
        );

        // Cycle #3: Revise -> Verify (#3 REVISE) — MUST trigger reassessment_required = true!
        let mut ops_c3: Vec<_> = rt
            .snapshot()
            .orchestration
            .operations
            .into_iter()
            .filter(|o| o.task_id == task.task_id && o.state == OperationState::Queued)
            .collect();
        ops_c3.sort_by_key(|o| o.sequence_order);
        let h_rev2 = rt
            .dispatch_orchestrated_operation_atomic(&ops_c3[0].operation_id, false, false)
            .unwrap();
        std::fs::write(tmp_ws.join("src").join("lib.rs"), "pub fn ok() -> i32 { 4 }\n").unwrap();
        rt.finalize_orchestrated_operation(
            &h_rev2.operation_id,
            &h_rev2.attempt_id,
            adapters::TurnEndKind::Completed,
            "Revise #2.".into(),
            None,
            None,
            true,
            h_rev2.budget_reservation_id.as_deref(),
        )
        .unwrap();

        let h_ver3 = rt
            .dispatch_orchestrated_operation_atomic(&ops_c3[1].operation_id, false, false)
            .unwrap();
        rt.finalize_orchestrated_operation(
            &h_ver3.operation_id,
            &h_ver3.attempt_id,
            adapters::TurnEndKind::Completed,
            "Failure #3.\nVERDICT: REVISE — Fix issue #3".into(),
            None,
            None,
            true,
            None,
        )
        .unwrap();

        let t_after_3 = rt
            .snapshot()
            .orchestration
            .tasks
            .into_iter()
            .find(|t| t.task_id == task.task_id)
            .unwrap();
        assert_eq!(t_after_3.consecutive_revision_failures, 3);
        assert!(
            t_after_3.reassessment_required,
            "3rd consecutive failure must trigger reassessment_required when threshold == 3"
        );

        // Also verify Idle consumed-budget counter reset works cleanly when Idle
        assert!(
            rt.snapshot()
                .budgets
                .iter()
                .any(|b| b.key == "implementation_revision" && b.used >= 2)
        );
        rt.reset_shared_budgets_used()
            .expect("reset used budget counters while Idle");
        assert!(rt.snapshot().budgets.iter().all(|b| b.used == 0));

        // 3. Strictly locked safety invariants MUST fail closed with governance block error!
        for locked_key in [
            "single_writer_concurrency",
            "independent_verifier_sod",
            "codex_final_review_mandatory",
            "workspace_path_containment",
            "operational_rule_file_isolation",
            "allow_always_permissions",
            "blind_crash_auto_replay",
            "fixed_five_agent_roster",
        ] {
            let err = rt
                .update_app_setting(locked_key, "disabled")
                .expect_err("locked safety invariant must be rejected");
            assert!(
                err.contains(locked_key) && err.contains("khóa"),
                "Expected governance lock rejection for '{}', got: {}",
                locked_key,
                err
            );
        }

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(db_path);
    }

    #[test]
    fn stage4a_resolve_via_codex_is_non_blocking_marks_codex_busy_and_supports_cancel_restoring_ready() {
        let (store, db_path) = temp_store("stage4a_da2_nonblocking_cancel");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        let tmp_ws = std::env::temp_dir().join(format!("bridge_v2_s4a_da2_ws_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join("src")).expect("mkdir");
        std::fs::write(tmp_ws.join("src").join("lib.rs"), "pub fn init() {}\n").unwrap();
        let ws_str = tmp_ws.to_string_lossy().to_string();

        rt.set_slot_connected_for_test(SlotId::Codex, "codex-s4a-1");
        rt.set_slot_connected_for_test(SlotId::Neon, "neon-s4a-1");
        rt.set_slot_connected_for_test(SlotId::Carbon, "carbon-s4a-1");
        rt.set_execution_mode(ExecutionMode::ManualTaskExecution)
            .expect("manual mode");

        let md_plan = "```bridge-plan\n{\"title\":\"Stage 4A DA2 Non-Blocking Cancel\",\"objective\":\"Update src/lib.rs safely\",\"target_paths\":[\"src/lib.rs\"],\"include_survey\":false,\"complexity\":\"CX2\",\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\",\"steps_summary\":[\"Thực thi\",\"Kiểm chứng\",\"Duyệt kỹ thuật\"]}\n```";
        let (_, plan_opt) = extract_plan_from_markdown(md_plan, &ws_str);
        let (task, ops, _) = rt
            .create_task_from_plan_proposal(&plan_opt.unwrap(), "Bridge V2", &ws_str, true, false)
            .expect("create task");

        // Dispatch Step 1 (`ImplementChange`) and transition it into `OperationState::Blocked` (Zero-Change / Permission halt)
        let h1 = rt
            .dispatch_orchestrated_operation_atomic(&ops[0].operation_id, false, false)
            .expect("dispatch op 1");
        let st1 = rt
            .finalize_orchestrated_operation_with_zero_change_gate(
                &h1.operation_id,
                &h1.attempt_id,
                adapters::TurnEndKind::Completed,
                "Blocked awaiting scoped command evaluation.".into(),
                None,
                None,
                true,
                None,
            )
            .expect("finalize blocked");
        assert_eq!(st1, OperationState::Blocked);

        // Install a slow Codex DA2 mock waiting up to 8s on a barrier channel so we can test non-blocking launch & instant cancellation
        let (mock_release_tx, mock_release_rx) = std::sync::mpsc::channel::<()>();
        let mock_release_rx = Arc::new(Mutex::new(mock_release_rx));
        rt.set_test_codex_da2_fn(Arc::new(move |prompt| {
            let _ = mock_release_rx
                .lock()
                .unwrap()
                .recv_timeout(std::time::Duration::from_secs(8));
            let parsed = runtime::extract_json_object_from_markdown(prompt).expect("json");
            let rid = parsed
                .get("request_id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let tid = parsed
                .get("task_id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            Ok(format!(
                "```json\n{{\"bridge_post_block_verdict_v1\":true,\"request_id\":\"{}\",\"task_id\":\"{}\",\"decision\":\"ask_user\",\"extra_write_paths\":[],\"allow_commands\":[],\"reason_vi\":\"Chờ người dùng xác nhận.\"}}\n```",
                rid, tid
            ))
        }));

        let (done_tx, done_rx) = std::sync::mpsc::channel::<Result<String, String>>();
        let t0 = std::time::Instant::now();
        let banner_msg = rt
            .spawn_resolve_blocked_step_via_codex_and_rerun(ws_str.clone(), move |res| {
                let _ = done_tx.send(res);
            })
            .expect("non-blocking spawn_resolve_blocked_step_via_codex_and_rerun");
        let launch_elapsed = t0.elapsed();
        assert!(
            launch_elapsed < std::time::Duration::from_millis(50),
            "UI callback spawn_resolve_blocked_step_via_codex_and_rerun MUST return in < 50ms without blocking UI thread, took {:?}",
            launch_elapsed
        );
        assert!(banner_msg.contains("Codex (DA2)"));

        // Immediately inspect busy snapshot (`< 16ms` state latched synchronously before spawn!)
        let snap_busy = rt.snapshot();
        assert!(snap_busy.codex_mediating_permission);
        assert!(snap_busy.has_any_orchestration_busy());
        assert_eq!(
            snap_busy.slot(SlotId::Codex).operation_state,
            SlotOperationState::Sending,
            "Slot 1 · Codex must immediately transition to Sending during DA2 arbitration"
        );
        let hdr_busy = compute_header_orch_controls(&snap_busy);
        assert!(hdr_busy.controls_active);
        assert!(
            hdr_busy.can_cancel,
            "Header Cancel button must be enabled while Codex DA2 arbitration is running"
        );
        let (wf_can_run_busy, wf_busy_flag, wf_busy_lbl) =
            compute_workflow_run_controls(&snap_busy, "Bridge V2");
        assert!(!wf_can_run_busy);
        assert!(wf_busy_flag);
        assert!(!wf_busy_lbl.is_empty());

        // Concurrent direct chat on Codex & concurrent step_next_orchestration MUST be deterministically blocked (`AUD-10`, `RT-R31`)
        assert!(
            rt.send_message(SlotId::Codex, "Concurrent ping".into(), &ws_str)
                .is_err(),
            "Direct chat on Codex must be blocked while Codex DA2 arbitration holds Slot 1"
        );
        assert!(
            rt.step_next_orchestration(&ws_str).is_err(),
            "step_next_orchestration must be blocked while Codex DA2 arbitration is active"
        );

        // User clicks Header `[⏹ Hủy]` mid-arbitration!
        let cancel_state = rt
            .cancel_orchestration()
            .expect("cancel post-block Codex DA2 arbitration");
        assert_eq!(
            cancel_state,
            OrchestrationControlState::Idle,
            "Cancelling post-block Codex DA2 arbitration must return control to Idle without destroying the task"
        );

        let callback_res = done_rx
            .recv_timeout(std::time::Duration::from_millis(800))
            .expect("DA2 async task must abort immediately on cancel without waiting 8s for slow mock");
        assert!(callback_res.is_err());

        // Unblock background spawn_blocking thread cleanly so temp resources exit fast
        let _ = mock_release_tx.send(());

        let snap_ready = rt.snapshot();
        assert!(
            !snap_ready.codex_mediating_permission,
            "codex_mediating_permission must clear immediately after cancel"
        );
        assert_eq!(
            snap_ready.slot(SlotId::Codex).operation_state,
            SlotOperationState::Idle,
            "Slot 1 · Codex must restore to Idle after DA2 cancel"
        );
        let task_after = snap_ready
            .orchestration
            .tasks
            .iter()
            .find(|t| t.task_id == task.task_id)
            .expect("task preserved");
        assert_ne!(
            task_after.state,
            TaskState::Cancelled,
            "Cancelling post-block Codex DA2 arbitration MUST NOT destroy the task into TaskState::Cancelled!"
        );
        let op1_after = snap_ready
            .orchestration
            .operations
            .iter()
            .find(|o| o.operation_id == ops[0].operation_id)
            .expect("op1 preserved");
        assert_eq!(
            op1_after.state,
            OperationState::Blocked,
            "Halted operation must remain in Blocked so the user's 3 resolution buttons re-enable!"
        );
        let (wf_can_run_after, wf_busy_after, _) =
            compute_workflow_run_controls(&snap_ready, "Bridge V2");
        assert!(
            !wf_busy_after,
            "wf_action_busy must return to false so resolution buttons immediately light back up"
        );
        assert!(
            wf_can_run_after,
            "Primary Retry Step button must also be Ready again after cancelling post-block DA2 arbitration"
        );

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(db_path);
    }

    #[test]
    fn stage4a_slot_connect_blocks_concurrent_new_session_wipe_and_disconnect_aborts_inflight_connect() {
        let (store, db_path) = temp_store("stage4a_slot_connect_guard");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        let tmp_ws =
            std::env::temp_dir().join(format!("bridge_v2_s4a_conn_ws_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp_ws).expect("mkdir");
        let ws_str = tmp_ws.to_string_lossy().to_string();

        // Simulate an in-flight `Connecting` task on `Slot 3 · Neon` with generation=7 and existing conversation messages
        let aborted_flag = rt.simulate_inflight_slot_connect_for_test(
            SlotId::Neon,
            "agy-session-existing-7",
            7,
            "Important preserved Neon response in active transcript",
        );

        let snap_connecting = rt.snapshot();
        let neon_model = build_slot_model(snap_connecting.slot(SlotId::Neon), &snap_connecting);
        assert!(
            neon_model.is_connecting && neon_model.is_busy,
            "AgentSlotModel must expose is_connecting = true while Connecting so Agents UI shows Cancel Connect"
        );

        // 1. Concurrent `+ Tạo phiên mới...` MUST fail fast BEFORE wiping messages or bumping session_generation (`AUD-11`)
        let err_new = rt
            .create_new_session_for_slot(SlotId::Neon, ws_str.clone())
            .expect_err("create_new_session_for_slot must reject while Connecting");
        assert!(!err_new.is_empty());

        // 2. Concurrent `bind_and_connect_existing_session` MUST also fail fast without mutating generation or messages (`AUD-11`)
        let err_bind = rt
            .bind_and_connect_existing_session(
                SlotId::Neon,
                ws_str.clone(),
                "agy-other-session".into(),
                "Other Title".into(),
            )
            .expect_err("bind_and_connect_existing_session must reject while Connecting");
        assert!(!err_bind.is_empty());

        let snap_preserved = rt.snapshot();
        let neon_preserved = snap_preserved.slot(SlotId::Neon);
        assert_eq!(
            neon_preserved.session_generation, 7,
            "Failed concurrent session creation/bind must NEVER bump session_generation"
        );
        assert_eq!(neon_preserved.selected_session_id, "agy-session-existing-7");
        assert_eq!(
            neon_preserved.messages.len(),
            1,
            "Failed concurrent session creation/bind must NEVER wipe existing chat messages!"
        );
        assert_eq!(
            neon_preserved.messages[0].body,
            "Important preserved Neon response in active transcript"
        );

        // 3. Clicking `⏹ Hủy kết nối` (`disconnect_slot`) aborts the in-flight connect JoinHandle (`AUD-21`) and restores Disconnected cleanly
        rt.disconnect_slot(SlotId::Neon, &ws_str);
        for _ in 0..40 {
            if aborted_flag.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            aborted_flag.load(std::sync::atomic::Ordering::SeqCst),
            "disconnect_slot must abort the in-flight spawn_slot_connect task handle immediately"
        );
        let snap_disc = rt.snapshot();
        let neon_disc = snap_disc.slot(SlotId::Neon);
        assert_eq!(neon_disc.connection_state, SlotConnectionState::Disconnected);
        assert_eq!(neon_disc.selected_session_id, "agy-session-existing-7");
        assert_eq!(neon_disc.messages.len(), 1);
        let neon_model_after = build_slot_model(neon_disc, &snap_disc);
        assert!(!neon_model_after.is_connecting);
        assert!(!neon_model_after.is_busy);

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(db_path);
    }

    #[test]
    fn stage4a_workflow_button_busy_locks_and_shutdown_cancels_active_turns_within_timeout() {
        let (store, db_path) = temp_store("stage4a_wf_busy_and_shutdown");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        let tmp_ws =
            std::env::temp_dir().join(format!("bridge_v2_s4a_wf_ws_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join("src")).expect("mkdir");
        std::fs::write(tmp_ws.join("src").join("main.rs"), "fn main() {}\n").unwrap();
        let ws_str = tmp_ws.to_string_lossy().to_string();

        // 1. Empty runtime: wf_can_run_primary is false, wf_action_busy is false
        let (can_run_0, busy_0, _) = compute_workflow_run_controls(&rt.snapshot(), "Bridge V2");
        assert!(!can_run_0);
        assert!(!busy_0);

        rt.set_slot_connected_for_test(SlotId::Codex, "codex-s4a-3");
        rt.set_slot_connected_for_test(SlotId::Neon, "neon-s4a-3");
        rt.set_slot_connected_for_test(SlotId::Carbon, "carbon-s4a-3");

        let md_plan = "```bridge-plan\n{\"title\":\"Stage 4A Busy Lock Audit\",\"objective\":\"Verify primary button states\",\"target_paths\":[\"src/main.rs\"],\"include_survey\":false,\"complexity\":\"CX2\",\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\",\"steps_summary\":[\"Thực thi\",\"Kiểm chứng\",\"Duyệt kỹ thuật\"]}\n```";
        let (_, plan_opt) = extract_plan_from_markdown(md_plan, &ws_str);
        let (task, _ops, _) = rt
            .create_task_from_plan_proposal(&plan_opt.unwrap(), "Bridge V2", &ws_str, true, false)
            .expect("create ready task");

        // 2. Ready task with approved write scope: wf_can_run_primary == true, wf_action_busy == false
        let snap_ready = rt.snapshot();
        let (can_run_ready, busy_ready, _) =
            compute_workflow_run_controls(&snap_ready, "Bridge V2");
        assert!(can_run_ready);
        assert!(!busy_ready);

        // 3. When `orch_busy_action` is non-empty (e.g. button clicked `< 1ms` ago): `wf_can_run_primary == false`, `wf_action_busy == true`
        let mut snap_orch_busy = snap_ready.clone();
        snap_orch_busy.orch_busy_action = "dispatching".into();
        let (can_run_ob, busy_ob, lbl_ob) =
            compute_workflow_run_controls(&snap_orch_busy, "Bridge V2");
        assert!(!can_run_ob);
        assert!(busy_ob);
        assert!(!lbl_ob.is_empty());

        // 4. When task is `Running`: `wf_can_run_primary == false`, `wf_action_busy == true`
        let mut snap_running = snap_ready.clone();
        snap_running.orchestration.control.control_state = OrchestrationControlState::Running;
        snap_running.orchestration.control.active_execution_op_id = Some("OP-01".into());
        let (can_run_running, busy_running, _) =
            compute_workflow_run_controls(&snap_running, "Bridge V2");
        assert!(!can_run_running);
        assert!(busy_running);

        // 5. When `CancelRequested` or any slot is `Cancelling`: `is_cancelling == true` and `can_cancel == false` (disables duplicate Cancel spam!)
        let mut snap_cancelling = snap_running.clone();
        snap_cancelling.orchestration.control.control_state =
            OrchestrationControlState::CancelRequested;
        let hdr_cancelling = compute_header_orch_controls(&snap_cancelling);
        assert!(hdr_cancelling.controls_active);
        assert!(hdr_cancelling.is_cancelling);
        assert!(
            !hdr_cancelling.can_cancel,
            "Header Cancel button must disable (`can_cancel == false`) while `is_cancelling == true`"
        );

        let mut snap_slot_cancelling = snap_ready.clone();
        snap_slot_cancelling.slot_mut(SlotId::Neon).operation_state =
            SlotOperationState::Cancelling;
        let hdr_slot_cancelling = compute_header_orch_controls(&snap_slot_cancelling);
        assert!(hdr_slot_cancelling.is_cancelling);
        assert!(!hdr_slot_cancelling.can_cancel);

        // 6. When task requires mandatory `reassessment` or is `Completed`: `wf_can_run_primary == false`
        let mut snap_reassess = snap_ready.clone();
        if let Some(t_mut) = snap_reassess
            .orchestration
            .tasks
            .iter_mut()
            .find(|t| t.task_id == task.task_id)
        {
            t_mut.reassessment_required = true;
            t_mut.reassessment_completed = false;
        }
        let (can_run_reassess, busy_reassess, _) =
            compute_workflow_run_controls(&snap_reassess, "Bridge V2");
        assert!(!can_run_reassess);
        assert!(!busy_reassess);

        let mut snap_completed = snap_ready.clone();
        if let Some(t_mut) = snap_completed
            .orchestration
            .tasks
            .iter_mut()
            .find(|t| t.task_id == task.task_id)
        {
            t_mut.state = TaskState::Completed;
        }
        let (can_run_done, _, _) = compute_workflow_run_controls(&snap_completed, "Bridge V2");
        assert!(!can_run_done);

        // 7. `shutdown_all()` with an active in-flight turn cancel token fires cancel immediately and finishes in < 3.5s (`AUD-16`)
        let cancel_rx = rt.register_dummy_active_turn_cancel_for_test(SlotId::Neon);
        let t_shutdown = std::time::Instant::now();
        rt.shutdown_all();
        let shutdown_elapsed = t_shutdown.elapsed();
        assert!(
            shutdown_elapsed < std::time::Duration::from_millis(3500),
            "shutdown_all() must bound teardown within <= 3s timeout, took {:?}",
            shutdown_elapsed
        );
        assert!(
            cancel_rx.blocking_recv().is_ok(),
            "shutdown_all() must fire active turn cancel tokens before closing handles"
        );

        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(db_path);
    }

    #[test]
    fn stage4b_persistent_sqlite_connection_handles_concurrent_multithread_writes_and_o1_journal_prune() {
        let (store, db_path) = temp_store("stage4b_concurrent_sqlite_wal");
        // Set bounded journal cap = 200 rows (clamped minimum of 200..=20,000) to exercise O(1) PK range pruning under concurrency!
        store
            .set_app_setting("max_retained_journal_rows", "200")
            .expect("set max_retained_journal_rows = 200");

        let mut handles = Vec::new();
        for tid in 0..8usize {
            let st = store.clone();
            handles.push(std::thread::spawn(move || {
                for step in 0..45usize {
                    st.append_journal(
                        "neon",
                        "CONCURRENT-WAL",
                        &format!("thread={} step={}", tid, step),
                    )
                    .expect("concurrent append_journal must never hit SQLITE_BUSY or deadlock");

                    if step % 9 == 0 {
                        st.set_app_setting(
                            "keep_logs_days",
                            if (tid + step) % 2 == 0 { "30d" } else { "90d" },
                        )
                        .expect("concurrent set_app_setting must never self-deadlock");
                    }

                    let msg = storage::PersistedMessageRecord {
                        provider: "agy".into(),
                        native_session_id: format!("sess-t{}", tid),
                        slot_id: "neon".into(),
                        message_uid: format!("uid-t{}-s{}", tid, step),
                        native_turn_id: format!("turn-{}", step),
                        native_item_id: String::new(),
                        operation_id: String::new(),
                        role: "agent".into(),
                        author: "Neon".into(),
                        meta: "12:00".into(),
                        content_md: format!("Concurrent WAL msg t={} s={}", tid, step),
                        seq_order: ((step + 1) * 10) as i64,
                        status: "completed".into(),
                        provenance: "bridge_local".into(),
                        created_at: "2026-12-14T00:00:00Z".into(),
                    };
                    st.upsert_conversation_message(&msg)
                        .expect("concurrent upsert_conversation_message");

                    let cfg = st
                        .load_app_settings()
                        .expect("concurrent load_app_settings");
                    assert_eq!(cfg.max_retained_journal_rows, 200);
                }
            }));
        }

        for h in handles {
            h.join()
                .expect("all 8 concurrent SQLite worker threads must complete cleanly without panic or deadlock");
        }

        // Verify all 8 * 45 = 360 messages persisted intact across sessions
        for tid in 0..8usize {
            let msgs = store
                .load_conversation_messages("agy", &format!("sess-t{}", tid), 100)
                .expect("load session messages");
            assert_eq!(msgs.len(), 45);
        }

        // Verify O(1) `DELETE FROM slot_journal WHERE id <= ?1` retained <= 200 latest journal rows (out of >360 inserted)
        let journal_count = store
            .count_slot_journal_rows()
            .expect("count_slot_journal_rows");
        assert!(
            journal_count <= 200 && journal_count >= 195,
            "O(1) slot_journal pruning must cap rows at max_retained_journal_rows=200, got {}",
            journal_count
        );

        drop(store);
        let _ = std::fs::remove_file(&db_path);
    }

    #[test]
    fn stage4b_plan_extraction_cache_and_zero_disk_ui_projection_preserve_fast_accept_and_coalescing() {
        let (store, db_path) = temp_store("stage4b_plan_cache_cached_fs_coalescing");
        let tmp_ws =
            std::env::temp_dir().join(format!("bridge_v2_s4b_ws_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join(".git")).expect("mkdir .git");
        std::fs::create_dir_all(tmp_ws.join("src")).expect("mkdir src");
        std::fs::write(tmp_ws.join("src").join("feature.rs"), "pub fn ready() -> bool { true }\n")
            .expect("seed feature.rs");
        let ws_str = tmp_ws.to_string_lossy().to_string();

        // 1. Verify `MarkdownRenderCache::get_or_extract_plan` caches completed Codex plans deterministically
        let mut md_cache = MarkdownRenderCache::default();
        let plan_md = "Here is the plan:\n```bridge-plan\n{\"title\":\"Stage 4B Cached Plan\",\"objective\":\"Zero disk I/O in projection\",\"target_paths\":[\"src/feature.rs\"],\"include_survey\":false,\"complexity\":\"CX2\",\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\",\"steps_summary\":[\"Implement\",\"Verify\",\"Tech Review\"]}\n```";
        let (prose1, p1) = md_cache.get_or_extract_plan(101, plan_md, &ws_str);
        assert!(p1.is_some());
        assert!(!prose1.contains("bridge-plan"));
        assert_eq!(md_cache.plan_cache_stats(), (0, 1, 1));

        // Second & third lookups with identical `(msg_id, body.len(), workspace_path)` MUST be 100% cache hits!
        let (prose2, p2) = md_cache.get_or_extract_plan(101, plan_md, &ws_str);
        let (_, p3) = md_cache.get_or_extract_plan(101, plan_md, &ws_str);
        assert_eq!(prose1, prose2);
        assert_eq!(p1.as_ref().unwrap().plan_uid, p2.as_ref().unwrap().plan_uid);
        assert!(p3.is_some());
        assert_eq!(md_cache.plan_cache_stats(), (2, 1, 1));

        // Changing `body.len()` or `workspace_path` invalidates cleanly and records a cache miss
        let plan_md_extended = format!("{}\n\nExtra note.", plan_md);
        let (_, p4) = md_cache.get_or_extract_plan(101, &plan_md_extended, &ws_str);
        assert!(p4.is_some());
        assert_eq!(md_cache.plan_cache_stats(), (2, 2, 2));

        // 2. Verify `refresh_cached_workspace_fs_info` populates `cached_fs` accurately and `can_fast_accept_verified_task`
        //    reads strictly from `snap.cached_fs` with ZERO live `std::fs` calls!
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        let reg_proj = rt
            .register_project("Stage4BRepo", &ws_str, true)
            .expect("register git repo project");
        assert!(reg_proj.is_selected);

        rt.set_slot_connected_for_test(SlotId::Codex, "codex-s4b");
        rt.set_slot_connected_for_test(SlotId::Neon, "neon-s4b");
        rt.set_slot_connected_for_test(SlotId::Carbon, "carbon-s4b");

        let _ = rt.ensure_active_project_bridge_gitignore().expect("gitignore");
        let (task, ops, _) = rt
            .create_task_from_plan_proposal(p1.as_ref().unwrap(), "Stage4BRepo", &ws_str, true, false)
            .expect("create planned task");

        let snap_proj = rt.snapshot();
        assert!(snap_proj.cached_fs.active_is_git_repo);
        assert_eq!(
            snap_proj.cached_fs.gitignore_status,
            GitignoreBridgeStatus::Ignored
        );
        assert!(snap_proj.cached_fs.exported_plan_folders_count >= 1);
        assert!(snap_proj.cached_fs.ready_target_task_ids.contains(&task.task_id));
        let sidebar_projs = project_sidebar_models(&snap_proj);
        assert!(
            sidebar_projs
                .iter()
                .any(|pm| pm.id.as_str() == reg_proj.project_id && pm.status_label.as_str() == "Kho Git")
        );

        // Drive Step 1 (Implement) -> Step 2 (Carbon IndependentVerification PASS) -> Step 3 (Codex TechReview REVISE x1 -> queued revision)
        let h1 = rt
            .dispatch_orchestrated_operation_atomic(&ops[0].operation_id, false, false)
            .expect("dispatch step 1");
        std::fs::write(
            tmp_ws.join("src").join("feature.rs"),
            "pub fn ready() -> bool { true }\n// implemented\n",
        )
        .unwrap();
        rt.finalize_orchestrated_operation(
            &ops[0].operation_id,
            &h1.attempt_id,
            adapters::TurnEndKind::Completed,
            "Implemented feature.rs".into(),
            None,
            None,
            true,
            None,
        )
        .expect("finalize step 1");

        let h2 = rt
            .dispatch_orchestrated_operation_atomic(&ops[1].operation_id, false, false)
            .expect("dispatch carbon verify");
        rt.finalize_orchestrated_operation(
            &ops[1].operation_id,
            &h2.attempt_id,
            adapters::TurnEndKind::Completed,
            "Independent verification green.\nVERDICT: PASS".into(),
            None,
            None,
            true,
            None,
        )
        .expect("finalize carbon verify PASS");

        let h3 = rt
            .dispatch_orchestrated_operation_atomic(&ops[2].operation_id, false, false)
            .expect("dispatch codex tech review");
        rt.finalize_orchestrated_operation(
            &ops[2].operation_id,
            &h3.attempt_id,
            adapters::TurnEndKind::Completed,
            "Minor style nit.\nVERDICT: REVISE — optional comment tweak".into(),
            None,
            None,
            true,
            None,
        )
        .expect("finalize codex tech review REVISE");

        // Prove `can_fast_accept_verified_task` uses `snap.cached_fs.ready_target_task_ids` (zero live `std::fs`!)
        let mut snap_after_rev = rt.snapshot();
        assert!(runtime::can_fast_accept_verified_task(&snap_after_rev, &task.task_id));
        snap_after_rev.cached_fs.ready_target_task_ids.clear();
        assert!(
            !runtime::can_fast_accept_verified_task(&snap_after_rev, &task.task_id),
            "can_fast_accept_verified_task must read strictly from cached_fs.ready_target_task_ids without touching disk!"
        );

        // 3. Verify 60fps `CoalescedUiSyncQueue` coalesces 50 rapid streaming deltas into 1 UI drain while preserving completion notification!
        let queue = CoalescedUiSyncQueue::new();
        let base_snap = rt.snapshot();
        queue.seed_from_snapshot(&base_snap);

        let mut scheduled_callbacks = 0usize;
        for tok in 0..50usize {
            let mut s_stream = base_snap.clone();
            s_stream.slot_mut(SlotId::Hydrogen).operation_state = SlotOperationState::Sending;
            s_stream.slot_mut(SlotId::Hydrogen).messages.push(runtime::LiveMessage {
                id: 900,
                message_uid: "stream-900".into(),
                native_turn_id: "t-900".into(),
                native_item_id: String::new(),
                slot_id: "hydrogen".into(),
                sender_kind: "agent".into(),
                author: "Hydrogen".into(),
                model_badge: "Gemini 4 Hydrogen".into(),
                meta: "Streaming".into(),
                body: format!("Token delta #{}", tok),
                provenance: "native".into(),
                status: "streaming".into(),
                status_text: String::new(),
                streaming: true,
                seq_order: 10,
                created_at_ms: 1_700_000_000_000,
            });
            if queue.push_snapshot(s_stream) {
                scheduled_callbacks += 1;
            }
        }
        // Now push the turn-completed snapshot AND another idle status snapshot BEFORE the UI event loop drains!
        let mut s_done = base_snap.clone();
        s_done.slot_mut(SlotId::Hydrogen).operation_state = SlotOperationState::Idle;
        s_done.slot_mut(SlotId::Hydrogen).messages.push(runtime::LiveMessage {
            id: 900,
            message_uid: "stream-900".into(),
            native_turn_id: "t-900".into(),
            native_item_id: String::new(),
            slot_id: "hydrogen".into(),
            sender_kind: "agent".into(),
            author: "Hydrogen".into(),
            model_badge: "Gemini 4 Hydrogen".into(),
            meta: "Done".into(),
            body: "Final completed Hydrogen answer".into(),
            provenance: "native".into(),
            status: "completed".into(),
            status_text: String::new(),
            streaming: false,
            seq_order: 10,
            created_at_ms: 1_700_000_000_000,
        });
        if queue.push_snapshot(s_done.clone()) {
            scheduled_callbacks += 1;
        }
        let mut s_trailing = s_done;
        s_trailing.quota_refreshing = false;
        if queue.push_snapshot(s_trailing) {
            scheduled_callbacks += 1;
        }

        assert_eq!(
            scheduled_callbacks, 1,
            "52 rapid snapshots before event-loop drain MUST coalesce into exactly 1 scheduled UI frame!"
        );
        let (drained_snap, drained_notifs) = queue.drain_frame();
        assert!(drained_snap.is_some());
        assert_eq!(
            drained_snap.unwrap().slot(SlotId::Hydrogen).messages[0].body,
            "Final completed Hydrogen answer"
        );
        assert_eq!(
            drained_notifs.len(),
            1,
            "Completion toast/chime event MUST be preserved even when intermediate streaming & trailing snapshots coalesce!"
        );
        assert!(drained_notifs[0].title.contains("Hydrogen"));

        // Subsequent emission after `drain_frame()` schedules a fresh frame cleanly
        assert!(queue.push_snapshot(rt.snapshot()));

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(db_path);
    }

    #[test]
    fn item1_revise_windows_banner_jump_aligns_target_step_from_scrolled_view_without_side_effects() {
        let (store, db_path) = temp_store("item1_revise_win_banner_jump");
        let tmp_ws =
            std::env::temp_dir().join(format!("bridge_v2_item1_rev_ws_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join(".git")).expect("mkdir .git");
        std::fs::create_dir_all(tmp_ws.join("src")).expect("mkdir src");
        std::fs::write(tmp_ws.join("src").join("s1.rs"), "pub fn s1() {}\n").unwrap();
        std::fs::write(tmp_ws.join("src").join("s2.rs"), "pub fn s2() {}\n").unwrap();
        std::fs::write(tmp_ws.join("src").join("s3.rs"), "pub fn s3() {}\n").unwrap();
        std::fs::write(tmp_ws.join("src").join("s4.rs"), "pub fn s4() {}\n").unwrap();
        let ws_str = tmp_ws.to_string_lossy().to_string();

        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        let _ = rt
            .register_project("WinJumpRepo", &ws_str, true)
            .expect("register project");
        rt.set_slot_connected_for_test(SlotId::Codex, "codex-wj");
        rt.set_slot_connected_for_test(SlotId::Neon, "neon-wj");
        rt.set_slot_connected_for_test(SlotId::Carbon, "carbon-wj");

        // Create a 4-step workflow group (Steps 1..4)
        let plan_md = "Plan:\n```bridge-plan\n{\"title\":\"Đối chiếu bản xuất với Preview\",\"objective\":\"Test 4-step banner jump\",\"target_paths\":[\"src/s1.rs\",\"src/s2.rs\",\"src/s3.rs\",\"src/s4.rs\"],\"include_survey\":false,\"complexity\":\"CX2\",\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\",\"steps_summary\":[\"S1\",\"S2\",\"S3\",\"S4\"],\"tasks\":[{\"id\":\"T01\",\"title\":\"Chuẩn bị dữ liệu\",\"objective\":\"Step 1\",\"target_paths\":[\"src/s1.rs\"],\"depends_on\":[]},{\"id\":\"T02\",\"title\":\"Kiểm tra hình ảnh\",\"objective\":\"Step 2\",\"target_paths\":[\"src/s2.rs\"],\"depends_on\":[\"T01\"]},{\"id\":\"T03\",\"title\":\"Kiểm tra âm thanh\",\"objective\":\"Step 3\",\"target_paths\":[\"src/s3.rs\"],\"depends_on\":[\"T02\"]},{\"id\":\"T04\",\"title\":\"Kiểm tra màu video khi xuất\",\"objective\":\"Step 4\",\"target_paths\":[\"src/s4.rs\"],\"depends_on\":[\"T03\"]}]}\n```";
        let (_, plan_opt) = extract_plan_from_markdown(plan_md, &ws_str);
        let plan = plan_opt.expect("valid 4-task plan");
        let _ = rt
            .create_task_from_plan_proposal(&plan, "WinJumpRepo", &ws_str, true, false)
            .expect("create 4-step task chain");

        let mut tasks_initial = rt.snapshot().orchestration.tasks.clone();
        assert_eq!(tasks_initial.len(), 4);
        tasks_initial.sort_by_key(|t| {
            if t.title.starts_with("[1/4]") {
                1
            } else if t.title.starts_with("[2/4]") {
                2
            } else if t.title.starts_with("[3/4]") {
                3
            } else {
                4
            }
        });
        let step1_id = tasks_initial[0].task_id.clone();
        let step4_id = tasks_initial[3].task_id.clone();

        // Complete Steps 1..3 cleanly (Implement -> Carbon PASS -> Codex Tech Accept -> User Accept)
        for idx in 0..3 {
            let tid = tasks_initial[idx].task_id.clone();
            let file_name = format!("s{}.rs", idx + 1);
            let mut t_ops: Vec<_> = rt
                .snapshot()
                .orchestration
                .operations
                .iter()
                .filter(|o| o.task_id == tid)
                .cloned()
                .collect();
            t_ops.sort_by_key(|o| o.sequence_order);
            let h_imp = rt
                .dispatch_orchestrated_operation_atomic(&t_ops[0].operation_id, false, false)
                .expect("dispatch impl");
            std::fs::write(
                tmp_ws.join("src").join(&file_name),
                format!("pub fn s{}() {{ /* done */ }}\n", idx + 1),
            )
            .unwrap();
            rt.finalize_orchestrated_operation(
                &t_ops[0].operation_id,
                &h_imp.attempt_id,
                adapters::TurnEndKind::Completed,
                "Implemented target cleanly.".into(),
                None,
                None,
                true,
                None,
            )
            .unwrap();
            let h_ver = rt
                .dispatch_orchestrated_operation_atomic(&t_ops[1].operation_id, false, false)
                .expect("dispatch verify");
            rt.finalize_orchestrated_operation(
                &t_ops[1].operation_id,
                &h_ver.attempt_id,
                adapters::TurnEndKind::Completed,
                "Kiểm chứng đạt, không cần bổ sung.\nVERDICT: PASS".into(),
                None,
                None,
                true,
                None,
            )
            .unwrap();
            let h_rev = rt
                .dispatch_orchestrated_operation_atomic(&t_ops[2].operation_id, false, false)
                .expect("dispatch review");
            rt.finalize_orchestrated_operation(
                &t_ops[2].operation_id,
                &h_rev.attempt_id,
                adapters::TurnEndKind::Completed,
                "VERDICT: PASS".into(),
                None,
                None,
                true,
                None,
            )
            .unwrap();
            rt.accept_task_technically(&tid).unwrap();
            rt.accept_task_as_user(&tid).unwrap();
        }

        // Now drive Step 4 into a blocked verification FAIL with a concrete fix proposal!
        let mut step4_ops: Vec<_> = rt
            .snapshot()
            .orchestration
            .operations
            .iter()
            .filter(|o| o.task_id == step4_id)
            .cloned()
            .collect();
        step4_ops.sort_by_key(|o| o.sequence_order);
        let h4_imp = rt
            .dispatch_orchestrated_operation_atomic(&step4_ops[0].operation_id, false, false)
            .unwrap();
        std::fs::write(
            tmp_ws.join("src").join("s4.rs"),
            "pub fn s4() { /* color draft */ }\n",
        )
        .unwrap();
        rt.finalize_orchestrated_operation(
            &step4_ops[0].operation_id,
            &h4_imp.attempt_id,
            adapters::TurnEndKind::Completed,
            "Đã xuất thử 1080p.".into(),
            None,
            None,
            true,
            None,
        )
        .unwrap();
        let h4_ver = rt
            .dispatch_orchestrated_operation_atomic(&step4_ops[1].operation_id, false, false)
            .unwrap();
        rt.finalize_orchestrated_operation(
            &step4_ops[1].operation_id,
            &h4_ver.attempt_id,
            adapters::TurnEndKind::Completed,
            "Video xuất thử vẫn bị lệch màu\nMàu đỏ tối hơn bản xem trước khoảng 8%.\nĐề nghị: Cập nhật ma trận màu BT.709 trong src/s4.rs trước khi xuất.\nVERDICT: FAIL — Lệch màu đỏ".into(),
            None,
            None,
            true,
            None,
        )
        .unwrap();

        // User explicitly selects Step 1 (`Completed`) while Step 4 is the step needing attention!
        rt.select_orchestrated_task(&step1_id).expect("select step 1");
        let snap_before = rt.snapshot();
        assert_eq!(snap_before.orchestration.control.active_task_id, step1_id);
        let approvals_before = snap_before.governance.approvals.len();
        let ops_count_before = snap_before.orchestration.operations.len();

        let proj_tasks: Vec<_> = snap_before.orchestration.tasks.iter().collect();
        let active_step1 = proj_tasks
            .iter()
            .copied()
            .find(|t| t.task_id == step1_id)
            .unwrap();
        let group = mobile_sync::dto::project_shared_workflow_group(
            &snap_before,
            &proj_tasks,
            Some(active_step1),
            false,
            true,
        );
        assert_eq!(group.completed_steps, 3);
        assert_eq!(group.total_steps, 4);
        assert_eq!(group.attention_step_number, 4);
        assert_eq!(group.attention_task_id, step4_id);
        assert_eq!(group.attention_callout, "Đang chờ bạn xử lý bước 4.");

        // Step 1's PASS report contains "không cần bổ sung" -> MUST NOT expose "Xem đề nghị sửa"!
        assert!(!group.steps[0].has_fix_proposal);
        assert!(group.steps[0].fix_proposal_text.is_empty());
        // Step 4's active FAIL report DOES expose ONLY the isolated fix proposal (without VERDICT line)!
        assert!(group.steps[3].has_fix_proposal);
        assert_eq!(
            group.steps[3].fix_proposal_text,
            "Đề nghị: Cập nhật ma trận màu BT.709 trong src/s4.rs trước khi xuất."
        );

        // Simulate horizontal tree layout (`step_top_y = 56.0`, `step_stride_y = 82.0`) scrolled way off-screen (`pan_y = -680.0`) while viewing Step 1:
        let step_top_y = 56.0_f32;
        let step_stride_y = 82.0_f32;
        let mut tree_st = WorkflowTreeUiState {
            view_all_project_steps: false,
            expanded_step_task_id: step1_id.clone(),
            selected_turn_id: "turn-old".into(),
            explicitly_deselected: false,
            pending_deep_link_step: false,
            last_context_key: "WinJumpRepo".into(),
            rendered_nodes_meta: group
                .steps
                .iter()
                .enumerate()
                .map(|(idx, s)| {
                    (
                        format!("step:{}", s.task_id),
                        s.task_id.clone(),
                        "step".to_string(),
                        step_top_y + (idx as f32) * step_stride_y,
                    )
                })
                .collect(),
            attention_task_id: group.attention_task_id.clone(),
        };

        // User clicks the warning banner (`select-node(-2)`) after vertical wheel scroll!
        let (focused_tid, jump_pan_y) =
            apply_warning_banner_jump_in_tree_state(&mut tree_st, 100).expect("banner jump target");
        assert_eq!(focused_tid, step4_id);
        assert_eq!(tree_st.expanded_step_task_id, step4_id);
        assert!(tree_st.selected_turn_id.is_empty());
        assert!(!tree_st.explicitly_deselected);

        // Step 4 is at `y = 56 + 3 * 82 = 302.0`. With unified `pan-y = jump_pan_y` (no nested ScrollView offset!),
        // Step 4 lands directly at `302.0 + (-218.0) = 84.0px` from top of the viewport!
        let step4_y = step_top_y + 3.0 * step_stride_y;
        assert!((step4_y - 302.0).abs() < 0.01);
        assert!((jump_pan_y - (-218.0)).abs() < 0.01);
        let visible_viewport_y = step4_y + jump_pan_y;
        assert!(
            (visible_viewport_y - 84.0).abs() < 0.01,
            "Step 4 must be brought directly into visible viewport at y=84px, got {}",
            visible_viewport_y
        );

        // Synchronize active task just like `on_select_workflow_node(-2)` so subsequent banner actions target Step 4 (never Step 1),
        // and verify ZERO permissions were granted and ZERO operations were started/mutated!
        rt.select_orchestrated_task(&focused_tid).expect("focus step 4");
        let snap_after = rt.snapshot();
        assert_eq!(snap_after.orchestration.control.active_task_id, step4_id);
        assert_eq!(snap_after.governance.approvals.len(), approvals_before);
        assert_eq!(snap_after.orchestration.operations.len(), ops_count_before);
        assert_eq!(snap_after.active_operations(), 0);

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(db_path);
    }

    #[test]
    fn item2a_bounded_chat_window_and_prepend_expansion_preserve_all_464_messages() {
        let msgs: Vec<runtime::LiveMessage> = (1..=464u64)
            .map(|i| runtime::LiveMessage {
                id: i,
                message_uid: format!("uid-{}", i),
                native_turn_id: format!("turn-{}", i),
                native_item_id: String::new(),
                slot_id: "codex".into(),
                sender_kind: if i % 2 == 0 { "agent" } else { "you" }.into(),
                author: if i % 2 == 0 { "Codex" } else { "You" }.into(),
                model_badge: String::new(),
                meta: "Done".into(),
                body: format!("Message #{}", i),
                provenance: "native".into(),
                status: "completed".into(),
                status_text: String::new(),
                streaming: false,
                seq_order: i as i64,
                created_at_ms: 1_700_000_000_000 + (i as i64) * 1000,
            })
            .collect();

        let mut track = InteractionScrollTrack::default();
        let lim0 = track.current_window_limit(SlotId::Codex, "group_all:s1");
        assert_eq!(lim0, CHAT_INITIAL_VISIBLE_WINDOW);
        let (vis0, hidden0) = slice_visible_chat_window(&msgs, lim0);
        assert_eq!(vis0.len(), 40);
        assert_eq!(hidden0, 424);
        assert_eq!(vis0.first().unwrap().id, 425);
        assert_eq!(vis0.last().unwrap().id, 464);

        let sync0 = track.observe(SlotId::Codex, "group_all:s1", vis0, 0, 0);
        assert!(sync0.conversation_changed);
        assert!(sync0.messages_changed);
        assert!(!sync0.prepended);

        // User clicks "Tải tin nhắn cũ hơn" -> expands by 40, triggers `prepended == true` for scroll anchor preservation!
        let lim1 = track.expand_visible_window(CHAT_LOAD_OLDER_STEP);
        assert_eq!(lim1, 80);
        let (vis1, hidden1) = slice_visible_chat_window(&msgs, lim1);
        assert_eq!(vis1.len(), 80);
        assert_eq!(hidden1, 384);
        assert_eq!(vis1.first().unwrap().id, 385);
        let sync1 = track.observe(SlotId::Codex, "group_all:s1", vis1, 0, 0);
        assert!(!sync1.conversation_changed);
        assert!(sync1.messages_changed);
        assert!(sync1.prepended);

        // Expanding until all 464 messages are visible reaches id 1 with 0 hidden!
        let (vis_all, hidden_all) = slice_visible_chat_window(&msgs, 500);
        assert_eq!(vis_all.len(), 464);
        assert_eq!(hidden_all, 0);
        assert_eq!(vis_all.first().unwrap().id, 1);

        // Switching conversation resets window back to 40 cleanly
        let lim_reset = track.current_window_limit(SlotId::Neon, "neon-s2");
        assert_eq!(lim_reset, CHAT_INITIAL_VISIBLE_WINDOW);
    }

    #[test]
    fn item2a_r1_disk_sha_refresh_serializes_with_runtime_and_never_overwrites_newer_state() {
        let (store, p) = temp_store("m2a_f1_r1_serialize");
        let rt = Arc::new(RuntimeManager::new(store, Arc::new(|_| {})).expect("rt"));
        let queue = Arc::new(CoalescedUiSyncQueue::new());
        queue.bind_runtime(Arc::clone(&rt));

        // 1. Create a pre-cloned older snapshot (simulating `RuntimeManager::emit()` cloning `Running`
        //    and pausing before acquiring `sync_order_lock`).
        let _ = rt.update_app_setting("language", "en");
        let mut snap_running_held = rt.snapshot();
        snap_running_held.orchestration.control.control_state =
            orchestration::OrchestrationControlState::Running;
        assert_eq!(snap_running_held.app_settings.language, "en");

        // 2. Runtime advances to `Completed` ("vi" / Idle) BEFORE the held `Running` snapshot enters `push_snapshot`.
        let _ = rt.update_app_setting("language", "vi");
        let snap_completed_live = rt.snapshot();
        assert_eq!(snap_completed_live.app_settings.language, "vi");

        // 3. Background disk-SHA refresh runs first -> emits `Completed` ("vi").
        let sha_synced = queue.refresh_mobile_projection_serialized(|| rt.snapshot(), None);
        assert_eq!(sha_synced.app_settings.language, "vi");

        // 4. NOW the late pre-cloned `snap_running_held` ("en" / Running) finally enters `push_snapshot`!
        //    Because `push_snapshot` resolves the authoritative snapshot from `runtime_ref` under `sync_order_lock`,
        //    it MUST keep `Completed` ("vi") and NEVER regress `latest_snap` or MobileSync to `Running` ("en")!
        let _ = queue.push_snapshot(snap_running_held.clone());
        let (drained, _) = queue.drain_frame();
        let drained_snap = drained.expect("drained frame");
        assert_eq!(
            drained_snap.app_settings.language, "vi",
            "Late pre-cloned Running snapshot entering push_snapshot must NEVER overwrite Completed state"
        );
        assert_ne!(
            drained_snap.orchestration.control.control_state,
            orchestration::OrchestrationControlState::Running
        );

        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn item2b_incremental_streaming_tail_update_and_load_older_preserve_history() {
        let ids_40: Vec<u64> = (425..=464).collect();
        assert_eq!(
            plan_chat_model_update(1, 1, 0x1234, 0x1234, &ids_40, &ids_40),
            ChatModelUpdatePlan::UpdateTailInPlace(39)
        );
        let mut ids_41 = ids_40.clone();
        ids_41.push(465);
        assert_eq!(
            plan_chat_model_update(1, 1, 0x1234, 0x1234, &ids_40, &ids_41),
            ChatModelUpdatePlan::AppendTail(40)
        );
        let ids_81: Vec<u64> = (385..=465).collect();
        assert_eq!(
            plan_chat_model_update(1, 1, 0x1234, 0x1234, &ids_41, &ids_81),
            ChatModelUpdatePlan::FullRebuild
        );

        let mut track = InteractionScrollTrack::default();
        let make_msgs = |range: std::ops::RangeInclusive<u64>, tail_len: usize| -> Vec<runtime::LiveMessage> {
            range
                .map(|id| runtime::LiveMessage {
                    id,
                    message_uid: format!("u{}", id),
                    native_turn_id: String::new(),
                    native_item_id: String::new(),
                    slot_id: "codex".into(),
                    sender_kind: "agent".into(),
                    author: "Codex".into(),
                    model_badge: String::new(),
                    meta: String::new(),
                    body: if id == 465 { "x".repeat(tail_len) } else { format!("m{}", id) },
                    provenance: "bridge_local".into(),
                    status: "completed".into(),
                    status_text: String::new(),
                    streaming: id == 465,
                    seq_order: id as i64,
                    created_at_ms: 1_700_000_000_000 + (id as i64) * 1000,
                })
                .collect()
        };
        let initial = make_msgs(425..=465, 10);
        assert!(track.observe(SlotId::Codex, "group_all:s1", &initial, 0, 0).conversation_changed);
        let streamed = make_msgs(425..=465, 50);
        let r1 = track.observe(SlotId::Codex, "group_all:s1", &streamed, 0, 0);
        assert!(!r1.prepended);
        assert!(r1.appended_or_streamed);
        let prepended_during_stream = make_msgs(385..=465, 90);
        let r2 = track.observe(SlotId::Codex, "group_all:s1", &prepended_during_stream, 0, 0);
        assert!(r2.prepended, "Prepend anchor must trigger when loading older history during streaming");
    }

    #[test]
    fn item3_notifications_vietnamese_gating_dedup_deep_link_and_flowcard_step_jump() {
        let (store, db_path) = temp_store("item3_notif");
        let rt = Arc::new(RuntimeManager::new(store, Arc::new(|_| {})).expect("rt init"));
        let mut tracker = NotificationTracker::default();

        let mut snap = rt.snapshot();
        snap.app_settings.language = "vi".into();
        tracker.seed_from_snapshot(&snap);
        assert!(tracker.observe(&snap).is_empty());

        // 1. Codex replies WITH a workflow plan -> EXACTLY ONE notification titled "Có kế hoạch mới cần bạn xem"
        snap.slot_mut(SlotId::Codex).operation_state = SlotOperationState::Sending;
        assert!(tracker.observe(&snap).is_empty());

        let plan_md = "Tôi đã chuẩn bị kế hoạch mới:\n```bridge-plan\n{\"title\":\"Kiểm tra màu\",\"objective\":\"Đối chiếu màu video\",\"target_paths\":[\"src/video.ts\"],\"steps_summary\":[\"Kiểm tra màu\"]}\n```";
        snap.slot_mut(SlotId::Codex).messages.push(runtime::LiveMessage {
            id: 9001,
            message_uid: "codex-plan-1".into(),
            native_turn_id: "t-plan-1".into(),
            native_item_id: String::new(),
            slot_id: "codex".into(),
            sender_kind: "agent".into(),
            author: "Codex".into(),
            model_badge: "gpt-6.2-sol".into(),
            meta: String::new(),
            body: plan_md.into(),
            provenance: "bridge_local".into(),
            status: "completed".into(),
            status_text: String::new(),
            streaming: false,
            seq_order: 100,
            created_at_ms: 1_700_000_000_000,
        });
        snap.slot_mut(SlotId::Codex).operation_state = SlotOperationState::Idle;
        let evs_plan = tracker.observe(&snap);
        assert_eq!(evs_plan.len(), 1);
        assert_eq!(evs_plan[0].title, "Có kế hoạch mới cần bạn xem");
        assert!(evs_plan[0].allow_sound_and_lockscreen);
        assert_eq!(evs_plan[0].target_page, 0);
        assert_eq!(evs_plan[0].target_slot, 0);
        assert!(!evs_plan[0].target_plan_uid.is_empty());

        let ntfy_plan = mobile_sync::ntfy::build_ntfy_push_payload(
            "bridge-test",
            &evs_plan[0].tone,
            &evs_plan[0].title,
            &evs_plan[0].body,
            evs_plan[0].target_page,
            evs_plan[0].target_slot,
            &evs_plan[0].target_task_id,
            &evs_plan[0].target_plan_uid,
            10,
            true,
        );
        assert!(ntfy_plan.click.contains("page=0&slot=0"));
        assert!(ntfy_plan.click.contains(&format!("plan={}", evs_plan[0].target_plan_uid)));

        // 2. Auto-retry and auto-step transition in SelectedTaskExecution -> SILENT in-app only (`allow_sound_and_lockscreen == false`)
        let tmp_ws = std::env::temp_dir().join(format!("bridge_v2_item3_ws_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join("src")).unwrap();
        std::fs::write(tmp_ws.join("src").join("video.ts"), "export const ok = true;\n").unwrap();
        let ws_str = tmp_ws.to_string_lossy().to_string();
        let (task, _ops) = rt
            .create_orchestrated_task(
                "Kiểm tra màu video".into(),
                "Xác minh thông báo Mục 3".into(),
                "VidiSub".into(),
                ws_str,
                vec!["src/video.ts".into()],
                vec![],
                SlotId::Neon,
                SlotId::Carbon,
                false,
            )
            .expect("create task");
        let mut snap_wf = rt.snapshot();
        snap_wf.app_settings.language = "vi".into();
        snap_wf.orchestration.control.execution_mode = ExecutionMode::SelectedTaskExecution;
        assert!(tracker.observe(&snap_wf).is_empty());

        // Simulate auto-retry on op 0
        snap_wf.orchestration.operations[0].transport_retries_used = 1;
        let evs_retry = tracker.observe(&snap_wf);
        assert_eq!(evs_retry.len(), 1);
        assert!(!evs_retry[0].allow_sound_and_lockscreen, "Auto-retry must be silent in-app only");
        assert_eq!(evs_retry[0].target_task_id, task.task_id);

        // Simulate autonomous step completion while next step ACTUALLY starts running (`operations[1] = Running`)
        snap_wf.orchestration.tasks[0].state = TaskState::InProgress;
        snap_wf.orchestration.operations[0].state = OperationState::Completed;
        snap_wf.orchestration.operations[1].state = OperationState::Running;
        snap_wf.orchestration.control.active_execution_op_id =
            Some(snap_wf.orchestration.operations[1].operation_id.clone());
        let evs_auto_step = tracker.observe(&snap_wf);
        assert_eq!(evs_auto_step.len(), 1);
        assert!(evs_auto_step[0].title.contains("đang tự chuyển bước tiếp"));
        assert!(!evs_auto_step[0].allow_sound_and_lockscreen, "Autonomous step transition must be silent in-app only");
        assert_eq!(evs_auto_step[0].target_task_id, task.task_id);

        // 3A. M3-F1a: Next step stops for Write Approval (`OperationState::Waiting(WaitingApproval)`)
        //     EVEN WHILE `task.state` stays `TaskState::InProgress` -> MUST fire 1 action-needed alert (NO "auto-advancing"!)
        //     AND staying idle across subsequent snapshots MUST fire 0 duplicate notifications!
        snap_wf.orchestration.control.active_execution_owner_slot = None;
        snap_wf.orchestration.control.active_execution_op_id = None;
        snap_wf.orchestration.operations[1].state = OperationState::Waiting;
        snap_wf.orchestration.operations[1].waiting_reason = Some(WaitingReason::WaitingApproval);
        let evs_wait_app = tracker.observe(&snap_wf);
        assert_eq!(evs_wait_app.len(), 1, "Must notify once when step waits for write approval even if task is InProgress");
        assert!(evs_wait_app[0].title.contains("chờ bạn duyệt quyền"));
        assert!(evs_wait_app[0].body.contains(&task.title));
        assert!(evs_wait_app[0].allow_sound_and_lockscreen);
        assert_eq!(evs_wait_app[0].target_task_id, task.task_id);
        // Idle stability: 0 repeat alerts while still waiting on the same approval!
        assert!(tracker.observe(&snap_wf).is_empty(), "Must not repeat notification while sitting idle in WaitingApproval");
        assert!(tracker.observe(&snap_wf).is_empty());

        // 3B. M3-F1a: Mandatory Reassessment (`task.reassessment_required = true` while `task.state == InProgress`)
        snap_wf.orchestration.operations[1].state = OperationState::Waiting;
        snap_wf.orchestration.operations[1].waiting_reason = Some(WaitingReason::WaitingReassessment);
        snap_wf.orchestration.tasks[0].reassessment_required = true;
        let evs_reassess = tracker.observe(&snap_wf);
        assert_eq!(evs_reassess.len(), 1);
        assert!(evs_reassess[0].title.contains("tái đánh giá"));
        assert!(evs_reassess[0].allow_sound_and_lockscreen);
        assert!(tracker.observe(&snap_wf).is_empty(), "Must not repeat reassessment notification when idle");

        // 3C. M3-F1a: Handover gate `OperationState::Blocked` while `task.state == Ready` (e.g. slot not connected)
        snap_wf.orchestration.tasks[0].reassessment_required = false;
        snap_wf.orchestration.tasks[0].state = TaskState::Ready;
        snap_wf.orchestration.operations[1].waiting_reason = None;
        snap_wf.orchestration.operations[1].state = OperationState::Blocked;
        snap_wf.orchestration.operations[1].blocker_reason = "LiveSlotConnected failed: Carbon slot is not connected".into();
        let evs_gate_blk = tracker.observe(&snap_wf);
        assert_eq!(evs_gate_blk.len(), 1);
        assert!(evs_gate_blk[0].title.contains("đang chờ bạn xử lý"));
        assert!(evs_gate_blk[0].body.contains("chưa kết nối phiên"));
        assert!(evs_gate_blk[0].allow_sound_and_lockscreen);
        assert!(tracker.observe(&snap_wf).is_empty(), "Must not repeat handover-blocked notification when idle");

        // 3D. Autonomous Agent turn finishes AND workflow becomes TaskState::Blocked simultaneously -> ONLY 1 notification!
        snap_wf.orchestration.operations[1].state = OperationState::Running;
        snap_wf.orchestration.operations[1].blocker_reason.clear();
        snap_wf.orchestration.tasks[0].state = TaskState::InProgress;
        snap_wf.orchestration.control.active_execution_owner_slot = Some(SlotId::Carbon);
        snap_wf.orchestration.control.active_execution_op_id =
            Some(snap_wf.orchestration.operations[1].operation_id.clone());
        snap_wf.slot_mut(SlotId::Carbon).operation_state = SlotOperationState::Sending;
        assert!(tracker.observe(&snap_wf).is_empty());

        snap_wf.orchestration.control.active_execution_owner_slot = None;
        snap_wf.orchestration.control.active_execution_op_id = None;
        snap_wf.slot_mut(SlotId::Carbon).operation_state = SlotOperationState::Idle;
        snap_wf.orchestration.operations[1].state = OperationState::Completed;
        snap_wf.orchestration.tasks[0].state = TaskState::Blocked;
        let evs_halt = tracker.observe(&snap_wf);
        assert_eq!(evs_halt.len(), 1, "Must emit only 1 primary notification when agent turn ends and workflow halts");
        assert!(evs_halt[0].title.contains("đang chờ bạn xử lý"));
        assert!(evs_halt[0].allow_sound_and_lockscreen);
        assert_eq!(evs_halt[0].target_page, 1);
        assert_eq!(evs_halt[0].target_task_id, task.task_id);

        let ntfy_halt = mobile_sync::ntfy::build_ntfy_push_payload(
            "bridge-test",
            &evs_halt[0].tone,
            &evs_halt[0].title,
            &evs_halt[0].body,
            evs_halt[0].target_page,
            evs_halt[0].target_slot,
            &evs_halt[0].target_task_id,
            &evs_halt[0].target_plan_uid,
            11,
            true,
        );
        assert!(ntfy_halt.click.contains("page=1"));
        assert!(ntfy_halt.click.contains(&format!("task={}", task.task_id)));

        // 3E. M3-R1-F1: Real handover gate check while next op is STILL `OperationState::Queued`!
        //     (1) `op0` (`Queued`, no unmet predecessor) evaluated via real `rt.evaluate_handover_for_operation(&op0_id, true)`
        //         fails slot-connected gate (`HG-03`) while `op0.state == Queued` and `task.state == InProgress`.
        //     (2) After `op0` completes, write-capable `op_write` (`Implement` on Neon) STILL `Queued` with Neon connected
        //         but NO write approval evaluated via real `OrchestrationEngine::evaluate_handover_gates` fails `HG-07`!
        let mut rt_hg_ops = rt.snapshot().orchestration.operations;
        rt_hg_ops.sort_by_key(|o| o.sequence_order);
        let op0_id = rt_hg_ops[0].operation_id.clone();
        let op_write = rt_hg_ops
            .iter()
            .find(|o| o.kind.is_write_capable())
            .expect("task must have a write-capable operation")
            .clone();
        let eval_disconnected = rt.evaluate_handover_for_operation(&op0_id, true);
        assert!(!eval_disconnected.all_passed, "Queued op on disconnected slot must fail real handover gate");
        let mut snap_hg = rt.snapshot();
        snap_hg.app_settings.language = "vi".into();
        snap_hg.orchestration.control.execution_mode = ExecutionMode::SelectedTaskExecution;
        snap_hg.orchestration.tasks[0].state = TaskState::InProgress;
        assert_eq!(
            snap_hg.orchestration.operations.iter().find(|o| o.operation_id == op0_id).unwrap().state,
            OperationState::Queued
        );
        assert!(snap_hg.governance.approvals.is_empty());

        let mut hg_tracker = NotificationTracker::default();
        let mut snap_hg_pre = snap_hg.clone();
        snap_hg_pre.orchestration.last_handover_eval = None;
        hg_tracker.seed_from_snapshot(&snap_hg_pre);

        // Transition (1): real handover gate blocks queued op0 (slot disconnected) -> 1 alert, NO "tự chuyển bước tiếp", 0 idle repeat!
        let evs_hg_slot = hg_tracker.observe(&snap_hg);
        assert_eq!(evs_hg_slot.len(), 1, "Must emit exactly 1 alert when queued next op is blocked by handover gate");
        assert!(
            evs_hg_slot[0].title.contains("chưa kết nối"),
            "Expected disconnected-slot Vietnamese title, got: {}",
            evs_hg_slot[0].title
        );
        assert!(evs_hg_slot[0].body.contains("chưa kết nối phiên"));
        assert!(!evs_hg_slot[0].title.contains("đang tự chuyển bước tiếp"));
        assert!(evs_hg_slot[0].allow_sound_and_lockscreen);
        assert_eq!(evs_hg_slot[0].target_task_id, task.task_id);
        assert!(hg_tracker.observe(&snap_hg).is_empty(), "Idle snapshots after handover halt must emit 0 repeats");

        // Transition (2): op0 finishes -> real `evaluate_handover_gates` runs on `Queued` write-capable `op_write`
        //                 with Neon connected and 0 write approvals -> fails HG-07 (`Waiting for Approval`)!
        let mut snap_hg_app = snap_hg.clone();
        for o in &mut snap_hg_app.orchestration.operations {
            if o.sequence_order < op_write.sequence_order {
                o.state = OperationState::Completed;
                o.stop_confirmed = true;
                o.evidence_summary = "Khảo sát hoàn tất.".into();
            }
        }
        let orch_engine = orchestration::OrchestrationEngine::new(
            snap_hg_app.orchestration.control.clone(),
            snap_hg_app.orchestration.tasks.clone(),
            snap_hg_app.orchestration.assignments.clone(),
            snap_hg_app.orchestration.participations.clone(),
            snap_hg_app.orchestration.operations.clone(),
            snap_hg_app.orchestration.attempts.clone(),
            snap_hg_app.orchestration.budget_reservations.clone(),
        );
        let gov_engine = governance::GovernanceEngine::new(
            snap_hg_app.governance.rules.clone(),
            snap_hg_app.governance.approvals.clone(),
            snap_hg_app.governance.ownerships.clone(),
            snap_hg_app.governance.recent_decisions.clone(),
            snap_hg_app.governance.verification_refs.clone(),
        );
        let eval_write_app = orch_engine.evaluate_handover_gates(
            &op_write.operation_id,
            &gov_engine,
            SlotOperationState::Idle,
            true,
            op_write.role,
            "neon-live-session",
            1,
            &snap_hg_app.budgets,
            true,
            None,
        );
        assert!(
            !eval_write_app.all_passed,
            "Queued write op without approval must fail HG-07"
        );
        assert_eq!(
            snap_hg_app
                .orchestration
                .operations
                .iter()
                .find(|o| o.operation_id == op_write.operation_id)
                .unwrap()
                .state,
            OperationState::Queued
        );
        snap_hg_app.orchestration.last_handover_eval = Some(eval_write_app);
        let evs_hg_app = hg_tracker.observe(&snap_hg_app);
        assert_eq!(evs_hg_app.len(), 1, "Must emit 1 write-approval alert when queued write op fails HG-07");
        assert!(
            evs_hg_app[0].title.contains("chờ bạn duyệt quyền"),
            "Expected write-approval Vietnamese title, got: {}",
            evs_hg_app[0].title
        );
        assert!(evs_hg_app[0].body.contains("duyệt quyền"));
        assert!(!evs_hg_app[0].title.contains("đang tự chuyển bước tiếp"));
        assert!(evs_hg_app[0].allow_sound_and_lockscreen);
        assert!(hg_tracker.observe(&snap_hg_app).is_empty(), "Idle snapshots in HG-07 wait must emit 0 repeats");

        // 4. Local mock ntfy HTTP server verifies silent notification sends 0 lock-screen pushes, while action-needed sends 1 push!
        let mock_listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind mock ntfy");
        let mock_port = mock_listener.local_addr().unwrap().port();
        mock_listener.set_nonblocking(false).unwrap();
        let received_bodies: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let rec_clone = Arc::clone(&received_bodies);
        let srv_thread = std::thread::spawn(move || {
            let _ = mock_listener.set_nonblocking(true);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
            while std::time::Instant::now() < deadline {
                if let Ok((mut stream, _)) = mock_listener.accept() {
                    let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(500)));
                    let mut buf = [0u8; 4096];
                    if let Ok(n) = std::io::Read::read(&mut stream, &mut buf) {
                        let req = String::from_utf8_lossy(&buf[..n]).to_string();
                        rec_clone.lock().unwrap().push(req);
                    }
                    let _ = std::io::Write::write_all(&mut stream, b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nOK");
                } else {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                }
            }
        });

        let _ = rt.update_app_setting("mobile_ntfy_enabled", "true");
        let _ = rt.update_app_setting("mobile_ntfy_server", &format!("http://127.0.0.1:{}", mock_port));
        let _ = rt.update_app_setting("mobile_ntfy_topic", "bridge-m3-test");
        let ctrl_store = StateStore::open_at(db_path.clone()).expect("open ctrl store");
        let ctrl = mobile_sync::MobileSyncController::new(
            Arc::clone(&rt),
            ctrl_store,
            db_path.to_string_lossy().to_string(),
        );
        // Send 1 silent + 1 lock-screen notification
        ctrl.on_runtime_snapshot(
            rt.snapshot(),
            &[
                mobile_sync::dto::MobileNotificationDto {
                    tone: "blue".into(),
                    title: "Đang tự thử lại".into(),
                    body: "Im lặng trong app".into(),
                    target_page: 1,
                    target_slot: -1,
                    target_task_id: task.task_id.clone(),
                    target_turn_id: String::new(),
                    target_plan_uid: String::new(),
                    allow_sound_and_lockscreen: false,
                },
                mobile_sync::dto::MobileNotificationDto {
                    tone: "amber".into(),
                    title: format!("Quy trình {} đang chờ bạn xử lý", task.task_id),
                    body: "Chạm để mở đúng bước.".into(),
                    target_page: 1,
                    target_slot: -1,
                    target_task_id: task.task_id.clone(),
                    target_turn_id: String::new(),
                    target_plan_uid: String::new(),
                    allow_sound_and_lockscreen: true,
                },
            ],
        );
        let _ = srv_thread.join();
        let pushes = received_bodies.lock().unwrap();
        assert_eq!(pushes.len(), 1, "Only the action-needed notification may be sent to ntfy lock screen");
        assert!(pushes[0].contains(&format!("task={}", task.task_id)));
        assert!(!pushes[0].contains("Đang tự thử lại"));

        // 5. Windows "Mở bước" across workflow groups with `pending_deep_link_step = true` opens requested Step 1
        //    even when Step 4 in that group has `attention_task_id`!
        let mut tree_st = WorkflowTreeUiState {
            last_context_key: "VidiSub::OTHER_GROUP::false".into(),
            expanded_step_task_id: "STEP-1".into(),
            selected_turn_id: String::new(), // empty because "Mở bước"
            pending_deep_link_step: true,
            attention_task_id: "STEP-4".into(),
            ..Default::default()
        };
        let step_ids = ["STEP-1", "STEP-2", "STEP-3", "STEP-4"];
        let step_exists = |tid: &str| step_ids.contains(&tid);
        let new_ctx = "VidiSub::STEP-1::false".to_string();
        if tree_st.pending_deep_link_step
            && !tree_st.expanded_step_task_id.is_empty()
            && step_exists(&tree_st.expanded_step_task_id)
        {
            tree_st.pending_deep_link_step = false;
            tree_st.last_context_key = new_ctx;
        }
        assert_eq!(tree_st.expanded_step_task_id, "STEP-1");
        assert!(!tree_st.pending_deep_link_step);
        assert_eq!(tree_st.last_context_key, "VidiSub::STEP-1::false");

        // 5B. M3-F3: Pan-into-view brings a lower step (`STEP-4` at y = 302.0) into visible viewport!
        tree_st.rendered_nodes_meta = vec![
            ("step:STEP-1".into(), "STEP-1".into(), "step".into(), 56.0),
            ("step:STEP-2".into(), "STEP-2".into(), "step".into(), 138.0),
            ("step:STEP-3".into(), "STEP-3".into(), "step".into(), 220.0),
            ("step:STEP-4".into(), "STEP-4".into(), "step-expanded".into(), 302.0),
        ];
        let pan_step4 = compute_tree_pan_y_for_step_or_turn(&tree_st, "STEP-4", "", 100);
        assert!(pan_step4 < -200.0, "Deep-linked step below fold must pan canvas upward into view");
        let pan_step1 = compute_tree_pan_y_for_step_or_turn(&tree_st, "STEP-1", "", 100);
        assert_eq!(pan_step1, 0.0);

        // 6. M3-R1-F2a: Multiple plans + older plan >50 messages back; switching from Kênh Chung ("group_all:...")
        //    to Codex MUST preserve expanded window through `current_window_limit` + `observe` (never reset to 40)!
        snap.slot_mut(SlotId::Codex).active_session_id = "codex-s1".into();
        let plan1_uid = evs_plan[0].target_plan_uid.clone();
        for k in 0..52u64 {
            snap.slot_mut(SlotId::Codex).messages.push(runtime::LiveMessage {
                id: 9100 + k,
                message_uid: format!("filler-{}", k),
                native_turn_id: String::new(),
                native_item_id: String::new(),
                slot_id: "codex".into(),
                sender_kind: "agent".into(),
                author: "Codex".into(),
                model_badge: String::new(),
                meta: String::new(),
                body: format!("Tin trao đổi phụ #{}", k),
                provenance: "bridge_local".into(),
                status: "completed".into(),
                status_text: String::new(),
                streaming: false,
                seq_order: 200 + (k as i64),
                created_at_ms: 1_700_000_100_000 + (k as i64) * 1000,
            });
        }
        let plan2_md = "Kế hoạch thứ hai:\n```bridge-plan\n{\"title\":\"Kiểm tra âm thanh\",\"objective\":\"Đồng bộ âm thanh\",\"target_paths\":[\"src/audio.ts\"],\"steps_summary\":[\"Kiểm tra audio\"]}\n```";
        let mut msg_plan2 = snap.slot(SlotId::Codex).messages[0].clone();
        msg_plan2.id = 9200;
        msg_plan2.message_uid = "codex-plan-2".into();
        msg_plan2.native_turn_id = "t-plan-2".into();
        msg_plan2.body = plan2_md.into();
        msg_plan2.seq_order = 300;
        snap.slot_mut(SlotId::Codex).messages.push(msg_plan2);

        // 7. M3-F1b: Turning off `notifications_enabled` suppresses audio chime EVEN IF `sound_notifications_enabled` stays true!
        let mut muted_cfg = snap.app_settings.clone();
        muted_cfg.notifications_enabled = false;
        muted_cfg.sound_notifications_enabled = true;
        assert!(
            !should_play_notification_chime(&muted_cfg, &evs_plan[0]),
            "Chime must NOT play when notifications_enabled is false, even if sound_notifications_enabled is true"
        );
        muted_cfg.notifications_enabled = true;
        assert!(should_play_notification_chime(&muted_cfg, &evs_plan[0]));
        assert!(
            !should_play_notification_chime(&muted_cfg, &evs_retry[0]),
            "Auto-retry must never chime even when both switches are true"
        );

        // Put global `interaction_scroll_track` on Kênh Chung (`"group_all:codex-s1"`) FIRST — the exact real pre-click state!
        {
            let mut tr = interaction_scroll_track().lock().unwrap();
            let _ = tr.observe(SlotId::Codex, "group_all:codex-s1", &[], 0, 0);
        }
        let expanded_limit = prepare_plan_focus_in_codex_slot(&snap, &plan1_uid, true)
            .expect("must locate older plan_uid >50 messages back and arm pending window override");
        assert!(expanded_limit >= 54, "Expected window >= 54, got {}", expanded_limit);
        // Simulate exact `sync_runtime_projection` lines 4534-4571 after switching from Kênh Chung -> Codex!
        let effective_limit = interaction_scroll_track()
            .lock()
            .unwrap()
            .current_window_limit(SlotId::Codex, "codex-s1");
        assert!(
            effective_limit >= 54,
            "current_window_limit must preserve expanded window across Kênh Chung -> Codex switch (got {})",
            effective_limit
        );
        let (sliced, _) = slice_visible_chat_window(&snap.slot(SlotId::Codex).messages, effective_limit);
        assert!(
            sliced.iter().any(|m| m.message_uid == "codex-plan-1"),
            "Older plan card >50 messages back must be present in rendered Codex slice!"
        );
        let sync_res = interaction_scroll_track().lock().unwrap().observe(
            SlotId::Codex,
            "codex-s1",
            sliced,
            0,
            0,
        );
        assert!(sync_res.conversation_changed);
        // Subsequent tick on Codex still keeps the expanded window; switching away to Neon resets back to 40!
        assert!(
            interaction_scroll_track()
                .lock()
                .unwrap()
                .current_window_limit(SlotId::Codex, "codex-s1")
                >= 54
        );
        assert_eq!(
            interaction_scroll_track()
                .lock()
                .unwrap()
                .current_window_limit(SlotId::Neon, "neon-s1"),
            CHAT_INITIAL_VISIBLE_WINDOW
        );

        let missing_err = prepare_plan_focus_in_codex_slot(&snap, "PLAN-MISSING-999", true)
            .expect_err("missing plan_uid must return clear Vietnamese notice");
        assert!(missing_err.contains("Không tìm thấy thẻ kế hoạch"));

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(&db_path);
    }

    #[test]
    fn part3_plan_mode_defaults_off_and_mutex_with_call_subagent() {
        // 1. Verify Windows Slint and iOS SwiftUI default to `"exchange"` mode and completely remove call-subagent (V3.1 Decision 2.1)
        let app_slint = include_str!("../ui/app.slint");
        let inter_slint = include_str!("../ui/pages/interaction.slint");
        assert!(app_slint.contains("in-out property <bool> interaction-ask-plan-mode: false;"));
        assert!(app_slint.contains("in-out property <string> interaction-chat-mode: \"exchange\";"));
        assert!(!app_slint.contains("interaction-call-subagent-mode"));
        assert!(inter_slint.contains("in-out property <bool> ask-plan-mode: false;"));
        assert!(inter_slint.contains("in-out property <string> chat-mode: \"exchange\";"));
        assert!(!inter_slint.contains("call-subagent-mode"));

        let ios_store = include_str!("../../v2-mobile-ios/BridgeMobile/Core/MobileSyncStore.swift");
        assert!(
            ios_store.contains("@Published var askCodexForPlan: Bool = false"),
            "iPhone askCodexForPlan MUST default to false on fresh app launch"
        );
        assert!(
            ios_store.contains("@Published var chatMode: String = \"exchange\""),
            "iPhone chatMode MUST default to \"exchange\" (V3.1 Decision 2.1)"
        );
        assert!(
            !ios_store.contains("callSubagentMode"),
            "iPhone callSubagentMode MUST be removed under V3.1 Decision 2.1"
        );

        // 2. Verify runtime default send (neither Plan nor Call Subagent enabled) sends raw prompt without wrapping
        let (store, db_path) = temp_store("part3_plan_off");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        rt.set_slot_connected_for_test(SlotId::Codex, "codex-p3-1");
        let seen_prompts: Arc<std::sync::Mutex<Vec<String>>> =
            Arc::new(std::sync::Mutex::new(Vec::new()));
        let sp = Arc::clone(&seen_prompts);
        rt.set_test_live_turn_fn(Arc::new(move |slot, _op_id, prompt, _ev_tx| {
            sp.lock().unwrap().push(prompt.to_string());
            adapters::TurnOutcome {
                turn_id: format!("t-{}", slot.id_str()),
                end_kind: adapters::TurnEndKind::Completed,
                final_text: "Codex normal chat reply".into(),
                model_observed: None,
                effort_observed: None,
                quota_snapshot: None,
                error_detail: None,
                uncertain_dispatch: false,
                process_exited: false,
                reused_connection: true,
            }
        }));

        rt.send_group_interaction_message(true, false, None, "Chào Codex".into(), ".")
            .expect("normal message sends without plan instruction");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while std::time::Instant::now() < deadline {
            if !seen_prompts.lock().unwrap().is_empty()
                && rt.snapshot().slot(SlotId::Codex).operation_state == SlotOperationState::Idle
            {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(seen_prompts.lock().unwrap().as_slice(), &["Chào Codex"]);

        // 3. Mutual exclusion check between Plan mode and Call Subagent mode
        assert!(rt
            .send_group_interaction_message(
                true,
                true,
                Some(append_plan_mode_instruction_with_docs("Làm X", "VidiSub", ".", "vi", "")),
                "Làm X".into(),
                "."
            )
            .is_err());

        rt.shutdown_all();
        let _ = std::fs::remove_file(&db_path);
    }

    #[test]
    fn part4_flowcard_deep_link_clears_view_all_and_partial_legacy_group_not_multiple() {
        use crate::orchestration::{OrchestratedTask, TaskState};

        // 1. Flowcard deep-link clears `view_all_project_steps` so completed/hidden task resolves
        if let Ok(mut tree_st) = workflow_tree_ui_state().lock() {
            tree_st.view_all_project_steps = true;
        }
        focus_workflow_task_for_deep_link("TASK-DONE-1", "att:ATT-1");
        let tree_st = workflow_tree_ui_state().lock().unwrap().clone();
        assert!(
            !tree_st.view_all_project_steps,
            "Flowcard deep-link must clear view_all_project_steps so completed/hidden tasks stay resolvable"
        );
        assert_eq!(tree_st.expanded_step_task_id, "TASK-DONE-1");
        assert_eq!(tree_st.selected_turn_id, "att:ATT-1");
        assert!(tree_st.pending_deep_link_step);

        // 2. Partial legacy `[1/3]..[3/3]` plan without `depends_on` where step 1 is user_accepted:
        //    must NOT falsely trigger `has_multiple_pending_groups = true`!
        let tmp_ws = std::env::temp_dir().join(format!("bridge_part4_main_ws_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&tmp_ws).unwrap();
        let f1 = tmp_ws.join("step1.rs");
        std::fs::write(&f1, "pub fn one() {}\n").unwrap();
        let sha1 = orchestration::workspace::sha256_bytes(b"pub fn one() {}\n");

        let db_path = std::env::temp_dir().join(format!("bridge_part4_main_{}.sqlite", Uuid::new_v4()));
        let store = storage::StateStore::open_at(db_path.clone()).expect("open tmp db");
        let rt = runtime::RuntimeManager::new(store, Arc::new(|_| {})).expect("init tmp runtime");
        let mut snap = rt.snapshot();
        let ws_str = tmp_ws.to_string_lossy().to_string();

        let mk_legacy = |id: &str, title: &str, state: TaskState, user_accepted: bool, digest: String| OrchestratedTask {
            task_id: id.into(),
            project_id: "Part4Proj".into(),
            workspace_path: ws_str.clone(),
            title: title.into(),
            objective: title.into(),
            state,
            supervisor_slot: SlotId::Codex,
            executor_slot: SlotId::Neon,
            verifier_slot: SlotId::Carbon,
            target_paths: if digest.is_empty() { vec![] } else { vec!["step1.rs".into()] },
            depends_on: vec![],
            technical_accepted: user_accepted,
            user_accepted,
            reassessment_required: false,
            reassessment_completed: false,
            consecutive_revision_failures: 0,
            blocker_reason: String::new(),
            verified_digest_json: digest,
            created_at: "2026-12-16T08:00:00Z".into(),
            updated_at: "2026-12-16T08:05:00Z".into(),
        };
        let d1 = serde_json::to_string(&std::collections::BTreeMap::from([("step1.rs".to_string(), sha1)])).unwrap();
        let t1 = mk_legacy("T-L1", "[1/3] Bước 1", TaskState::Completed, true, d1);
        let t2 = mk_legacy("T-L2", "[2/3] Bước 2", TaskState::Ready, false, String::new());
        let t3 = mk_legacy("T-L3", "[3/3] Bước 3", TaskState::Ready, false, String::new());
        snap.orchestration.tasks = vec![t1.clone(), t2, t3];
        let project_tasks: Vec<&OrchestratedTask> = snap.orchestration.tasks.iter().collect();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        let mut pending_tasks = Vec::new();
        while std::time::Instant::now() < deadline {
            pending_tasks = project_tasks
                .iter()
                .copied()
                .filter(|t| mobile_sync::dto::is_workflow_task_still_pending(&snap, &project_tasks, t, true))
                .collect();
            if pending_tasks.len() == 2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(pending_tasks.len(), 2);
        assert!(
            !has_multiple_pending_groups(&snap, &project_tasks, &pending_tasks, Some(pending_tasks[0]), true),
            "single partially-completed legacy [1/3..3/3] group must not be classified as multiple pending groups"
        );

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(&db_path);
    }

    #[test]
    fn pc_redesign_artifact_validity_tone_and_notification_levels_match_domains() {
        assert_eq!(resolve_artifact_validity_tone("Verified"), "green");
        assert_eq!(resolve_artifact_validity_tone("VCP Verified"), "green");
        assert_eq!(resolve_artifact_validity_tone("Hợp lệ"), "green");
        assert_eq!(resolve_artifact_validity_tone("Superseded"), "amber");
        assert_eq!(resolve_artifact_validity_tone("Pending"), "amber");
        assert_eq!(resolve_artifact_validity_tone("Failed"), "red");
        assert_eq!(resolve_artifact_validity_tone("Rejected"), "red");
        assert_eq!(resolve_artifact_validity_tone("Recorded"), "gray");

        let ev_plan = AppNotificationEvent {
            tone: "blue".into(),
            title: "Có kế hoạch mới cần bạn xem".into(),
            body: "Codex đề xuất kế hoạch.".into(),
            target_page: 0,
            target_slot: 0,
            target_task_id: String::new(),
            target_turn_id: String::new(),
            target_plan_uid: "plan-123".into(),
            allow_sound_and_lockscreen: true,
        };
        let (lvl_p, cat_p, cta_p, _) = classify_notification_event(&ev_plan, true);
        assert_eq!(lvl_p, "N3");
        assert_eq!(cat_p, "plan_review");
        assert_eq!(cta_p, "open_plan");

        let ev_err = AppNotificationEvent {
            tone: "red".into(),
            title: "Mất kết nối runtime".into(),
            body: "Vui lòng kiểm tra.".into(),
            target_page: 1,
            target_slot: -1,
            target_task_id: "TASK-1".into(),
            target_turn_id: String::new(),
            target_plan_uid: String::new(),
            allow_sound_and_lockscreen: true,
        };
        let (lvl_e, cat_e, _, _) = classify_notification_event(&ev_err, true);
        assert_eq!(lvl_e, "N4");
        assert_eq!(cat_e, "connection_issue");

        let mut qh_cfg = AppSettingsRecord::default();
        qh_cfg.notifications_enabled = true;
        qh_cfg.sound_notifications_enabled = true;
        qh_cfg.quiet_hours_enabled = true;
        qh_cfg.quiet_hours_start = "23:00".into();
        qh_cfg.quiet_hours_end = "07:00".into();
        qh_cfg.quiet_hours_allow_n4 = true;

        assert!(
            !should_play_notification_chime_at(&qh_cfg, &ev_plan, 23, 30),
            "N3 chime must be muted during 23:00-07:00 Quiet Hours"
        );
        assert!(
            should_play_notification_chime_at(&qh_cfg, &ev_err, 23, 30),
            "N4 critical chime must bypass Quiet Hours when quiet_hours_allow_n4 is true"
        );
        assert!(
            should_play_notification_chime_at(&qh_cfg, &ev_plan, 10, 15),
            "N3 chime should play normally outside Quiet Hours"
        );
    }

    #[test]
    fn fix4_strict_push_vs_silent_inapp_notification_classification() {
        let tmp_ws = std::env::temp_dir().join(format!("bridge_fix4_notif_ws_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join("src")).unwrap();
        std::fs::write(tmp_ws.join("src").join("app.ts"), "export const x = 1;\n").unwrap();
        let ws_str = tmp_ws.to_string_lossy().to_string();
        let (store, db_path) = temp_store("fix4_notif");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt init");
        let mut tracker = NotificationTracker::default();

        let (task1, _ops1) = rt
            .create_orchestrated_task(
                "Bước 1 Flowcard".into(),
                "Xác minh không spam push".into(),
                "Fix4Proj".into(),
                ws_str.clone(),
                vec!["src/app.ts".into()],
                vec![],
                SlotId::Neon,
                SlotId::Carbon,
                false,
            )
            .expect("task1");
        let (task2, _ops2) = rt
            .create_orchestrated_task(
                "Bước 2 Flowcard".into(),
                "Xác minh bước kế".into(),
                "Fix4Proj".into(),
                ws_str,
                vec!["src/app.ts".into()],
                vec![task1.task_id.clone()],
                SlotId::Neon,
                SlotId::Carbon,
                false,
            )
            .expect("task2");

        let mut snap = rt.snapshot();
        snap.app_settings.language = "vi".into();
        snap.orchestration.control.execution_mode = ExecutionMode::SelectedTaskExecution;
        tracker.seed_from_snapshot(&snap);

        // 1. Plain non-plan chat reply -> SILENT In-App N1 (no push/sound)
        snap.slot_mut(SlotId::Neon).operation_state = SlotOperationState::Sending;
        assert!(tracker.observe(&snap).is_empty());
        snap.slot_mut(SlotId::Neon).operation_state = SlotOperationState::Idle;
        let evs_chat = tracker.observe(&snap);
        assert_eq!(evs_chat.len(), 1);
        assert!(!evs_chat[0].allow_sound_and_lockscreen, "Plain chat reply must be silent in-app only");
        assert_eq!(classify_notification_event(&evs_chat[0], true).0, "N1");

        // 2. Internal Codex (DA2) arbitration turn -> ZERO direct chat reply notifications
        snap.codex_mediating_permission = true;
        snap.slot_mut(SlotId::Codex).current_assignment = "Codex (DA2) · đang thẩm định".into();
        snap.slot_mut(SlotId::Codex).operation_state = SlotOperationState::Sending;
        assert!(tracker.observe(&snap).is_empty());
        snap.codex_mediating_permission = false;
        snap.slot_mut(SlotId::Codex).current_assignment.clear();
        snap.slot_mut(SlotId::Codex).operation_state = SlotOperationState::Idle;
        assert!(
            tracker.observe(&snap).is_empty(),
            "Internal Codex (DA2) turn must never emit 'Codex đã trả lời xong'"
        );

        // 3. Transient `auto_transition_in_flight == true` between steps (even when op blocked briefly before DA2/next step)
        //    MUST emit 0 halt/push events, then once next step starts running, only silent N1 progress!
        snap.auto_transition_in_flight = true;
        snap.orchestration.operations[0].state = OperationState::Blocked;
        snap.orchestration.operations[0].blocker_reason = "Zero-change check before DA2".into();
        assert!(
            tracker.observe(&snap).is_empty(),
            "Transient auto_transition_in_flight gap must NOT trigger premature blocked push"
        );
        snap.auto_transition_in_flight = false;
        snap.orchestration.operations[0].state = OperationState::Completed;
        snap.orchestration.operations[0].blocker_reason.clear();
        snap.orchestration.operations[1].state = OperationState::Running;
        snap.orchestration.control.active_execution_op_id =
            Some(snap.orchestration.operations[1].operation_id.clone());
        let evs_chain = tracker.observe(&snap);
        assert_eq!(evs_chain.len(), 1);
        assert!(!evs_chain[0].allow_sound_and_lockscreen);
        assert_eq!(classify_notification_event(&evs_chain[0], true).0, "N1");

        // 4. Task 1 reaches Accepted WHILE Task 2 is still running (`workflow_still_running == true`) -> SILENT In-App N1
        snap.orchestration
            .tasks
            .iter_mut()
            .find(|t| t.task_id == task1.task_id)
            .unwrap()
            .state = TaskState::Accepted;
        let evs_mid_acc = tracker.observe(&snap);
        assert_eq!(evs_mid_acc.len(), 1);
        assert!(!evs_mid_acc[0].allow_sound_and_lockscreen, "Mid-chain step acceptance must stay silent while next step runs");
        assert_eq!(classify_notification_event(&evs_mid_acc[0], true).0, "N1");

        // 5. Task 2 reaches Accepted AND workflow stops awaiting user DA3 acceptance -> Push + Sound N3!
        snap.orchestration.control.active_execution_op_id = None;
        snap.orchestration.control.active_execution_owner_slot = None;
        for o in &mut snap.orchestration.operations {
            if o.state.is_in_flight() {
                o.state = OperationState::Completed;
            }
        }
        snap.orchestration
            .tasks
            .iter_mut()
            .find(|t| t.task_id == task2.task_id)
            .unwrap()
            .state = TaskState::Accepted;
        let evs_final_acc = tracker.observe(&snap);
        assert_eq!(evs_final_acc.len(), 1);
        assert!(evs_final_acc[0].allow_sound_and_lockscreen, "Stopped final Acceptance gate MUST allow push & sound");
        assert_eq!(evs_final_acc[0].target_task_id, task2.task_id);
        let (lvl_acc, cat_acc, _, _) = classify_notification_event(&evs_final_acc[0], true);
        assert_eq!(lvl_acc, "N3");
        assert_eq!(cat_acc, "user_acceptance");

        // 6. Task 2 transitions to Completed after user clicks Accept -> SILENT In-App N1 (no redundant push)
        {
            let t2_mut = snap
                .orchestration
                .tasks
                .iter_mut()
                .find(|t| t.task_id == task2.task_id)
                .unwrap();
            t2_mut.user_accepted = true;
            t2_mut.state = TaskState::Completed;
        }
        let evs_completed = tracker.observe(&snap);
        assert_eq!(evs_completed.len(), 1);
        assert!(!evs_completed[0].allow_sound_and_lockscreen);
        assert_eq!(classify_notification_event(&evs_completed[0], true).0, "N1");

        // 7. Pending DA3 Scope Expansion -> Push + Sound N3
        let mut snap_scope = rt.snapshot();
        snap_scope.app_settings.language = "vi".into();
        let mut scope_tracker = NotificationTracker::default();
        scope_tracker.seed_from_snapshot(&snap_scope);
        snap_scope
            .orchestration
            .tasks
            .iter_mut()
            .find(|t| t.task_id == task1.task_id)
            .unwrap()
            .state = TaskState::Blocked;
        snap_scope.governance.approvals.push(governance::ApprovalRecord {
            approval_id: "AP-SCOPE-FIX4".into(),
            action_kind: "modify_task_target_scope".into(),
            target_slot_id: String::new(),
            project_id: "Fix4Proj".into(),
            workspace_path: String::new(),
            task_id: task1.task_id.clone(),
            session_generation: 0,
            scope: governance::ApprovalScope::Task,
            status: governance::ApprovalStatus::Pending,
            granted_by: String::new(),
            requested_reason: "Cần mở rộng phạm vi sang tệp kiểm thử".into(),
            decision_note: String::new(),
            conditions: vec![],
            created_at: "2026-12-18T16:00:00Z".into(),
            decided_at: String::new(),
            revoked_at: String::new(),
        });
        let evs_scope = scope_tracker.observe(&snap_scope);
        assert_eq!(evs_scope.len(), 1);
        assert!(evs_scope[0].title.contains("mở rộng phạm vi"));
        assert!(evs_scope[0].allow_sound_and_lockscreen);
        let (lvl_s, cat_s, cta_s, _) = classify_notification_event(&evs_scope[0], true);
        assert_eq!(lvl_s, "N3");
        assert_eq!(cat_s, "permission_request");
        assert_eq!(cta_s, "open_scope_expansion");

        // 8. Verify iOS NotificationCenterStore caps !allowSoundAndLockscreen strictly to .n1Info
        let ios_notif = include_str!("../../v2-mobile-ios/BridgeMobile/Core/NotificationCenterStore.swift");
        assert!(
            ios_notif.contains("if !allowSoundAndLockscreen {")
                && ios_notif.contains("return (.n1Info, cat, false)"),
            "iOS NotificationCenterStore.classify must keep silent notifications strictly .n1Info"
        );

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(&db_path);
    }
}
