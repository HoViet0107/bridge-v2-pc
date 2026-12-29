//! Bridge V2 — V3.1 Production Runtime Operations.
//!
//! Wires `orchestration::v31_hardening`, `runtime::commit_luna`, and `storage::StateStore::v31_*`
//! directly into live `RuntimeManager` execution paths shared identically by Windows Slint UI
//! and Mobile SwiftUI (`mobile_sync`).

use super::{LiveMessage, RuntimeManager, RuntimeSnapshot, SlotHandle, SlotId};
use crate::adapters::agy::NativeTurnPermissionPolicy;
use crate::adapters::{SlotConnectionState, SlotOperationState, TurnEndKind, TurnEvent, TurnOutcome};
use crate::orchestration::v31_hardening::{
    authorize_transition, check_agent_write_sod, check_grant_usable, classify_auto_mode_step,
    classify_blocker_from_signals, compute_blocker_condition_fingerprint, contains_http_status,
    diagnose_blocker_structured, evaluate_evidence_validity, evaluate_quality_report_validity,
    evaluate_step_recheck, evaluate_substantive_progress, has_explicit_remote_operation_rejection,
    has_transient_network_signal, is_writable_chat_channel,
    suggested_mode_switch_for_text, validate_plan_patch_origin, verify_independent_verifier,
    AcceptanceHistoryRecord, AttemptMetrics, AutoModeOutcome, BlockerCategory, BusinessStatus,
    CodePreservationStatus, CodexProposalRecord, EvidenceLedgerRecord, EvidenceValidity,
    FlowcardDisplayState, FlowcardViewProjection, GeneralChatMode, GrantAuditEntry,
    GrantCheckContext, GrantKind, GrantRecord, GrantStatus, OpenDefectRecord, PendingRequestRef,
    PlanPatchRequest, PlanVersionRecord, ProductDecisionOption, ProjectContextEntry,
    QualityCheckCategory,
    QualityCheckScope, QualityCheckVerdict, QualityFinding, QualityReportRecord, ResumeCheckpoint,
    StructuredBlockerDiagnosis, TransitionAuthContext, WorkflowStageRecord, WorkspaceLockTable,
    WriteFileCategory, LUNA_EFFORT, LUNA_MODEL_ID,
};
use crate::orchestration::workspace::sha256_bytes;
use crate::orchestration::TaskState;
use crate::runtime::commit_luna::{
    approve_commit_candidate, create_commit_candidate, execute_local_commit, git_staged_paths,
    parse_git_diff_hunks, reconcile_commit_after_disconnect, CommitApproval, CommitCandidate,
    CommitExecutionResult, CreateCandidateInput, DiffHunk,
};
use crate::storage::{PersistedMessageRecord, StateStore};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use tokio::sync::mpsc;
use uuid::Uuid;

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct V31PermissionRequestMeta {
    #[serde(default)]
    pub work_description: String,
    #[serde(default)]
    pub machine_name: String,
    #[serde(default)]
    pub workspace_root: String,
    #[serde(default)]
    pub file_reasons: BTreeMap<String, String>,
    #[serde(default)]
    pub approved_files: Vec<String>,
    #[serde(default)]
    pub scope_limits: String,
    #[serde(default)]
    pub impact_if_denied: String,
    #[serde(default)]
    pub more_info_note: String,
    #[serde(default)]
    pub dedup_key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct V31PermissionRequest {
    pub request_id: String,
    pub workflow_id: String,
    pub stage_id: String,
    pub step_id: String,
    pub orchestrator_slot_id: String, // "neon_orchestrator" | "carbon_orchestrator"
    pub orchestrator_agent: String,   // "Neon Orchestrator" | "Carbon Orchestrator"
    pub required_op: String,
    pub file_scope: Vec<String>,
    pub command_spec: String,
    pub gui_required: bool,
    pub ttl_minutes: i64,
    pub reason: String,
    pub status: String, // "pending" | "approved" | "approved_partial" | "denied" | "needs_info"
    pub grant_id: String,
    pub created_at_ms: i64,
    pub decided_at_ms: Option<i64>,
    // Section 8 full 10-field metadata + partial approval support:
    #[serde(default)]
    pub work_description: String,
    #[serde(default)]
    pub machine_name: String,
    #[serde(default)]
    pub workspace_root: String,
    #[serde(default)]
    pub file_reasons: BTreeMap<String, String>,
    #[serde(default)]
    pub approved_files: Vec<String>,
    #[serde(default)]
    pub scope_limits: String,
    #[serde(default)]
    pub impact_if_denied: String,
    #[serde(default)]
    pub more_info_note: String,
    #[serde(default)]
    pub dedup_key: String,
}

impl V31PermissionRequest {
    pub fn meta_for_storage(&self) -> V31PermissionRequestMeta {
        V31PermissionRequestMeta {
            work_description: self.work_description.clone(),
            machine_name: self.machine_name.clone(),
            workspace_root: self.workspace_root.clone(),
            file_reasons: self.file_reasons.clone(),
            approved_files: self.approved_files.clone(),
            scope_limits: self.scope_limits.clone(),
            impact_if_denied: self.impact_if_denied.clone(),
            more_info_note: self.more_info_note.clone(),
            dedup_key: self.dedup_key.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct V31RecoverySession {
    pub recovery_session_id: String,
    pub workflow_id: String,
    pub stage_id: String,
    pub step_id: String,
    #[serde(default)]
    pub slot_id: String, // "neon_orchestrator" | "carbon_orchestrator"
    pub orchestrator_agent: String,
    pub required_op: String,
    pub reason: String,
    pub grant_id: String,
    #[serde(default)]
    pub native_session_id: String,
    #[serde(default)]
    pub native_turn_id: String,
    #[serde(default)]
    pub progress_summary: String,
    #[serde(default)]
    pub artifact_paths: Vec<String>,
    pub status: String, // "running" | "completed" | "failed" | "interrupted" | "revoked"
    pub returned_summary: String,
    pub returned_evidence_id: String,
    pub started_at_ms: i64,
    pub finished_at_ms: Option<i64>,
}

pub fn resolve_orchestrator_slot(agent_or_id: &str) -> SlotId {
    let low = agent_or_id.trim().to_ascii_lowercase();
    if low.contains("neon") {
        SlotId::NeonOrchestrator
    } else {
        SlotId::CarbonOrchestrator
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct V31OpenDefectItem {
    pub workflow_id: String,
    pub step_id: String,
    pub defect: OpenDefectRecord,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct V31CommitCandidateEntry {
    pub candidate: CommitCandidate,
    pub status: String, // "review_ready" | "approved" | "committed" | "lost_ack" | "waiting_commit" | "blocked_index"
    pub last_commit_hash: String,
    pub available_hunks: Vec<DiffHunk>,
    pub user_staged_paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct V31FlowcardReadOnlyAnswer {
    pub workflow_id: String,
    pub step_id: String,
    pub kind: String, // "ask_codex" | "recheck" | "rca"
    pub verdict: String,
    pub text: String,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct V31PendingBlocker {
    pub workflow_id: String,
    pub step_id: String,
    pub blocking: bool,
    pub req: PendingRequestRef,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct V31RuntimeState {
    pub locks: WorkspaceLockTable,
    pub checkpoints: HashMap<String, ResumeCheckpoint>,
    pub stages: Vec<WorkflowStageRecord>,
    pub plan_versions: HashMap<String, Vec<PlanVersionRecord>>,
    pub acceptance_history: HashMap<String, Vec<AcceptanceHistoryRecord>>,
    pub grants: Vec<GrantRecord>,
    pub permission_requests: Vec<V31PermissionRequest>,
    pub recovery_sessions: Vec<V31RecoverySession>,
    pub commit_approvals: HashMap<String, CommitApproval>,
    pub evidence_ledger: Vec<EvidenceLedgerRecord>,
    pub explicitly_invalidated_evidence: BTreeSet<String>,
    pub open_defects: Vec<V31OpenDefectItem>,
    pub code_authors: HashMap<String, BTreeSet<String>>,
    pub attempt_metrics: HashMap<String, AttemptMetrics>,
    pub failed_fingerprints: HashMap<String, Vec<String>>,
    pub no_progress_counts: HashMap<String, u32>,
    pub business_status: HashMap<String, BusinessStatus>,
    pub code_preservation: HashMap<String, CodePreservationStatus>,
    pub commit_candidates: HashMap<String, V31CommitCandidateEntry>,
    pub pending_requests: Vec<V31PendingBlocker>,
    pub codex_proposals: Vec<CodexProposalRecord>,
    pub quality_reports: Vec<QualityReportRecord>,
    pub last_mode_suggestion: Option<GeneralChatMode>,
    pub last_chat_mode_used: GeneralChatMode,
    #[serde(default = "default_survey_target")]
    pub survey_target: String,
    #[serde(default)]
    pub last_forwarded_survey_msg_id_by_codex_session: HashMap<String, u64>,
    #[serde(default)]
    pub next_context_seq: u64,
    #[serde(default)]
    pub context_ledger_by_project: HashMap<String, Vec<ProjectContextEntry>>,
    #[serde(default)]
    pub context_watermarks: HashMap<String, u64>,
    #[serde(default)]
    pub context_epochs: HashMap<String, u64>,
    #[serde(default)]
    pub latest_git_head_by_project: HashMap<String, String>,
    pub last_flowcard_answer: Option<V31FlowcardReadOnlyAnswer>,
    pub last_auto_outcome: HashMap<String, AutoModeOutcome>,
}

fn default_survey_target() -> String {
    "auto".to_string()
}

impl V31RuntimeState {
    pub fn from_store(store: &StateStore) -> Self {
        let mut s = Self::default();
        if let Ok(stages) = store.v31_list_all_stages() {
            s.stages = stages;
        }
        if let Ok(pvs) = store.v31_list_all_plan_versions() {
            for pv in pvs {
                s.plan_versions
                    .entry(pv.workflow_id.clone())
                    .or_default()
                    .push(pv);
            }
        }
        if let Ok(accs) = store.v31_list_all_acceptance_history() {
            for a in accs {
                s.acceptance_history
                    .entry(a.workflow_id.clone())
                    .or_default()
                    .push(a);
            }
        }
        let now_ms = Utc::now().timestamp_millis();
        if let Ok(mut grants) = store.v31_list_all_grants() {
            for g in &mut grants {
                g.refresh_expiry(now_ms);
            }
            s.grants = grants;
        }
        if let Ok(reqs) = store.v31_list_all_permission_requests() {
            s.permission_requests = reqs;
        }
        if let Ok(props) = store.v31_list_all_codex_proposals() {
            s.codex_proposals = props;
        }
        if let Ok(reps) = store.v31_list_all_quality_reports() {
            s.quality_reports = reps;
        }
        if let Ok(mut recs) = store.v31_list_all_recovery_sessions() {
            // Any recovery session that was mid-flight before Bridge restarted MUST surface as
            // `interrupted` for reconciliation rather than falsely showing `running`.
            for r in &mut recs {
                if r.status == "running" {
                    r.status = "interrupted".to_string();
                    r.progress_summary =
                        "Bridge vừa khởi động lại trong lúc phiên đang chạy — cần đối soát trước khi tiếp tục.".into();
                }
            }
            s.recovery_sessions = recs;
        }
        if let Ok(evs) = store.v31_list_all_evidence() {
            s.evidence_ledger = evs;
        }
        if let Ok(defs) = store.v31_list_all_open_defects() {
            s.open_defects = defs
                .into_iter()
                .map(|(workflow_id, step_id, defect)| V31OpenDefectItem {
                    workflow_id,
                    step_id,
                    defect,
                })
                .collect();
        }
        if let Ok(cands) = store.v31_list_all_commit_candidates() {
            for (_cid, status, _dig, raw_json) in cands {
                if let Ok(cand) = serde_json::from_str::<CommitCandidate>(&raw_json) {
                    let wf = cand.workflow_id.clone();
                    let last_hash = store
                        .v31_find_latest_commit_hash(&cand.candidate_id)
                        .ok()
                        .flatten()
                        .unwrap_or_default();
                    if let Ok(Some(app_raw)) = store.v31_load_commit_approval(&cand.candidate_id) {
                        if let Ok(app) = serde_json::from_str::<CommitApproval>(&app_raw) {
                            s.commit_approvals
                                .entry(cand.candidate_id.clone())
                                .or_insert(app);
                        }
                    }
                    let cp = match status.as_str() {
                        "committed" => CodePreservationStatus::Committed,
                        "approved" => CodePreservationStatus::Approved,
                        "waiting_commit" => CodePreservationStatus::WaitingCommit,
                        "lost_ack" => CodePreservationStatus::LostAck,
                        "blocked_index" => CodePreservationStatus::BlockedIndex,
                        "blocked_drift" => CodePreservationStatus::BlockedDrift,
                        _ => CodePreservationStatus::ReviewReady,
                    };
                    s.code_preservation.entry(wf.clone()).or_insert(cp);
                    let hunks = cand.selected_hunks.clone();
                    s.commit_candidates.entry(wf).or_insert(V31CommitCandidateEntry {
                        candidate: cand,
                        status,
                        last_commit_hash: last_hash,
                        available_hunks: hunks,
                        user_staged_paths: Vec::new(),
                    });
                }
            }
        }
        if let Ok(entries) = store.v31_list_all_project_context_entries() {
            let mut max_seq = 0u64;
            for entry in entries {
                if entry.seq > max_seq {
                    max_seq = entry.seq;
                }
                if !entry.git_head.is_empty() {
                    s.latest_git_head_by_project
                        .insert(entry.project_key.clone(), entry.git_head.clone());
                }
                let list = s
                    .context_ledger_by_project
                    .entry(entry.project_key.clone())
                    .or_default();
                list.push(entry);
                if list.len() > CONTEXT_LEDGER_RAM_CAP {
                    let drop_n = list.len() - CONTEXT_LEDGER_RAM_CAP;
                    list.drain(0..drop_n);
                }
            }
            s.next_context_seq = max_seq.saturating_add(1).max(1);
        }
        if s.next_context_seq == 0 {
            s.next_context_seq = 1;
        }
        if let Ok(wms) = store.v31_list_all_context_watermarks() {
            for (k, v) in wms {
                if let Some(proj_key) = k.strip_prefix("epoch:") {
                    s.context_epochs.insert(proj_key.to_string(), v.max(1));
                } else {
                    s.context_watermarks.insert(k, v);
                }
            }
        }
        if let Ok(cps) = store.load_v31_blocker_checkpoints() {
            for cp in cps {
                let wf = cp.workflow_id.clone();
                if cp.no_progress_count > 0 {
                    s.no_progress_counts
                        .entry(wf.clone())
                        .and_modify(|c| *c = (*c).max(cp.no_progress_count))
                        .or_insert(cp.no_progress_count);
                }
                if !cp.failed_fingerprints.is_empty() {
                    let entry = s.failed_fingerprints.entry(wf.clone()).or_default();
                    for fp in &cp.failed_fingerprints {
                        if !entry.contains(fp) {
                            entry.push(fp.clone());
                        }
                    }
                }
                s.checkpoints.insert(wf, cp);
            }
        }
        s
    }

    pub fn alloc_next_context_seq(&mut self) -> u64 {
        if self.next_context_seq == 0 {
            self.next_context_seq = 1;
        }
        let seq = self.next_context_seq;
        self.next_context_seq = seq.saturating_add(1);
        seq
    }

    pub fn current_context_epoch(&self, project_key: &str) -> u64 {
        self.context_epochs
            .get(project_key)
            .copied()
            .unwrap_or(1)
            .max(1)
    }

    pub fn push_context_entry_ram(&mut self, entry: ProjectContextEntry) {
        if entry.seq >= self.next_context_seq {
            self.next_context_seq = entry.seq.saturating_add(1);
        }
        if !entry.git_head.is_empty() {
            self.latest_git_head_by_project
                .insert(entry.project_key.clone(), entry.git_head.clone());
        }
        let list = self
            .context_ledger_by_project
            .entry(entry.project_key.clone())
            .or_default();
        list.push(entry);
        if list.len() > CONTEXT_LEDGER_RAM_CAP {
            let drop_n = list.len() - CONTEXT_LEDGER_RAM_CAP;
            list.drain(0..drop_n);
        }
    }

    pub fn current_plan_version(&self, workflow_id: &str) -> u32 {
        self.plan_versions
            .get(workflow_id)
            .and_then(|v| v.last())
            .map(|p| p.version)
            .unwrap_or(1)
    }

    pub fn latest_acceptance(&self, workflow_id: &str) -> Option<&AcceptanceHistoryRecord> {
        self.acceptance_history.get(workflow_id).and_then(|v| v.last())
    }

    pub fn business_status_for(&self, workflow_id: &str, task_state: TaskState) -> BusinessStatus {
        if let Some(st) = self.business_status.get(workflow_id) {
            return *st;
        }
        match task_state {
            TaskState::Draft | TaskState::Ready => BusinessStatus::NotStarted,
            TaskState::InProgress => BusinessStatus::Running,
            TaskState::Blocked
            | TaskState::Paused
            | TaskState::SuspendedQuota
            | TaskState::WaitingVerification
            | TaskState::WaitingTechnicalAcceptance => BusinessStatus::WaitingAction,
            TaskState::Accepted | TaskState::Completed => BusinessStatus::Accepted,
            TaskState::Failed => BusinessStatus::Failed,
            TaskState::Cancelled => BusinessStatus::Cancelled,
        }
    }

    pub fn status_badge(&self, workflow_id: &str, task_state: TaskState) -> (&'static str, &'static str) {
        let bs = self.business_status_for(workflow_id, task_state);
        (bs.label_vi(), bs.color_tone())
    }

    pub fn code_preservation_label(&self, workflow_id: &str) -> &'static str {
        self.code_preservation
            .get(workflow_id)
            .copied()
            .unwrap_or(CodePreservationStatus::NotReady)
            .label_vi()
    }
}

/// Validates and prepares prompt wrapping according to all 5 explicit General Chat modes
/// (`Exchange`, `Survey`, `QualityCheck`, `Plan`, `AdjustPlan`).
pub fn prepare_general_chat_prompt(
    channel_id: &str,
    mode: GeneralChatMode,
    raw_prompt: &str,
    plan_wrapped_prompt: Option<String>,
) -> Result<(String, Option<GeneralChatMode>), String> {
    if !is_writable_chat_channel(channel_id) {
        return Err(format!(
            "READ_ONLY_CHANNEL: Kênh '{}' chỉ cho phép xem lịch sử. Chỉ Kênh chung — Codex được phép nhập liệu.",
            channel_id
        ));
    }
    let suggestion = suggested_mode_switch_for_text(mode, raw_prompt);
    let final_prompt = match mode {
        GeneralChatMode::Exchange => raw_prompt.to_string(),
        GeneralChatMode::Survey => format!(
            "[CHẾ ĐỘ: {} — CHỈ ĐỌC, HỖ TRỢ KHẢO SÁT CODEBASE, TÍNH NĂNG VÀ CÔNG NGHỆ NGOÀI DỰ ÁN; KHÔNG TỰ SỬA MÃ NGUỒN, KHÔNG TỰ TẠO WORKFLOW]\n\n{}",
            mode.label_vi(),
            raw_prompt
        ),
        GeneralChatMode::QualityCheck => format!(
            "[CHẾ ĐỘ: {} — KIỂM TRA CHẤT LƯỢNG & BẢO MẬT CHỈ ĐỌC; ĐỀ XUẤT PHẠM VI/CHECKLIST, PHÂN LOẠI KẾT QUẢ RÕ RÀNG, KHÔNG TỰ SỬA MÃ NGUỒN]\n\n{}",
            mode.label_vi(),
            raw_prompt
        ),
        GeneralChatMode::Plan => plan_wrapped_prompt.unwrap_or_else(|| {
            format!(
                "[CHẾ ĐỘ: {}]\n\n{}",
                mode.label_vi(),
                raw_prompt
            )
        }),
        GeneralChatMode::AdjustPlan => format!(
            "[CHẾ ĐỘ: {} — CHỈ ĐỀ XUẤT ĐIỀU CHỈNH KẾ HOẠCH, KHÔNG TỰ CHẠY WORKFLOW]\n\n{}",
            mode.label_vi(),
            raw_prompt
        ),
    };
    Ok((final_prompt, suggestion))
}

/// Normalizes the user's preferred read-only Survey slot (`"auto" | "hydrogen" | "helium"`).
pub fn normalize_survey_target(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "hydrogen" | "slot2" | "02" => "hydrogen",
        "helium" | "agent6" | "agent_6" | "agent-6" | "slot6" | "06" => "helium",
        _ => "auto",
    }
}

/// Resolves the live AGY slot that executes read-only `Chế độ Khảo sát` (`Hydrogen` or `Helium`).
/// NEVER falls back silently to `Codex`!
pub fn resolve_survey_target_slot(
    snap: &RuntimeSnapshot,
    preferred: &str,
    vi: bool,
) -> Result<SlotId, String> {
    let norm = normalize_survey_target(preferred);
    match norm {
        "hydrogen" => {
            if snap.slot(SlotId::Hydrogen).connection_state == SlotConnectionState::Connected {
                Ok(SlotId::Hydrogen)
            } else {
                Err(if vi {
                    "Slot 02 · Hydrogen chưa kết nối. Vui lòng kết nối Hydrogen (hoặc chọn Helium / Tự động) tại trang Đặc vụ để khảo sát.".into()
                } else {
                    "Slot 02 · Hydrogen is not connected. Connect Hydrogen (or choose Helium / Auto) in Agents to run Survey mode.".into()
                })
            }
        }
        "helium" => {
            if snap.slot(SlotId::Agent6).connection_state == SlotConnectionState::Connected {
                Ok(SlotId::Agent6)
            } else {
                Err(if vi {
                    "Slot 06 · Helium chưa kết nối. Vui lòng kết nối Helium (hoặc chọn Hydrogen / Tự động) tại trang Đặc vụ để khảo sát.".into()
                } else {
                    "Slot 06 · Helium is not connected. Connect Helium (or choose Hydrogen / Auto) in Agents to run Survey mode.".into()
                })
            }
        }
        _ => {
            for &sid in &[SlotId::Agent6, SlotId::Hydrogen] {
                let s = snap.slot(sid);
                if s.connection_state == SlotConnectionState::Connected
                    && s.operation_state == SlotOperationState::Idle
                {
                    return Ok(sid);
                }
            }
            for &sid in &[SlotId::Agent6, SlotId::Hydrogen] {
                if snap.slot(sid).connection_state == SlotConnectionState::Connected {
                    return Ok(sid);
                }
            }
            Err(if vi {
                "Chế độ Khảo sát cần kết nối Slot 02 · Hydrogen hoặc Slot 06 · Helium (không gửi nhầm sang Codex). Vui lòng mở trang Đặc vụ và kết nối một trong hai slot này.".into()
            } else {
                "Survey mode requires Slot 02 · Hydrogen or Slot 06 · Helium to be connected (never falls back to Codex). Please connect one in Agents.".into()
            })
        }
    }
}

/// Non-failing slot preview for UI badges/placeholders while `Khảo sát` mode is selected.
pub fn preview_survey_target_slot(snap: &RuntimeSnapshot, preferred: &str) -> SlotId {
    match normalize_survey_target(preferred) {
        "hydrogen" => SlotId::Hydrogen,
        "helium" => SlotId::Agent6,
        _ => resolve_survey_target_slot(snap, "auto", true).unwrap_or(SlotId::Hydrogen),
    }
}

const CONTEXT_LEDGER_RAM_CAP: usize = 16;
const CONTEXT_DELTA_MAX_ENTRIES: usize = 8;
const CONTEXT_DELTA_MAX_BYTES: usize = 24_000;
const CONTEXT_DELTA_NEWEST_MAX_BYTES: usize = 16_000;
const CONTEXT_DELTA_OLDER_RESERVE_BYTES: usize = 1_800;
const CONTEXT_DELTA_MAX_AGE_MS: i64 = 12 * 3600 * 1000;

#[derive(Debug, Clone)]
pub struct DirectTurnContextMeta {
    pub project_key: String,
    pub chat_mode: String,
    pub actor_label: String,
    pub visible_prompt: String,
    pub watermark_key: String,
    pub forwarded_max_seq: u64,
    pub handover_watermark_key: String,
    pub handover_watermark_seq: u64,
    pub images: Vec<crate::runtime::chat_images::ChatImageAttachment>,
}

#[derive(Debug, Clone)]
pub struct PreparedDeltaContext {
    pub wire_prefix: String,
    pub max_included_seq: u64,
    pub watermark_key: String,
    pub handover_watermark_key: String,
    pub handover_watermark_seq: u64,
    pub pill_summary_vi: String,
    pub pill_summary_en: String,
}

fn normalize_ws_key(raw: &str) -> String {
    raw.trim()
        .replace('\\', "/")
        .trim_end_matches('/')
        .to_lowercase()
}

pub fn resolve_context_project_key(snap: &RuntimeSnapshot, workspace_path: &str) -> String {
    let norm = normalize_ws_key(workspace_path);
    if !norm.is_empty() && norm != "." {
        return norm;
    }
    if let Some(sel) = snap
        .registered_projects
        .iter()
        .find(|p| p.is_selected)
        .or_else(|| snap.registered_projects.first())
    {
        let sn = normalize_ws_key(&sel.workspace_path);
        if !sn.is_empty() && sn != "." {
            return sn;
        }
        if !sel.project_id.trim().is_empty() {
            return sel.project_id.trim().to_lowercase();
        }
    }
    "default".to_string()
}

fn truncate_utf8_prefix(raw: &str, max_bytes: usize) -> &str {
    if raw.len() <= max_bytes {
        return raw;
    }
    let mut end = max_bytes;
    while end > 0 && !raw.is_char_boundary(end) {
        end -= 1;
    }
    &raw[..end]
}

fn truncate_utf8_suffix(raw: &str, max_bytes: usize) -> &str {
    if raw.len() <= max_bytes {
        return raw;
    }
    let mut start = raw.len().saturating_sub(max_bytes);
    while start < raw.len() && !raw.is_char_boundary(start) {
        start += 1;
    }
    &raw[start..]
}

/// Preserves both the opening head (55%) and closing conclusion/recommendations (45%)
/// on valid UTF-8 boundaries whenever a report exceeds `max_bytes`.
pub fn smart_preserve_head_and_conclusion(raw: &str, max_bytes: usize) -> String {
    let trimmed = raw.trim();
    if trimmed.len() <= max_bytes {
        return trimmed.to_string();
    }
    let marker = "\n\n...[Đã lược bớt phần giữa để giữ trọn mở đầu & kết luận cuối]...\n\n";
    if max_bytes <= marker.len() + 32 {
        return format!("{}...", truncate_utf8_prefix(trimmed, max_bytes.saturating_sub(3)));
    }
    let avail = max_bytes - marker.len();
    let head_budget = (avail * 55) / 100;
    let tail_budget = avail - head_budget;
    let head = truncate_utf8_prefix(trimmed, head_budget).trim_end();
    let tail = truncate_utf8_suffix(trimmed, tail_budget).trim_start();
    format!("{}{}{}", head, marker, tail)
}

fn context_mode_short_label(mode: &str, vi: bool) -> &'static str {
    match mode {
        "survey" => if vi { "Khảo sát" } else { "Survey" },
        "exchange" => if vi { "Trao đổi" } else { "Exchange" },
        "plan" => if vi { "Lập kế hoạch" } else { "Plan" },
        "plan_adjustment" | "adjust_plan" => if vi { "Điều chỉnh KH" } else { "Plan Adjust" },
        "workflow_analysis" | "workflow_acceptance" | "workflow_milestone" => {
            if vi { "Quy trình" } else { "Workflow" }
        }
        "quality_check" => if vi { "Kiểm tra" } else { "Check" },
        _ => if vi { "Khác" } else { "Other" },
    }
}

fn format_delta_pill_summary(entries: &[&ProjectContextEntry], vi: bool) -> String {
    if entries.is_empty() {
        return String::new();
    }
    if entries.len() == 1 {
        let e = entries[0];
        let mode_lbl = context_mode_short_label(&e.source_mode, vi);
        let actor_short = e
            .actor_label
            .split('(')
            .next()
            .unwrap_or(&e.actor_label)
            .trim();
        return if vi {
            format!("1 mục {} gần nhất ({})", mode_lbl, actor_short)
        } else {
            format!("1 recent {} ({})", mode_lbl, actor_short)
        };
    }
    let mut kinds: Vec<&'static str> = Vec::new();
    for e in entries {
        let lbl = context_mode_short_label(&e.source_mode, vi);
        if !kinds.contains(&lbl) {
            kinds.push(lbl);
        }
    }
    if vi {
        format!("{} mục mới từ {}", entries.len(), kinds.join(" & "))
    } else {
        format!("{} new items from {}", entries.len(), kinds.join(" & "))
    }
}

/// Builds a compact one-time two-way handover packet when the primary coordinator switches
/// between `SlotId::Codex` and `SlotId::Carbon`. Never repeats once acknowledged by watermark.
fn build_coordinator_handover_supplement(
    snap: &RuntimeSnapshot,
    workspace_path: &str,
    project_key: &str,
    target_slot: SlotId,
    target_session_id: &str,
) -> Option<(String, String, u64, String, String)> {
    if !matches!(target_slot, SlotId::Codex | SlotId::Carbon) {
        return None;
    }
    let other_slot = if target_slot == SlotId::Carbon {
        SlotId::Codex
    } else {
        SlotId::Carbon
    };
    let wm_key = format!(
        "wm_handover:{}:{}:{}",
        project_key,
        target_slot.id_str(),
        target_session_id
    );
    let acked_seq = snap.v31.context_watermarks.get(&wm_key).copied().unwrap_or(0);

    let other_msgs = &snap.slot(other_slot).messages;
    let relevant_turns: Vec<&crate::runtime::LiveMessage> = other_msgs
        .iter()
        .filter(|m| {
            matches!(m.sender_kind.as_str(), "you" | "agent" | "error")
                && !m.body.trim().is_empty()
        })
        .collect();
    let max_other_seq = relevant_turns
        .iter()
        .map(|m| (m.seq_order.max(0) as u64).max(m.id))
        .max()
        .unwrap_or(0);

    // Check if there is an active/blocked workflow in this workspace worth handing over.
    let ws_norm = normalize_ws_key(workspace_path);
    let ws_tasks: Vec<_> = snap
        .orchestration
        .tasks
        .iter()
        .filter(|t| ws_norm.is_empty() || normalize_ws_key(&t.workspace_path) == ws_norm)
        .collect();
    let active_task = ws_tasks
        .iter()
        .find(|t| t.task_id == snap.orchestration.control.active_task_id)
        .or_else(|| ws_tasks.last())
        .copied();
    let has_workflow_ctx = active_task.is_some();

    let is_initial_carbon_takeover =
        target_slot == SlotId::Carbon && snap.is_carbon_coordinator() && acked_seq == 0;
    if !is_initial_carbon_takeover && max_other_seq <= acked_seq && !(acked_seq == 0 && has_workflow_ctx)
    {
        return None;
    }

    let mut sections: Vec<String> = Vec::new();
    let current_git_head = snap
        .v31
        .latest_git_head_by_project
        .get(project_key)
        .map(|s| s.as_str())
        .unwrap_or("");
    if !current_git_head.is_empty() {
        sections.push(format!("Git HEAD hiện tại: `{}`", current_git_head));
    }

    if !relevant_turns.is_empty() {
        let start = relevant_turns.len().saturating_sub(6);
        let tail = &relevant_turns[start..];
        let mut lines = Vec::new();
        for m in tail {
            let speaker = match m.sender_kind.as_str() {
                "you" => "Người dùng",
                "error" => "Lỗi",
                _ => other_slot.display_name(),
            };
            lines.push(format!(
                "- **{}**: {}",
                speaker,
                smart_preserve_head_and_conclusion(m.body.trim(), 1_400)
            ));
        }
        sections.push(format!(
            "### Hội thoại gần nhất từ {} (bàn giao ngữ cảnh):\n{}",
            other_slot.display_name(),
            lines.join("\n")
        ));

        // Explicitly highlight unanswered user request when previous coordinator errored or hit quota.
        let last_you = tail.iter().rev().find(|m| m.sender_kind == "you");
        if let Some(last_u) = last_you {
            let last_turn = tail.last();
            let unanswered = matches!(last_turn.map(|m| m.sender_kind.as_str()), Some("you") | Some("error"));
            if unanswered {
                sections.push(format!(
                    "⚠ **Yêu cầu người dùng chưa được {} trả lời hoàn chỉnh (cần ưu tiên xử lý):**\n{}",
                    other_slot.display_name(),
                    smart_preserve_head_and_conclusion(last_u.body.trim(), 1_200)
                ));
            }
        }
    }

    if let Some(task) = active_task {
        let mut wf_lines = vec![format!(
            "- Quy trình: **{}** (`{}`) · Trạng thái: `{}`",
            task.title,
            task.task_id,
            task.state.label()
        )];
        if !task.blocker_reason.trim().is_empty() {
            wf_lines.push(format!(
                "- Điểm chặn hiện tại: {}",
                smart_preserve_head_and_conclusion(task.blocker_reason.trim(), 800)
            ));
        }
        let completed_count = ws_tasks
            .iter()
            .filter(|t| t.technical_accepted || t.user_accepted)
            .count();
        wf_lines.push(format!(
            "- Tiến độ workspace: {}/{} bước đã đạt/nghiệm thu",
            completed_count,
            ws_tasks.len()
        ));
        let pending_perms: Vec<_> = snap
            .v31
            .permission_requests
            .iter()
            .filter(|p| {
                p.workflow_id == task.task_id
                    && matches!(p.status.as_str(), "pending" | "needs_info" | "denied")
            })
            .take(4)
            .collect();
        if !pending_perms.is_empty() {
            let perm_list: Vec<String> = pending_perms
                .iter()
                .map(|p| format!("{} [{}]: {}", p.step_id, p.status, p.reason))
                .collect();
            wf_lines.push(format!("- Quyền đang chờ/từ chối: {}", perm_list.join(" | ")));
        }
        sections.push(format!(
            "### Trạng thái quy trình đang hoạt động:\n{}",
            wf_lines.join("\n")
        ));
    }

    if sections.is_empty() {
        return None;
    }

    let header = format!(
        "[BÀN GIAO NGỮ CẢNH ĐIỀU PHỐI ({} → {}) — MỘT LẦN KHI TIẾP QUẢN]:\n",
        other_slot.display_name(),
        target_slot.display_name()
    );
    let block = format!("{}{}\n[KẾT THÚC BÀN GIAO]\n\n", header, sections.join("\n\n"));
    let next_wm_seq = max_other_seq.max(1);
    let pill_vi = format!("Bàn giao từ {} → {}", other_slot.display_name(), target_slot.display_name());
    let pill_en = format!("Handover {} → {}", other_slot.display_name(), target_slot.display_name());
    Some((block, wm_key, next_wm_seq, pill_vi, pill_en))
}

pub fn build_delta_context_for_recipient(
    snap: &RuntimeSnapshot,
    workspace_path: &str,
    _target_mode: GeneralChatMode,
    target_slot: SlotId,
    target_session_id: &str,
) -> Option<PreparedDeltaContext> {
    let project_key = resolve_context_project_key(snap, workspace_path);
    let current_epoch = snap.v31.current_context_epoch(&project_key);
    let wm_key = format!("wm:{}:{}:{}", project_key, target_slot.id_str(), target_session_id);
    let acked_seq = snap.v31.context_watermarks.get(&wm_key).copied().unwrap_or(0);
    let now_ms = Utc::now().timestamp_millis();

    let handover_opt = build_coordinator_handover_supplement(
        snap,
        workspace_path,
        &project_key,
        target_slot,
        target_session_id,
    );

    let mut rendered_rev: Vec<String> = Vec::new();
    let mut included_rev: Vec<&ProjectContextEntry> = Vec::new();

    if let Some(all_entries) = snap.v31.context_ledger_by_project.get(&project_key) {
        let mut candidates: Vec<&ProjectContextEntry> = all_entries
            .iter()
            .filter(|e| {
                if e.epoch != current_epoch || e.seq <= acked_seq {
                    return false;
                }
                if e.created_at_ms > 0 && now_ms.saturating_sub(e.created_at_ms) > CONTEXT_DELTA_MAX_AGE_MS {
                    return false;
                }
                if e.source_slot_id == target_slot.id_str()
                    && !target_session_id.is_empty()
                    && e.source_session_id == target_session_id
                {
                    return false;
                }
                !e.summary_body.trim().is_empty()
            })
            .collect();
        if candidates.len() > CONTEXT_DELTA_MAX_ENTRIES {
            let start = candidates.len() - CONTEXT_DELTA_MAX_ENTRIES;
            candidates = candidates[start..].to_vec();
        }

        let current_git_head = snap
            .v31
            .latest_git_head_by_project
            .get(&project_key)
            .map(|s| s.as_str())
            .unwrap_or("");

        let mut remaining_budget = CONTEXT_DELTA_MAX_BYTES;
        let total_cands = candidates.len();

        for (rev_idx, e) in candidates.iter().rev().enumerate() {
            let older_remaining = total_cands.saturating_sub(rev_idx + 1);
            let reserve = older_remaining.saturating_mul(CONTEXT_DELTA_OLDER_RESERVE_BYTES);
            let raw_cap = if rev_idx == 0 {
                CONTEXT_DELTA_NEWEST_MAX_BYTES
            } else {
                remaining_budget.saturating_sub(reserve.min(remaining_budget / 2))
            };
            let entry_budget = raw_cap.min(remaining_budget);
            if entry_budget < 220 {
                break;
            }
            let stale_note = if e.source_mode == "survey"
                && !e.git_head.is_empty()
                && !current_git_head.is_empty()
                && current_git_head != e.git_head
            {
                format!(
                    "⚠ [Lưu ý: Khảo sát này thực hiện tại commit {}, hiện mã nguồn đã sang commit {} — hãy kiểm tra lại tệp vừa sửa]\n",
                    e.git_head, current_git_head
                )
            } else {
                String::new()
            };
            let prompt_line = if !e.user_prompt.trim().is_empty() && !e.settled {
                format!(
                    "  Yêu cầu: {}\n",
                    smart_preserve_head_and_conclusion(&e.user_prompt, 500)
                )
            } else {
                String::new()
            };
            let header_line = format!("- **{}** (mốc #{}):\n", e.actor_label, e.seq);
            let overhead = header_line.len() + stale_note.len() + prompt_line.len();
            let body_budget = if e.settled {
                360usize.min(entry_budget.saturating_sub(overhead).max(80))
            } else {
                entry_budget.saturating_sub(overhead).max(180)
            };
            let body_text = smart_preserve_head_and_conclusion(&e.summary_body, body_budget);
            let block = format!("{}{}{}{}", header_line, stale_note, prompt_line, body_text);
            remaining_budget = remaining_budget.saturating_sub(block.len());
            rendered_rev.push(block);
            included_rev.push(*e);
        }
    }

    if rendered_rev.is_empty() && handover_opt.is_none() {
        return None;
    }

    let mut wire_prefix = String::new();
    let mut handover_wm_key = String::new();
    let mut handover_wm_seq = 0u64;
    let mut pill_parts_vi: Vec<String> = Vec::new();
    let mut pill_parts_en: Vec<String> = Vec::new();

    if let Some((ho_block, ho_key, ho_seq, ho_vi, ho_en)) = handover_opt {
        wire_prefix.push_str(&ho_block);
        handover_wm_key = ho_key;
        handover_wm_seq = ho_seq;
        pill_parts_vi.push(ho_vi);
        pill_parts_en.push(ho_en);
    }

    let max_included_seq = if !rendered_rev.is_empty() {
        rendered_rev.reverse();
        included_rev.reverse();
        let has_survey_for_coord = matches!(target_slot, SlotId::Codex | SlotId::Carbon)
            && included_rev.iter().any(|e| e.source_mode == "survey");
        let header = if has_survey_for_coord {
            "[SỔ NGỮ CẢNH CHUNG DỰ ÁN & NGỮ CẢNH KHẢO SÁT — KẾ THỪA DELTA TỰ ĐỘNG GIỮA CÁC CHẾ ĐỘ]:\n"
        } else {
            "[SỔ NGỮ CẢNH CHUNG DỰ ÁN — KẾ THỪA MẠCH TRAO ĐỔI & QUY TRÌNH MỚI NHẤT (CHỈ ĐỌC)]:\n"
        };
        wire_prefix.push_str(&format!(
            "{}{}\n[KẾT THÚC NGỮ CẢNH KẾ THỪA]\n\n",
            header,
            rendered_rev.join("\n\n")
        ));
        let s_vi = format_delta_pill_summary(&included_rev, true);
        let s_en = format_delta_pill_summary(&included_rev, false);
        if !s_vi.is_empty() {
            pill_parts_vi.push(s_vi);
        }
        if !s_en.is_empty() {
            pill_parts_en.push(s_en);
        }
        included_rev.iter().map(|e| e.seq).max().unwrap_or(acked_seq)
    } else {
        0
    };

    Some(PreparedDeltaContext {
        wire_prefix,
        max_included_seq,
        watermark_key: wm_key,
        handover_watermark_key: handover_wm_key,
        handover_watermark_seq: handover_wm_seq,
        pill_summary_vi: pill_parts_vi.join(" · "),
        pill_summary_en: pill_parts_en.join(" · "),
    })
}

pub fn preview_pending_context_pill_label(
    snap: &RuntimeSnapshot,
    workspace_path: &str,
    chat_mode_raw: &str,
    target_slot: SlotId,
    target_session_id: &str,
    vi: bool,
) -> String {
    let mode = GeneralChatMode::from_str_lossy(chat_mode_raw);
    match build_delta_context_for_recipient(snap, workspace_path, mode, target_slot, target_session_id) {
        Some(ctx) => {
            if vi {
                ctx.pill_summary_vi
            } else {
                ctx.pill_summary_en
            }
        }
        None => String::new(),
    }
}

pub fn build_recent_context_for_plan_adjustment(
    snap: &RuntimeSnapshot,
    workspace_path: &str,
) -> String {
    let project_key = resolve_context_project_key(snap, workspace_path);
    let current_epoch = snap.v31.current_context_epoch(&project_key);
    let now_ms = Utc::now().timestamp_millis();
    let Some(all_entries) = snap.v31.context_ledger_by_project.get(&project_key) else {
        return "(Chưa có khảo sát hoặc trao đổi bổ sung gần đây.)".to_string();
    };
    let mut candidates: Vec<&ProjectContextEntry> = all_entries
        .iter()
        .filter(|e| {
            e.epoch == current_epoch
                && !e.settled
                && matches!(
                    e.source_mode.as_str(),
                    "survey" | "exchange" | "workflow_analysis" | "workflow_acceptance"
                )
                && (e.created_at_ms <= 0 || now_ms.saturating_sub(e.created_at_ms) <= CONTEXT_DELTA_MAX_AGE_MS)
                && !e.summary_body.trim().is_empty()
        })
        .collect();
    if candidates.is_empty() {
        return "(Chưa có khảo sát hoặc trao đổi bổ sung gần đây.)".to_string();
    }
    if candidates.len() > 5 {
        candidates = candidates[candidates.len() - 5..].to_vec();
    }
    let current_git_head = snap
        .v31
        .latest_git_head_by_project
        .get(&project_key)
        .map(|s| s.as_str())
        .unwrap_or("");
    let mut remaining = 12_000usize;
    let mut rendered_rev: Vec<String> = Vec::new();
    for e in candidates.iter().rev() {
        if remaining < 220 {
            break;
        }
        let stale = if e.source_mode == "survey"
            && !e.git_head.is_empty()
            && !current_git_head.is_empty()
            && current_git_head != e.git_head
        {
            format!(
                "⚠ [Lưu ý: Khảo sát tại commit {}, hiện tại {}]\n",
                e.git_head, current_git_head
            )
        } else {
            String::new()
        };
        let cap = remaining.min(4_000).saturating_sub(stale.len() + 80).max(160);
        let body = smart_preserve_head_and_conclusion(&e.summary_body, cap);
        let block = format!("- **{}**:\n{}{}", e.actor_label, stale, body);
        remaining = remaining.saturating_sub(block.len());
        rendered_rev.push(block);
    }
    rendered_rev.reverse();
    rendered_rev.join("\n\n")
}

/// Evaluates whether a workflow step can transition to dispatch/execute/accept/complete
/// through the single fail-closed V3.1 `authorize_transition` gate.
#[allow(clippy::too_many_arguments)]
pub fn check_v31_transition_gate(
    snap: &RuntimeSnapshot,
    workflow_id: &str,
    stage_id: &str,
    step_id: &str,
    _target_action: &str,
    _acting_agent: &str,
    _required_op: &str,
    _file_scope: &[String],
    _command_spec: Option<&str>,
    _workspace_root: &str,
    _host_id: &str,
    recovery_session_id: &str,
) -> Result<(), String> {
    let now_ms = Utc::now().timestamp_millis();
    let active_req = snap
        .v31
        .pending_requests
        .iter()
        .find(|p| p.workflow_id == workflow_id && p.blocking && (step_id.is_empty() || p.step_id == step_id))
        .map(|p| &p.req);
    let has_open_defects = snap
        .v31
        .open_defects
        .iter()
        .any(|d| d.workflow_id == workflow_id && (step_id.is_empty() || d.step_id == step_id));
    if has_open_defects {
        return Err("OPEN_DEFECTS_BLOCKING".to_string());
    }
    let workflow_cancelled = snap
        .orchestration
        .tasks
        .iter()
        .find(|t| t.task_id == workflow_id)
        .is_some_and(|t| t.state == TaskState::Cancelled);
    let expected_req_kind = active_req.map(|r| r.kind.as_str());
    let ctx = TransitionAuthContext {
        pc_online: true,
        workflow_cancelled,
        require_not_cancelled: true,
        expected_stage_id: if stage_id.is_empty() { None } else { Some(stage_id) },
        actual_stage_id: stage_id,
        incomplete_dependencies: &[],
        expected_request_kind: expected_req_kind,
        active_request: active_req,
        caller_request_id: None, // Fail-closed when a blocking pending request is active!
        caller_request_version: None,
        caller_recovery_session_id: if recovery_session_id.is_empty() {
            None
        } else {
            Some(recovery_session_id)
        },
        caller_attempt_no: None,
        required_grant: None,
        now_ms,
    };
    authorize_transition(ctx).map_err(|code| code.to_string())
}

fn run_git_diff_raw(repo: &Path) -> Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.current_dir(repo).args(["diff", "-U3"]);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let out = cmd
        .output()
        .map_err(|e| format!("Không chạy được git diff: {}", e))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

fn normalize_slash_path(p: &str) -> String {
    p.trim()
        .replace('\\', "/")
        .trim_start_matches("./")
        .to_string()
}

fn hunk_matches_task_targets(hunk_path: &str, target_paths: &[String]) -> bool {
    let hp = normalize_slash_path(hunk_path);
    target_paths.iter().any(|tp| {
        let nt = normalize_slash_path(tp);
        !nt.is_empty()
            && (hp.eq_ignore_ascii_case(&nt)
                || hp.to_lowercase().ends_with(&format!("/{}", nt.to_lowercase()))
                || hp.to_lowercase().starts_with(&format!("{}/", nt.trim_end_matches('/').to_lowercase())))
    })
}

fn sha256_real_file(path: &Path) -> Result<String, String> {
    let meta = std::fs::metadata(path)
        .map_err(|e| format!("Không đọc được metadata tệp '{}': {}", path.display(), e))?;
    if !meta.is_file() {
        return Err(format!("Đường dẫn '{}' không phải tệp thường.", path.display()));
    }
    if meta.len() > 64 * 1024 * 1024 {
        return Err(format!("Tệp '{}' vượt giới hạn 64 MiB.", path.display()));
    }
    let bytes = std::fs::read(path)
        .map_err(|e| format!("Không đọc được tệp '{}': {}", path.display(), e))?;
    Ok(sha256_bytes(&bytes))
}

fn default_orchestrator_for_blocker(category: BlockerCategory, detail: &str) -> SlotId {
    let low = detail.to_ascii_lowercase();
    if matches!(category, BlockerCategory::ToolGapGui)
        || low.contains("gui")
        || low.contains("screenshot")
        || low.contains("wav")
        || low.contains("kiểm chứng")
        || low.contains("verify")
        || low.contains("ảnh")
    {
        SlotId::CarbonOrchestrator
    } else {
        SlotId::NeonOrchestrator
    }
}

fn record_orchestrator_channel_msg(
    g: &mut super::RuntimeInner,
    store: &StateStore,
    slot_id: SlotId,
    sender_kind: &str,
    author: &str,
    op_id: &str,
    meta: &str,
    body: &str,
    status: &str,
    streaming: bool,
) -> (u64, PersistedMessageRecord) {
    let now_ms = Utc::now().timestamp_millis();
    let msg_id = g.next_msg_id;
    g.next_msg_id += 1;
    let prov = slot_id.default_provider();
    let sid = {
        let s = g.snapshot.slot(slot_id);
        if !s.active_session_id.is_empty() {
            s.active_session_id.clone()
        } else if !s.selected_session_id.is_empty() {
            s.selected_session_id.clone()
        } else {
            format!("orch-{}", slot_id.id_str())
        }
    };
    let key = (prov.as_str().to_string(), sid.clone());
    let seq = {
        let entry = g.next_seq_by_session.entry(key).or_insert(1);
        let cur = *entry;
        *entry += 1;
        cur
    };
    let uid = format!("orch-{}-{}", slot_id.id_str(), Uuid::new_v4().simple());
    let lm = LiveMessage {
        id: msg_id,
        message_uid: uid.clone(),
        native_turn_id: String::new(),
        native_item_id: String::new(),
        slot_id: slot_id.id_str().to_string(),
        sender_kind: sender_kind.to_string(),
        author: author.to_string(),
        model_badge: slot_id
            .expected_fixed_model()
            .unwrap_or("orchestrator")
            .to_string(),
        meta: meta.to_string(),
        body: body.to_string(),
        provenance: "bridge_local".to_string(),
        status: status.to_string(),
        status_text: if streaming {
            format!("{} đang thực thi phục hồi...", slot_id.display_name())
        } else {
            String::new()
        },
        streaming,
        seq_order: seq,
        created_at_ms: now_ms,
    };
    g.snapshot.slot_mut(slot_id).messages.push(lm);
    let rec = PersistedMessageRecord {
        provider: prov.as_str().to_string(),
        native_session_id: sid,
        slot_id: slot_id.id_str().to_string(),
        message_uid: uid,
        native_turn_id: String::new(),
        native_item_id: String::new(),
        operation_id: op_id.to_string(),
        role: if sender_kind == "agent" {
            "assistant".to_string()
        } else if sender_kind == "error" {
            "error".to_string()
        } else {
            "bridge".to_string()
        },
        author: author.to_string(),
        meta: meta.to_string(),
        content_md: body.to_string(),
        seq_order: seq,
        status: status.to_string(),
        provenance: "bridge_local".to_string(),
        created_at: chrono::DateTime::from_timestamp_millis(now_ms)
            .unwrap_or_else(Utc::now)
            .to_rfc3339(),
    };
    let _ = store.upsert_conversation_message(&rec);
    (msg_id, rec)
}

impl RuntimeManager {
    pub fn v31_host_id(&self) -> String {
        std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_else(|_| "local-pc".to_string())
    }

    /// Sends a General Chat message enforcing all 5 explicit V3.1 chat modes:
    /// - `Survey`: dispatches directly (read-only) to `Slot 02 · Hydrogen` (`gemini-4-hydrogen`)
    ///   or `Slot 06 · Helium` (`gemini-helium`), NEVER to `Codex`.
    /// - `Exchange` / `QualityCheck` / `Plan` / `AdjustPlan`: dispatches to `Slot 01 · Codex`
    ///   while automatically inheriting any unforwarded completed `Hydrogen` / `Helium` survey findings
    ///   from `Kênh chung` on the wire prompt (keeping the visible user bubble clean).
    pub fn v31_send_general_chat(
        &self,
        channel_id: &str,
        mode_raw: &str,
        raw_prompt: String,
        plan_wrapped_prompt: Option<String>,
        workspace: &str,
    ) -> Result<Option<GeneralChatMode>, String> {
        self.v31_send_general_chat_ext(
            channel_id,
            mode_raw,
            None,
            raw_prompt,
            plan_wrapped_prompt,
            workspace,
        )
        .map(|(suggestion, _)| suggestion)
    }

    pub fn v31_send_general_chat_ext(
        &self,
        channel_id: &str,
        mode_raw: &str,
        survey_target_override: Option<&str>,
        raw_prompt: String,
        plan_wrapped_prompt: Option<String>,
        workspace: &str,
    ) -> Result<(Option<GeneralChatMode>, SlotId), String> {
        self.v31_send_general_chat_with_images(
            channel_id,
            mode_raw,
            survey_target_override,
            raw_prompt,
            plan_wrapped_prompt,
            workspace,
            Vec::new(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn v31_send_general_chat_with_images(
        &self,
        channel_id: &str,
        mode_raw: &str,
        survey_target_override: Option<&str>,
        raw_prompt: String,
        plan_wrapped_prompt: Option<String>,
        workspace: &str,
        images: Vec<crate::runtime::chat_images::ChatImageAttachment>,
    ) -> Result<(Option<GeneralChatMode>, SlotId), String> {
        if images.len() > crate::runtime::chat_images::MAX_CHAT_IMAGES_PER_MESSAGE {
            return Err("Mỗi tin nhắn chỉ được đính kèm tối đa 10 ảnh.".into());
        }
        let mode = GeneralChatMode::from_str_lossy(mode_raw);
        let effective_raw = if raw_prompt.trim().is_empty() && !images.is_empty() {
            "Hãy xem và phân tích hình ảnh đính kèm.".to_string()
        } else {
            raw_prompt.clone()
        };
        let (final_prompt, suggestion) =
            prepare_general_chat_prompt(channel_id, mode, &effective_raw, plan_wrapped_prompt)?;
        let visible_prompt = if raw_prompt.trim().is_empty() && !images.is_empty() {
            format!("[Đính kèm {} ảnh]", images.len())
        } else {
            raw_prompt.trim().to_string()
        };
        let image_wire_prefix = crate::runtime::chat_images::build_chat_image_wire_prefix(&images);

        let (target_slot, delta_ctx, project_key, actor_label, carbon_coord_header) = {
            let mut g = self.inner.lock().unwrap();
            let target_slot = if mode == GeneralChatMode::Survey {
                if let Some(ov) = survey_target_override {
                    if !ov.trim().is_empty() {
                        g.snapshot.v31.survey_target =
                            normalize_survey_target(ov).to_string();
                    }
                }
                g.snapshot.v31.last_chat_mode_used = mode;
                g.snapshot.v31.last_mode_suggestion = suggestion;
                let vi = g.snapshot.app_settings.language.trim() != "en";
                resolve_survey_target_slot(&g.snapshot, &g.snapshot.v31.survey_target, vi)?
            } else {
                g.snapshot.v31.last_chat_mode_used = mode;
                g.snapshot.v31.last_mode_suggestion = suggestion;
                g.snapshot.active_coordinator_slot()
            };
            let s = g.snapshot.slot(target_slot);
            let target_sid = if !s.active_session_id.is_empty() {
                s.active_session_id.clone()
            } else {
                s.selected_session_id.clone()
            };
            let project_key = resolve_context_project_key(&g.snapshot, workspace);
            let delta = build_delta_context_for_recipient(
                &g.snapshot,
                workspace,
                mode,
                target_slot,
                &target_sid,
            );
            let actor_label = if mode == GeneralChatMode::Survey {
                format!("{} (Khảo sát chỉ đọc)", target_slot.display_name())
            } else {
                format!("{} ({})", target_slot.display_name(), mode.label_vi())
            };
            let coord_hdr = if target_slot == SlotId::Carbon
                && g.snapshot.is_carbon_coordinator()
                && mode != GeneralChatMode::Survey
            {
                "[VAI TRÒ: CARBON COORDINATOR — CHỈ ĐỌC]\n\
Bạn đang đảm nhiệm vai trò Điều phối viên chính (Coordinator) thay thế tạm thời cho Codex trong Bridge V2.\n\
NGUYÊN TẮC BẮT BUỘC: CHỈ ĐỌC — KHÔNG sửa mã nguồn, KHÔNG chạy lệnh ghi workspace. Kế thừa đầy đủ ngữ cảnh bàn giao & quy trình bên dưới.\n\
Nếu người dùng yêu cầu lập kế hoạch (```bridge-plan ...```), luôn gán `executor` là `neon` hoặc `hydrogen` (KHÔNG gán `carbon` làm người viết code khi `carbon` kiểm chứng).\n\n"
            } else {
                ""
            };
            (target_slot, delta, project_key, actor_label, coord_hdr)
        };

        let (wm_key, forwarded_max_seq, ho_wm_key, ho_wm_seq) = delta_ctx
            .as_ref()
            .map(|d| {
                (
                    d.watermark_key.clone(),
                    d.max_included_seq,
                    d.handover_watermark_key.clone(),
                    d.handover_watermark_seq,
                )
            })
            .unwrap_or_default();
        let wire_prompt = match &delta_ctx {
            Some(d) => format!(
                "{}{}{}{}",
                carbon_coord_header, d.wire_prefix, image_wire_prefix, final_prompt
            ),
            None => format!("{}{}{}", carbon_coord_header, image_wire_prefix, final_prompt),
        };
        let ctx_meta = DirectTurnContextMeta {
            project_key,
            chat_mode: mode.as_str().to_string(),
            actor_label,
            visible_prompt: visible_prompt.clone(),
            watermark_key: wm_key,
            forwarded_max_seq,
            handover_watermark_key: ho_wm_key,
            handover_watermark_seq: ho_wm_seq,
            images,
        };
        self.send_message_with_wire_prompt_and_ctx(
            target_slot,
            visible_prompt,
            wire_prompt,
            workspace,
            Some(ctx_meta),
        )?;
        self.emit();
        Ok((suggestion, target_slot))
    }

    #[allow(clippy::too_many_arguments)]
    pub fn v31_record_project_context_event(
        &self,
        workspace_path: &str,
        source_mode: &str,
        source_slot_id: &str,
        source_session_id: &str,
        actor_label: &str,
        user_prompt: &str,
        raw_body: &str,
        git_head: &str,
        workflow_id: &str,
    ) {
        let trimmed_body = raw_body.trim();
        if trimmed_body.is_empty() {
            return;
        }
        let entry = {
            let mut g = self.inner.lock().unwrap();
            let project_key = resolve_context_project_key(&g.snapshot, workspace_path);
            let seq = g.snapshot.v31.alloc_next_context_seq();
            let epoch = g.snapshot.v31.current_context_epoch(&project_key);
            let e = ProjectContextEntry {
                seq,
                project_key,
                epoch,
                source_mode: source_mode.to_string(),
                source_slot_id: source_slot_id.to_string(),
                source_session_id: source_session_id.to_string(),
                actor_label: actor_label.to_string(),
                user_prompt: smart_preserve_head_and_conclusion(user_prompt, 800),
                summary_body: smart_preserve_head_and_conclusion(trimmed_body, 6_000),
                git_head: git_head.to_string(),
                workflow_id: workflow_id.to_string(),
                settled: false,
                created_at_ms: Utc::now().timestamp_millis(),
            };
            g.snapshot.v31.push_context_entry_ram(e.clone());
            e
        };
        let _ = self.store.v31_insert_project_context_entry(&entry);
    }

    pub fn v31_dismiss_pending_context(&self, workspace_path: &str) -> u64 {
        let (project_key, new_epoch) = {
            let mut g = self.inner.lock().unwrap();
            let pk = resolve_context_project_key(&g.snapshot, workspace_path);
            let next = g.snapshot.v31.current_context_epoch(&pk).saturating_add(1);
            g.snapshot.v31.context_epochs.insert(pk.clone(), next);
            (pk, next)
        };
        let _ = self.store.v31_upsert_context_watermark(
            &format!("epoch:{}", project_key),
            new_epoch,
            Utc::now().timestamp_millis(),
        );
        self.emit();
        new_epoch
    }

    pub fn v31_settle_project_context_for_workflow(
        &self,
        workspace_path: &str,
        workflow_id: &str,
    ) {
        let updated: Vec<ProjectContextEntry> = {
            let mut g = self.inner.lock().unwrap();
            let pk = resolve_context_project_key(&g.snapshot, workspace_path);
            let cur_epoch = g.snapshot.v31.current_context_epoch(&pk);
            let mut changed = Vec::new();
            if let Some(list) = g.snapshot.v31.context_ledger_by_project.get_mut(&pk) {
                for e in list.iter_mut() {
                    if e.epoch == cur_epoch
                        && !e.settled
                        && matches!(e.source_mode.as_str(), "survey" | "workflow_analysis")
                    {
                        e.settled = true;
                        let compact = smart_preserve_head_and_conclusion(&e.summary_body, 280);
                        e.summary_body = format!("[Đã chốt sau khi nghiệm thu {}] {}", workflow_id, compact);
                        changed.push(e.clone());
                    }
                }
            }
            changed
        };
        for e in updated {
            let _ = self.store.v31_insert_project_context_entry(&e);
        }
    }

    pub fn v31_set_survey_target(&self, target: &str) -> String {
        let norm = normalize_survey_target(target).to_string();
        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot.v31.survey_target = norm.clone();
        }
        self.emit();
        norm
    }

    pub fn v31_clear_mode_suggestion(&self) {
        let mut g = self.inner.lock().unwrap();
        g.snapshot.v31.last_mode_suggestion = None;
        drop(g);
        self.emit();
    }

    /// Persists initial stage hierarchy and PlanVersion v1 when a workflow plan is approved.
    pub fn v31_record_initial_plan_metadata(
        &self,
        workflow_id: &str,
        title: &str,
        step_ids: Vec<String>,
    ) -> Result<(), String> {
        let now_ms = Utc::now().timestamp_millis();
        let stage = WorkflowStageRecord {
            stage_id: format!("STG-{}-01", workflow_id),
            workflow_id: workflow_id.to_string(),
            title: format!("Giai đoạn 1 · {}", title),
            order_index: 1,
            step_ids,
        };
        let pv = PlanVersionRecord {
            workflow_id: workflow_id.to_string(),
            version: 1,
            summary: format!("Phiên bản kế hoạch khởi tạo v1: {}", title),
            created_at_ms: now_ms,
        };
        self.store.v31_upsert_stage(&stage)?;
        self.store.v31_save_plan_version(&pv)?;
        let mut g = self.inner.lock().unwrap();
        g.snapshot
            .v31
            .stages
            .retain(|s| s.stage_id != stage.stage_id);
        g.snapshot.v31.stages.push(stage);
        g.snapshot
            .v31
            .plan_versions
            .entry(workflow_id.to_string())
            .or_default()
            .push(pv);
        drop(g);
        self.emit();
        Ok(())
    }

    /// Adjusts a plan strictly from `general` + `adjust_plan` mode, preserving immutable prior acceptance history.
    pub fn v31_adjust_plan_post_acceptance(
        &self,
        caller_channel: &str,
        caller_mode_raw: &str,
        workflow_id: &str,
        summary: &str,
        affected_paths: Vec<String>,
        actor: &str,
    ) -> Result<PlanVersionRecord, String> {
        let caller_mode = GeneralChatMode::from_str_lossy(caller_mode_raw);
        let now_ms = Utc::now().timestamp_millis();
        let (cur_ver, was_accepted, prev_acc_missing) = {
            let g = self.inner.lock().unwrap();
            let cv = g.snapshot.v31.current_plan_version(workflow_id);
            let task_acc = g
                .orchestration
                .task(workflow_id)
                .map(|t| t.user_accepted || matches!(t.state, TaskState::Accepted | TaskState::Completed))
                .unwrap_or(false);
            let has_hist = g.snapshot.v31.latest_acceptance(workflow_id).is_some();
            (cv, task_acc, task_acc && !has_hist)
        };
        let patch = PlanPatchRequest {
            patch_id: format!("PATCH-{}", &Uuid::new_v4().simple().to_string()[..8].to_uppercase()),
            source_channel: caller_channel.to_string(),
            source_mode: caller_mode,
            workflow_id: workflow_id.to_string(),
            base_plan_version: cur_ver,
            summary: summary.trim().to_string(),
            affected_paths,
        };
        validate_plan_patch_origin(caller_channel, caller_mode, &patch, cur_ver)
            .map_err(|e| format!("{}: Chỉ được điều chỉnh kế hoạch từ Kênh chung ở chế độ 'Điều chỉnh kế hoạch'.", e))?;

        // Ensure prior acceptance is preserved immutably before bumping plan_version!
        if prev_acc_missing {
            let prior = AcceptanceHistoryRecord {
                acceptance_id: format!("ACC-{}", &Uuid::new_v4().simple().to_string()[..8].to_uppercase()),
                workflow_id: workflow_id.to_string(),
                plan_version: cur_ver,
                accepted_at_ms: now_ms,
                accepted_by: actor.to_string(),
                note: format!("Bảo toàn nghiệm thu trước khi điều chỉnh từ v{}", cur_ver),
            };
            self.store.v31_insert_acceptance_history(&prior)?;
            let mut g = self.inner.lock().unwrap();
            g.snapshot
                .v31
                .acceptance_history
                .entry(workflow_id.to_string())
                .or_default()
                .push(prior);
        }

        let next_pv = PlanVersionRecord {
            workflow_id: workflow_id.to_string(),
            version: cur_ver + 1,
            summary: patch.summary.clone(),
            created_at_ms: now_ms,
        };
        self.store.v31_save_plan_version(&next_pv)?;
        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot
                .v31
                .plan_versions
                .entry(workflow_id.to_string())
                .or_default()
                .push(next_pv.clone());
            if was_accepted {
                g.snapshot
                    .v31
                    .business_status
                    .insert(workflow_id.to_string(), BusinessStatus::NeedsReverify);
            }
            g.push_event(
                "V31-PLAN-ADJUST",
                actor,
                format!(
                    "Điều chỉnh kế hoạch {} lên v{} (giữ nguyên lịch sử nghiệm thu v{}): {}",
                    workflow_id, next_pv.version, cur_ver, next_pv.summary
                ),
                if was_accepted { "NeedsReverify" } else { "Updated" },
            );
        }
        self.emit();
        Ok(next_pv)
    }

    /// Creates/approves or denies a 9-dimension TTL-bounded grant (never permanent).
    #[allow(clippy::too_many_arguments)]
    pub fn v31_decide_grant(
        &self,
        workflow_id: &str,
        stage_id: &str,
        step_id: &str,
        grantee_agent: &str,
        grant_kind: GrantKind,
        decision: &str,
        ttl_minutes: i64,
        allowed_operations: Vec<String>,
        file_scope: Vec<String>,
        command_spec: Option<String>,
        recovery_session_id: &str,
        actor: &str,
    ) -> Result<Option<GrantRecord>, String> {
        if workflow_id.trim().is_empty() || step_id.trim().is_empty() {
            return Err("Thiếu workflow_id hoặc step_id.".into());
        }
        if decision.eq_ignore_ascii_case("deny") {
            let mut g = self.inner.lock().unwrap();
            g.snapshot
                .v31
                .pending_requests
                .retain(|p| !(p.workflow_id == workflow_id && p.step_id == step_id));
            g.snapshot
                .v31
                .business_status
                .insert(workflow_id.to_string(), BusinessStatus::WaitingAction);
            g.push_event(
                "V31-GRANT-DENY",
                actor,
                format!("Từ chối cấp quyền cho {} · {} ({}).", workflow_id, step_id, grantee_agent),
                "Denied",
            );
            drop(g);
            self.emit();
            return Ok(None);
        }
        if !decision.eq_ignore_ascii_case("approve") {
            return Err(format!(
                "INVALID_GRANT_DECISION: giá trị '{}' không hợp lệ (chỉ nhận 'approve' hoặc 'deny').",
                decision
            ));
        }

        let ttl_clamped = ttl_minutes.clamp(1, 240);
        let now_ms = Utc::now().timestamp_millis();
        let workspace_root = {
            let g = self.inner.lock().unwrap();
            g.orchestration
                .task(workflow_id)
                .map(|t| t.workspace_path.clone())
                .or_else(|| {
                    g.snapshot
                        .registered_projects
                        .iter()
                        .find(|p| p.is_selected)
                        .map(|p| p.workspace_path.clone())
                })
                .unwrap_or_default()
        };
        let grant_id = format!("GR-{}", &Uuid::new_v4().simple().to_string()[..8].to_uppercase());
        let rec = GrantRecord {
            grant_id: grant_id.clone(),
            host_id: self.v31_host_id(),
            workspace_root,
            workflow_id: workflow_id.to_string(),
            stage_id: stage_id.to_string(),
            step_id: step_id.to_string(),
            recovery_session_id: recovery_session_id.to_string(),
            grantee_agent: grantee_agent.to_string(),
            grant_kind,
            file_scope,
            allowed_operations: if allowed_operations.is_empty() {
                vec!["gui_control".to_string()]
            } else {
                allowed_operations
            },
            command_spec,
            expires_at_ms: now_ms + ttl_clamped * 60_000,
            status: GrantStatus::Active,
            audit_history: vec![GrantAuditEntry {
                at_ms: now_ms,
                action: "approved".into(),
                actor: actor.to_string(),
                note: format!("Cấp quyền có thời hạn {} phút ({}).", ttl_clamped, grantee_agent),
            }],
        };
        self.store.v31_upsert_grant(&rec)?;
        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot
                .v31
                .pending_requests
                .retain(|p| !(p.workflow_id == workflow_id && p.step_id == step_id));
            g.snapshot.v31.grants.retain(|x| x.grant_id != rec.grant_id);
            g.snapshot.v31.grants.insert(0, rec.clone());
            g.push_event(
                "V31-GRANT-ALLOW",
                actor,
                format!("Đã cấp quyền {} (TTL {}p) cho {}.", grant_id, ttl_clamped, grantee_agent),
                "Active",
            );
        }
        self.emit();
        Ok(Some(rec))
    }

    /// Immediately revokes a grant, marks any bound recovery session as revoked, and updates cache + SQLite.
    pub fn v31_revoke_grant(&self, grant_id: &str, actor: &str, reason: &str) -> Result<GrantRecord, String> {
        let mut rec = self
            .store
            .v31_get_grant(grant_id.trim())?
            .ok_or_else(|| format!("Không tìm thấy quyền '{}'.", grant_id))?;
        let now_ms = Utc::now().timestamp_millis();
        rec.revoke(now_ms, actor, reason);
        self.store.v31_upsert_grant(&rec)?;
        {
            let mut g = self.inner.lock().unwrap();
            if let Some(existing) = g
                .snapshot
                .v31
                .grants
                .iter_mut()
                .find(|x| x.grant_id == rec.grant_id)
            {
                *existing = rec.clone();
            } else {
                g.snapshot.v31.grants.insert(0, rec.clone());
            }
            let mut slots_to_cancel: Vec<SlotId> = Vec::new();
            let mut revoked_sessions: Vec<V31RecoverySession> = Vec::new();
            for rs in g.snapshot.v31.recovery_sessions.iter_mut() {
                if rs.grant_id == rec.grant_id && rs.status == "running" {
                    rs.status = "revoked".into();
                    rs.finished_at_ms = Some(now_ms);
                    rs.returned_summary = format!("Đã thu hồi quyền {}: {}", rec.grant_id, reason);
                    revoked_sessions.push(rs.clone());
                    let sid = if !rs.slot_id.is_empty() {
                        resolve_orchestrator_slot(&rs.slot_id)
                    } else {
                        resolve_orchestrator_slot(&rs.orchestrator_agent)
                    };
                    slots_to_cancel.push(sid);
                }
            }
            for rs in &revoked_sessions {
                let _ = self.store.v31_upsert_recovery_session(rs);
            }
            for sid in slots_to_cancel {
                if let Some(tx) = g.cancels.remove(&sid) {
                    let _ = tx.send(());
                }
            }
            g.snapshot
                .v31
                .business_status
                .insert(rec.workflow_id.clone(), BusinessStatus::WaitingAction);
            g.push_event(
                "V31-GRANT-REVOKE",
                actor,
                format!("Thu hồi tức thì quyền {} — dừng an toàn.", rec.grant_id),
                "Revoked",
            );
        }
        self.emit();
        Ok(rec)
    }

    /// Creates and persists a structured Flowcard permission request (never silent!)
    /// with full 10-field metadata and automatic PC/Mobile deduplication.
    #[allow(clippy::too_many_arguments)]
    pub fn v31_create_permission_request(
        &self,
        workflow_id: &str,
        stage_id: &str,
        step_id: &str,
        orchestrator_agent: &str,
        required_op: &str,
        file_scope: Vec<String>,
        command_spec: &str,
        gui_required: bool,
        ttl_minutes: i64,
        reason: &str,
    ) -> Result<V31PermissionRequest, String> {
        self.v31_create_permission_request_detailed(
            workflow_id,
            stage_id,
            step_id,
            orchestrator_agent,
            required_op,
            "",
            file_scope,
            BTreeMap::new(),
            command_spec,
            gui_required,
            ttl_minutes,
            reason,
            "",
            "",
        )
    }

    /// Full 10-field Section-8 Flowcard permission request creator with per-file rationale
    /// and deterministic deduplication across PC and Mobile.
    #[allow(clippy::too_many_arguments)]
    pub fn v31_create_permission_request_detailed(
        &self,
        workflow_id: &str,
        stage_id: &str,
        step_id: &str,
        orchestrator_agent: &str,
        required_op: &str,
        work_description: &str,
        file_scope: Vec<String>,
        mut file_reasons: BTreeMap<String, String>,
        command_spec: &str,
        gui_required: bool,
        ttl_minutes: i64,
        reason: &str,
        scope_limits: &str,
        impact_if_denied: &str,
    ) -> Result<V31PermissionRequest, String> {
        let slot = resolve_orchestrator_slot(orchestrator_agent);
        let now_ms = Utc::now().timestamp_millis();
        let machine_name = self.v31_host_id();
        let mut sorted_scope = file_scope.clone();
        sorted_scope.sort();
        let dedup_key = format!(
            "{}|{}|{}|{}|{}",
            workflow_id.trim(),
            step_id.trim(),
            slot.id_str(),
            required_op.trim(),
            sorted_scope.join(",")
        );
        // Deduplicate identical pending requests (e.g. PC & Mobile simultaneous click!)
        let (workspace_root, existing_dup) = {
            let g = self.inner.lock().unwrap();
            let ws = g
                .orchestration
                .task(workflow_id)
                .map(|t| t.workspace_path.clone())
                .or_else(|| {
                    g.snapshot
                        .registered_projects
                        .iter()
                        .find(|p| p.is_selected)
                        .map(|p| p.workspace_path.clone())
                })
                .unwrap_or_default();
            let dup = g
                .snapshot
                .v31
                .permission_requests
                .iter()
                .find(|r| {
                    (r.status == "pending" || r.status == "needs_info")
                        && ((r.dedup_key == dedup_key && !dedup_key.is_empty())
                            || (r.workflow_id == workflow_id
                                && (r.step_id == step_id || step_id.is_empty() || r.step_id.is_empty())
                                && r.orchestrator_slot_id == slot.id_str()
                                && r.required_op == required_op))
                })
                .cloned();
            (ws, dup)
        };
        if let Some(existing) = existing_dup {
            return Ok(existing);
        }
        for f in &file_scope {
            file_reasons.entry(f.clone()).or_insert_with(|| {
                if required_op == "write_source" || required_op == "scope_expansion" {
                    format!("Cần bổ sung tệp '{}' để xử lý đúng phạm vi bước này.", f)
                } else {
                    format!("Cần đọc hoặc kiểm chứng tệp '{}' trong phiên phục hồi.", f)
                }
            });
        }
        let work_desc = if !work_description.trim().is_empty() {
            work_description.trim().to_string()
        } else if gui_required {
            format!(
                "{} chạy ứng dụng và kiểm chứng thực tế trên máy thật cho bước {}.",
                slot.display_name(),
                step_id
            )
        } else if required_op == "write_source" || required_op == "scope_expansion" {
            format!(
                "{} sửa mã nguồn đúng trong {} tệp đã nêu của bước {}.",
                slot.display_name(),
                file_scope.len().max(1),
                step_id
            )
        } else {
            format!(
                "{} thực thi tác vụ phục hồi ({}) cho bước {}.",
                slot.display_name(),
                required_op,
                step_id
            )
        };
        let limits = if !scope_limits.trim().is_empty() {
            scope_limits.trim().to_string()
        } else {
            format!(
                "Chỉ có hiệu lực trên máy '{}', workspace '{}', khóa Single-Writer, không tắt sandbox, không đọc mật khẩu/token, tự hết hạn sau {} phút.",
                machine_name,
                if workspace_root.is_empty() { "hiện tại" } else { workspace_root.as_str() },
                ttl_minutes.clamp(1, 240)
            )
        };
        let denied_impact = if !impact_if_denied.trim().is_empty() {
            impact_if_denied.trim().to_string()
        } else {
            "Quy trình giữ nguyên trạng thái tạm dừng an toàn, không sửa tệp và không tự chạy lại cho đến khi bạn chọn phương án khác.".to_string()
        };
        let req = V31PermissionRequest {
            request_id: format!("PRM-{}", &Uuid::new_v4().simple().to_string()[..8].to_uppercase()),
            workflow_id: workflow_id.to_string(),
            stage_id: stage_id.to_string(),
            step_id: step_id.to_string(),
            orchestrator_slot_id: slot.id_str().to_string(),
            orchestrator_agent: slot.display_name().to_string(),
            required_op: required_op.to_string(),
            file_scope,
            command_spec: command_spec.to_string(),
            gui_required,
            ttl_minutes: ttl_minutes.clamp(1, 240),
            reason: reason.trim().to_string(),
            status: "pending".to_string(),
            grant_id: String::new(),
            created_at_ms: now_ms,
            decided_at_ms: None,
            work_description: work_desc,
            machine_name,
            workspace_root,
            file_reasons,
            approved_files: Vec::new(),
            scope_limits: limits,
            impact_if_denied: denied_impact,
            more_info_note: String::new(),
            dedup_key,
        };
        self.store.v31_upsert_permission_request(&req)?;
        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot
                .v31
                .permission_requests
                .retain(|r| r.request_id != req.request_id);
            g.snapshot.v31.permission_requests.insert(0, req.clone());
            g.snapshot
                .v31
                .business_status
                .insert(workflow_id.to_string(), BusinessStatus::WaitingAction);
            g.push_event(
                "V31-PERM-REQ",
                slot.display_name(),
                format!(
                    "Yêu cầu quyền {} tại {} · {} (TTL {}p): {}",
                    req.request_id, req.workflow_id, req.step_id, req.ttl_minutes, req.reason
                ),
                "Pending",
            );
        }
        self.emit();
        Ok(req)
    }

    /// Approves (full or partial), denies, or requests more info for a structured Flowcard permission request.
    pub fn v31_decide_permission_request(
        &self,
        request_id: &str,
        decision: &str,
        ttl_override: Option<i64>,
        actor: &str,
    ) -> Result<(V31PermissionRequest, Option<GrantRecord>), String> {
        self.v31_decide_permission_request_ext(request_id, decision, ttl_override, None, None, actor)
    }

    /// Extended Section-8 Flowcard permission decision supporting:
    /// - `"approve"` / `"approve_all"`: approves full requested file list
    /// - `"approve_partial"`: approves ONLY the user-selected subset of `req.file_scope`
    /// - `"deny"`: denies cleanly without burning failed attempt counter
    /// - `"request_more"`: requests additional justification from the agent while pausing safely
    /// Idempotently deduplicates concurrent approvals from PC & Mobile.
    pub fn v31_decide_permission_request_ext(
        &self,
        request_id: &str,
        decision: &str,
        ttl_override: Option<i64>,
        selected_files: Option<Vec<String>>,
        more_info_note: Option<&str>,
        actor: &str,
    ) -> Result<(V31PermissionRequest, Option<GrantRecord>), String> {
        let mut req = {
            let g = self.inner.lock().unwrap();
            g.snapshot
                .v31
                .permission_requests
                .iter()
                .find(|r| r.request_id == request_id)
                .cloned()
                .ok_or_else(|| format!("Không tìm thấy yêu cầu quyền '{}'.", request_id))?
        };
        let norm_dec = decision.trim().to_ascii_lowercase();

        // Deduplicate concurrent PC/Mobile decisions on already-resolved request!
        if req.status != "pending" && req.status != "needs_info" {
            let existing_grant = if !req.grant_id.is_empty() {
                let g = self.inner.lock().unwrap();
                g.snapshot
                    .v31
                    .grants
                    .iter()
                    .find(|gr| gr.grant_id == req.grant_id)
                    .cloned()
            } else {
                None
            };
            return Ok((req, existing_grant));
        }

        let now_ms = Utc::now().timestamp_millis();
        if norm_dec == "request_more" {
            req.status = "needs_info".to_string();
            req.more_info_note = more_info_note
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Người dùng yêu cầu agent giải thích rõ hơn trước khi duyệt quyền.")
                .to_string();
            req.decided_at_ms = Some(now_ms);
            self.store.v31_upsert_permission_request(&req)?;
            {
                let mut g = self.inner.lock().unwrap();
                if let Some(existing) = g
                    .snapshot
                    .v31
                    .permission_requests
                    .iter_mut()
                    .find(|r| r.request_id == req.request_id)
                {
                    *existing = req.clone();
                }
                g.push_event(
                    "V31-PERM-INFO",
                    actor,
                    format!("Yêu cầu bổ sung thông tin cho {}: {}", req.request_id, req.more_info_note),
                    "NeedsInfo",
                );
            }
            self.emit();
            return Ok((req, None));
        }

        let ttl = ttl_override.unwrap_or(req.ttl_minutes).clamp(1, 240);
        let ops = if req.gui_required && req.required_op != "gui_control" {
            vec![req.required_op.clone(), "gui_control".to_string()]
        } else {
            vec![req.required_op.clone()]
        };

        let (grant_decision, effective_files, final_status) = if norm_dec == "approve_partial" {
            let chosen = selected_files.unwrap_or_default();
            if chosen.is_empty() {
                return Err(
                    "PARTIAL_APPROVAL_EMPTY: Hãy chọn ít nhất 1 tệp khi duyệt một phần phạm vi.".into(),
                );
            }
            let allowed_set: BTreeSet<String> = req
                .file_scope
                .iter()
                .map(|p| normalize_slash_path(p).to_ascii_lowercase())
                .collect();
            let mut validated = Vec::new();
            for p in chosen {
                let np = normalize_slash_path(&p);
                if !allowed_set.is_empty() && !allowed_set.contains(&np.to_ascii_lowercase()) {
                    return Err(format!(
                        "PARTIAL_FILE_OUT_OF_REQUEST: Tệp '{}' không nằm trong đề xuất của yêu cầu '{}'.",
                        p, req.request_id
                    ));
                }
                if !validated.iter().any(|x: &String| x.eq_ignore_ascii_case(&p)) {
                    validated.push(p);
                }
            }
            ("approve", validated, "approved_partial")
        } else if norm_dec == "approve" || norm_dec == "approve_all" {
            ("approve", req.file_scope.clone(), "approved")
        } else if norm_dec == "deny" {
            ("deny", Vec::new(), "denied")
        } else {
            return Err(format!(
                "INVALID_GRANT_DECISION: giá trị '{}' không hợp lệ (chỉ nhận 'approve', 'approve_partial', 'deny', 'request_more').",
                decision
            ));
        };

        let grant_opt = self.v31_decide_grant(
            &req.workflow_id,
            &req.stage_id,
            &req.step_id,
            &req.orchestrator_agent,
            GrantKind::OrchestratorTempRescue,
            grant_decision,
            ttl,
            ops,
            effective_files.clone(),
            if req.command_spec.trim().is_empty() {
                None
            } else {
                Some(req.command_spec.clone())
            },
            "",
            actor,
        )?;

        req.ttl_minutes = ttl;
        req.decided_at_ms = Some(now_ms);
        req.status = final_status.to_string();
        req.approved_files = effective_files.clone();
        if let Some(ref gr) = grant_opt {
            req.grant_id = gr.grant_id.clone();
        }
        self.store.v31_upsert_permission_request(&req)?;
        let _ = self.store.resolve_notification(&req.request_id, final_status);

        // If files were approved for scope expansion / write_source, persist approved files
        // into the task's `target_paths` (ONLY the approved files — honoring partial approval!).
        let updated_task_opt = if grant_decision == "approve" && !effective_files.is_empty() {
            let mut g = self.inner.lock().unwrap();
            if let Some(existing) = g
                .snapshot
                .v31
                .permission_requests
                .iter_mut()
                .find(|r| r.request_id == req.request_id)
            {
                *existing = req.clone();
            }
            if let Some(t) = g.orchestration.tasks.iter_mut().find(|t| t.task_id == req.workflow_id) {
                let mut changed = false;
                for f in &effective_files {
                    if !t.target_paths.iter().any(|existing| {
                        normalize_slash_path(existing).eq_ignore_ascii_case(&normalize_slash_path(f))
                    }) {
                        t.target_paths.push(f.clone());
                        changed = true;
                    }
                }
                if changed {
                    t.updated_at = Utc::now().to_rfc3339();
                    let cloned = t.clone();
                    g.sync_orchestration_snapshot();
                    Some(cloned)
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            let mut g = self.inner.lock().unwrap();
            if let Some(existing) = g
                .snapshot
                .v31
                .permission_requests
                .iter_mut()
                .find(|r| r.request_id == req.request_id)
            {
                *existing = req.clone();
            }
            None
        };
        if let Some(t) = updated_task_opt {
            let _ = self.store.upsert_orchestrated_task(&t);
        }
        self.emit();
        Ok((req, grant_opt))
    }

    /// Records a blocker (e.g. GUI tool gap / permission limit), saves a resume checkpoint,
    /// creates a structured Flowcard permission request, and NEVER burns `MAX_NO_PROGRESS_ATTEMPTS = 3`
    /// for non-code blockers.
    pub fn v31_raise_blocker_and_checkpoint(
        &self,
        workflow_id: &str,
        stage_id: &str,
        step_id: &str,
        operation_id: &str,
        category: BlockerCategory,
        detail: &str,
    ) -> ResumeCheckpoint {
        let now_ms = Utc::now().timestamp_millis();
        let (cp, created_perm_opt) = {
            let mut g = self.inner.lock().unwrap();
            let cp = ResumeCheckpoint {
                workflow_id: workflow_id.to_string(),
                stage_id: stage_id.to_string(),
                step_id: step_id.to_string(),
                operation_id: operation_id.to_string(),
                attempt_no: *g.snapshot.v31.no_progress_counts.get(workflow_id).unwrap_or(&0),
                recovery_session_id: String::new(),
                completed_parts: vec!["pre_blocker_state".to_string()],
                saved_at_ms: now_ms,
                blocker_category: Some(category),
                updated_at: Utc::now().to_rfc3339(),
                ..Default::default()
            };
            g.snapshot
                .v31
                .checkpoints
                .insert(workflow_id.to_string(), cp.clone());
            g.snapshot.v31.business_status.insert(
                workflow_id.to_string(),
                if category == BlockerCategory::Cancelled {
                    BusinessStatus::Cancelled
                } else {
                    BusinessStatus::WaitingAction
                },
            );
            let mut created_perm: Option<V31PermissionRequest> = None;
            if matches!(
                category,
                BlockerCategory::ToolGapGui | BlockerCategory::WaitingPermission | BlockerCategory::OutOfScope
            ) {
                let req_id = format!("REQ-{}", &Uuid::new_v4().simple().to_string()[..8].to_uppercase());
                let cur_att = *g.snapshot.v31.no_progress_counts.get(workflow_id).unwrap_or(&0);
                g.snapshot.v31.pending_requests.push(V31PendingBlocker {
                    workflow_id: workflow_id.to_string(),
                    step_id: step_id.to_string(),
                    blocking: true,
                    req: PendingRequestRef {
                        request_id: req_id,
                        request_version: 1,
                        kind: format!("{:?}", category),
                        recovery_session_id: String::new(),
                        attempt_no: cur_att,
                        is_pending: true,
                    },
                });
                let target_slot = default_orchestrator_for_blocker(category, detail);
                let file_scope = g
                    .orchestration
                    .task(workflow_id)
                    .map(|t| t.target_paths.clone())
                    .unwrap_or_default();
                let gui_req = matches!(category, BlockerCategory::ToolGapGui)
                    || target_slot == SlotId::CarbonOrchestrator;
                let required_op = if gui_req {
                    "gui_control".to_string()
                } else {
                    "write_source".to_string()
                };
                let ws_for_prm = g
                    .orchestration
                    .task(workflow_id)
                    .map(|t| t.workspace_path.clone())
                    .unwrap_or_default();
                let mut fr_map = BTreeMap::new();
                for f in &file_scope {
                    fr_map.insert(
                        f.clone(),
                        format!("Cần truy cập '{}' để tháo gỡ điểm chặn: {}", f, detail.trim()),
                    );
                }
                let mut sorted_scope = file_scope.clone();
                sorted_scope.sort();
                let prm_dedup_key = format!(
                    "{}|{}|{}|{}|{}",
                    workflow_id.trim(),
                    step_id.trim(),
                    target_slot.id_str(),
                    required_op.trim(),
                    sorted_scope.join(",")
                );
                let already_pending = g.snapshot.v31.permission_requests.iter().any(|r| {
                    (r.status == "pending" || r.status == "needs_info")
                        && r.workflow_id == workflow_id
                        && r.step_id == step_id
                        && r.orchestrator_slot_id == target_slot.id_str()
                        && r.required_op == required_op
                });
                if !already_pending {
                    let prm = V31PermissionRequest {
                        request_id: format!("PRM-{}", &Uuid::new_v4().simple().to_string()[..8].to_uppercase()),
                        workflow_id: workflow_id.to_string(),
                        stage_id: stage_id.to_string(),
                        step_id: step_id.to_string(),
                        orchestrator_slot_id: target_slot.id_str().to_string(),
                        orchestrator_agent: target_slot.display_name().to_string(),
                        required_op: required_op.clone(),
                        file_scope: file_scope.clone(),
                        command_spec: String::new(),
                        gui_required: gui_req,
                        ttl_minutes: 30,
                        reason: detail.trim().to_string(),
                        status: "pending".to_string(),
                        grant_id: String::new(),
                        created_at_ms: now_ms,
                        decided_at_ms: None,
                        work_description: format!(
                            "{} xử lý điểm chặn '{}' tại bước {}.",
                            target_slot.display_name(),
                            category.label_vi(),
                            step_id
                        ),
                        machine_name: self.v31_host_id(),
                        workspace_root: ws_for_prm.clone(),
                        file_reasons: fr_map,
                        approved_files: Vec::new(),
                        scope_limits: format!(
                            "Chỉ hiệu lực trong workspace '{}' trong 30 phút, giữ khóa ghi duy nhất và không tắt sandbox.",
                            if ws_for_prm.is_empty() { "hiện tại" } else { ws_for_prm.as_str() }
                        ),
                        impact_if_denied: "Quy trình tiếp tục dừng an toàn tại bước này và chờ bạn chọn hướng xử lý khác.".to_string(),
                        more_info_note: String::new(),
                        dedup_key: prm_dedup_key,
                    };
                    g.snapshot.v31.permission_requests.insert(0, prm.clone());
                    created_perm = Some(prm);
                }
            }
            if category.counts_as_failed_attempt() {
                let cnt = g
                    .snapshot
                    .v31
                    .no_progress_counts
                    .entry(workflow_id.to_string())
                    .or_insert(0);
                *cnt += 1;
            }
            g.push_event(
                "V31-BLOCKER",
                "Runtime",
                format!("[{}] {} · {}: {}", category.label_vi(), workflow_id, step_id, detail),
                category.label_vi(),
            );
            (cp, created_perm)
        };
        if let Some(ref prm) = created_perm_opt {
            let _ = self.store.v31_upsert_permission_request(prm);
        }
        let _ = self.store.upsert_v31_blocker_checkpoint(&cp);
        self.emit();
        cp
    }

    /// Starts a REAL scoped Neon/Carbon Orchestrator recovery turn verified through `check_grant_usable`,
    /// live Orchestrator runtime availability, and Single-Writer lock.
    /// NEVER creates a fake `"running"` record when offline or lacking grant, and NEVER fabricates evidence!
    #[allow(clippy::too_many_arguments)]
    pub fn v31_start_orchestrator_recovery(
        &self,
        workflow_id: &str,
        stage_id: &str,
        step_id: &str,
        orchestrator_agent: &str,
        required_op: &str,
        file_scope: &[String],
        command_spec: Option<&str>,
        reason: &str,
    ) -> Result<V31RecoverySession, String> {
        let now_ms = Utc::now().timestamp_millis();
        let host_id = self.v31_host_id();
        let target_slot = resolve_orchestrator_slot(orchestrator_agent);
        let canonical_agent = target_slot.display_name().to_string();
        let rs_id = format!("REC-{}", &Uuid::new_v4().simple().to_string()[..8].to_uppercase());
        let cmd_str = command_spec.unwrap_or("").trim().to_string();

        // Step 1: Check grant validity BEFORE lock/dispatch. If missing/expired, persist a structured
        // permission request directly at the exact Flowcard!
        let (ws_root, grant_check) = {
            let mut g = self.inner.lock().unwrap();
            let ws_root = g
                .orchestration
                .task(workflow_id)
                .map(|t| t.workspace_path.clone())
                .or_else(|| {
                    g.snapshot
                        .registered_projects
                        .iter()
                        .find(|p| p.is_selected)
                        .map(|p| p.workspace_path.clone())
                })
                .unwrap_or_default();
            for gr in &mut g.snapshot.v31.grants {
                gr.refresh_expiry(now_ms);
            }
            let ctx = GrantCheckContext {
                host_id: &host_id,
                workspace_root: &ws_root,
                workflow_id,
                stage_id,
                step_id,
                recovery_session_id: "",
                agent: &canonical_agent,
                operation: required_op,
                paths: file_scope,
            };
            let matched = g.snapshot.v31.grants.iter_mut().find_map(|gr| {
                if check_grant_usable(gr, now_ms, &ctx).is_ok() {
                    Some(gr.clone())
                } else {
                    None
                }
            });
            (ws_root, matched)
        };
        let matched = match grant_check {
            Some(gr) => gr,
            None => {
                let _ = self.v31_create_permission_request(
                    workflow_id,
                    stage_id,
                    step_id,
                    &canonical_agent,
                    required_op,
                    file_scope.to_vec(),
                    &cmd_str,
                    required_op == "gui_control" || target_slot == SlotId::CarbonOrchestrator,
                    30,
                    if reason.trim().is_empty() {
                        "Cần cấp quyền TTL trước khi giao nhiệm vụ cho Orchestrator."
                    } else {
                        reason
                    },
                );
                return Err(format!(
                    "MISSING_OR_EXPIRED_GRANT: Đã tạo yêu cầu cấp quyền cho {} tại Flowcard {}. Hãy duyệt quyền (TTL) rồi chạy lại.",
                    canonical_agent, step_id
                ));
            }
        };

        // Step 2: Enforce target Orchestrator runtime online/available BEFORE creating any `"running"` record!
        let runtime_online = {
            let g = self.inner.lock().unwrap();
            let slot_conn = g.snapshot.slot(target_slot).connection_state;
            #[cfg(test)]
            let has_test_fn = self.test_live_turn_fn.lock().unwrap().is_some();
            #[cfg(not(test))]
            let has_test_fn = false;
            slot_conn == SlotConnectionState::Connected || has_test_fn
        };
        if !runtime_online {
            let mut g = self.inner.lock().unwrap();
            g.push_event(
                "V31-ORCH-OFFLINE",
                &canonical_agent,
                format!(
                    "Chưa thể giao {} cho {} vì runtime Antigravity đang ngoại tuyến.",
                    workflow_id, canonical_agent
                ),
                "Offline",
            );
            drop(g);
            self.emit();
            return Err(format!(
                "ORCHESTRATOR_OFFLINE: {} chưa kết nối runtime Antigravity. Vui lòng kết nối tại trang Đặc vụ rồi thử lại.",
                canonical_agent
            ));
        }

        // Step 3: Enforce SoD (classifying Artifact / TestData / ProductSource accurately), acquire Single-Writer lock, create recovery record, and post dispatch prompt
        // directly into the Orchestrator's OWN dedicated read-only conversation channel!
        let (rec, asst_msg_id, asst_uid, asst_seq, asst_created_ms, native_sid, lang_vi) = {
            let mut g = self.inner.lock().unwrap();
            let write_cat = if required_op == "write_source" {
                WriteFileCategory::ProductSource
            } else if file_scope.iter().any(|p| {
                let low = p.to_ascii_lowercase();
                low.contains(".test.") || low.contains("_test") || low.contains("fixture")
            }) {
                WriteFileCategory::TestData
            } else {
                WriteFileCategory::Artifact
            };
            let authors = g
                .snapshot
                .v31
                .code_authors
                .entry(workflow_id.to_string())
                .or_default();
            // P1-6: Enforce independent verifier SoD PRE-DISPATCH (before acquiring lock or spawning turn!)
            if target_slot == SlotId::CarbonOrchestrator && required_op != "write_source" {
                verify_independent_verifier(&canonical_agent, authors)
                    .map_err(|e| format!("{}: Không thể tự kiểm chứng mã do chính mình sửa.", e))?;
            }
            let _ = check_agent_write_sod(
                &canonical_agent,
                write_cat,
                required_op == "write_source",
                authors,
            )
            .map_err(|e| e.to_string())?;

            let _ = g
                .snapshot
                .v31
                .locks
                .acquire(crate::orchestration::v31_hardening::WorkspaceLockRecord {
                    workspace_root: ws_root.clone(),
                    workflow_id: workflow_id.to_string(),
                    step_id: step_id.to_string(),
                    agent: canonical_agent.clone(),
                    operation_id: rs_id.clone(),
                    lock_kind: required_op.to_string(),
                    paths: file_scope.to_vec(),
                    status: crate::orchestration::v31_hardening::WorkspaceLockStatus::Active,
                    acquired_at_ms: now_ms,
                })
                .map_err(|e| format!("{}: Workspace đang bị phiên khác giữ khóa ghi.", e))?;

            let native_sid = {
                let s = g.snapshot.slot(target_slot);
                if !s.active_session_id.is_empty() {
                    s.active_session_id.clone()
                } else if !s.selected_session_id.is_empty() {
                    s.selected_session_id.clone()
                } else {
                    format!("orch-{}", target_slot.id_str())
                }
            };
            let cp = g
                .snapshot
                .v31
                .checkpoints
                .entry(workflow_id.to_string())
                .or_insert_with(|| ResumeCheckpoint {
                    workflow_id: workflow_id.to_string(),
                    stage_id: stage_id.to_string(),
                    step_id: step_id.to_string(),
                    operation_id: String::new(),
                    attempt_no: 1,
                    recovery_session_id: rs_id.clone(),
                    completed_parts: Vec::new(),
                    saved_at_ms: now_ms,
                    ..Default::default()
                });
            cp.recovery_session_id = rs_id.clone();

            let scope_txt = if file_scope.is_empty() {
                "(theo ngữ cảnh bước)".to_string()
            } else {
                file_scope.join(", ")
            };
            let meta_tag = format!("WF={} | STEP={} | REC={}", workflow_id, step_id, rs_id);
            let dispatch_prompt = format!(
                "[Giao nhiệm vụ phục hồi {}]\n- Workflow: {}\n- Giai đoạn: {}\n- Bước: {}\n- Quyền TTL: {} (op: {})\n- Phạm vi tệp: {}\n- Lệnh: {}\n- Lý do: {}\n\nYêu cầu: Thực hiện đúng phạm vi được cấp phép, trả về tóm tắt kết quả và đường dẫn hiện vật kiểm chứng thực tế.",
                rs_id,
                workflow_id,
                stage_id,
                step_id,
                matched.grant_id,
                required_op,
                scope_txt,
                if cmd_str.is_empty() { "không chỉ định" } else { &cmd_str },
                reason.trim(),
            );
            record_orchestrator_channel_msg(
                &mut g,
                &self.store,
                target_slot,
                "bridge",
                "Bridge V2 · Điều phối",
                &rs_id,
                &meta_tag,
                &dispatch_prompt,
                "completed",
                false,
            );
            let (asst_msg_id, asst_rec) = record_orchestrator_channel_msg(
                &mut g,
                &self.store,
                target_slot,
                "agent",
                &canonical_agent,
                &rs_id,
                &meta_tag,
                "",
                "streaming",
                true,
            );

            let rs = V31RecoverySession {
                recovery_session_id: rs_id.clone(),
                workflow_id: workflow_id.to_string(),
                stage_id: stage_id.to_string(),
                step_id: step_id.to_string(),
                slot_id: target_slot.id_str().to_string(),
                orchestrator_agent: canonical_agent.clone(),
                required_op: required_op.to_string(),
                reason: reason.to_string(),
                grant_id: matched.grant_id.clone(),
                native_session_id: native_sid.clone(),
                native_turn_id: String::new(),
                progress_summary: format!("Đang giao nhiệm vụ tới runtime {}...", canonical_agent),
                artifact_paths: Vec::new(),
                status: "running".into(),
                returned_summary: String::new(),
                returned_evidence_id: String::new(),
                started_at_ms: now_ms,
                finished_at_ms: None,
            };
            g.snapshot.v31.recovery_sessions.insert(0, rs.clone());
            {
                let sv = g.snapshot.slot_mut(target_slot);
                sv.operation_state = SlotOperationState::Sending;
                sv.last_operation_id = rs_id.clone();
                sv.current_assignment = format!("Phục hồi {} · {}", workflow_id, step_id);
                sv.active_recovery_session_id = rs_id.clone();
                sv.active_recovery_workflow_id = workflow_id.to_string();
                sv.active_recovery_step_id = step_id.to_string();
            }
            g.snapshot
                .v31
                .business_status
                .insert(workflow_id.to_string(), BusinessStatus::Running);
            g.push_event(
                "V31-ORCH-DISPATCH",
                &canonical_agent,
                format!("Đã giao phiên phục hồi {} tới runtime {} ({} · {}).", rs_id, canonical_agent, workflow_id, step_id),
                "Running",
            );
            let lang_vi = g
                .snapshot
                .app_settings
                .language
                .trim()
                .eq_ignore_ascii_case("vi");
            (rs, asst_msg_id, asst_rec.message_uid, asst_rec.seq_order, now_ms, native_sid, lang_vi)
        };
        let _ = self.store.v31_upsert_recovery_session(&rec);
        self.emit();

        // Step 4: Spawn REAL Orchestrator turn asynchronously and auto-finalize ONLY on real turn end!
        let inner = Arc::clone(&self.inner);
        let store = self.store.clone();
        let on_update = Arc::clone(&self.on_update);
        let handle_slot = Arc::clone(self.handles.get(&target_slot).expect("orchestrator slot handle"));
        #[cfg(test)]
        let test_turn_fn = self.test_live_turn_fn.lock().unwrap().clone();
        let rs_id_bg = rec.recovery_session_id.clone();
        let wf_id_bg = workflow_id.to_string();
        let step_id_bg = step_id.to_string();
        let ws_bg = ws_root.clone();
        let scope_bg = file_scope.to_vec();
        let req_op_bg = required_op.to_string();
        let reason_bg = reason.to_string();
        let cmd_bg = cmd_str.clone();
        let stage_id_bg = rec.stage_id.clone();
        let agent_bg = canonical_agent.clone();

        self.tokio_rt.spawn(async move {
            let prompt_for_runtime = format!(
                "Bạn là {} thực hiện phiên phục hồi {} cho Workflow {} / Bước {}.\nQuyền: {} (op: {})\nPhạm vi tệp: {:?}\nLệnh: {}\nLý do chặn: {}\nHãy thực thi nhiệm vụ trong phạm vi được cấp quyền và trả về báo cáo kết quả ngắn gọn bằng tiếng Việt.",
                agent_bg, rs_id_bg, wf_id_bg, step_id_bg, matched.grant_id, req_op_bg, scope_bg, cmd_bg, reason_bg
            );
            let (ev_tx, mut ev_rx) = mpsc::channel::<TurnEvent>(64);
            let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
            {
                let mut g = inner.lock().unwrap();
                g.cancels.insert(target_slot, cancel_tx);
            }

            let inner_ev = Arc::clone(&inner);
            let on_ev = Arc::clone(&on_update);
            let rs_ev = rs_id_bg.clone();
            let pump = tokio::spawn(async move {
                while let Some(ev) = ev_rx.recv().await {
                    let snap_opt = {
                        let mut g = inner_ev.lock().unwrap();
                        let mut rs_turn_update: Option<String> = None;
                        let mut rs_progress_update: Option<String> = None;
                        {
                            let s = g.snapshot.slot_mut(target_slot);
                            if let Some(m) = s.messages.iter_mut().find(|m| m.id == asst_msg_id) {
                                match ev {
                                    TurnEvent::TurnStarted { turn_id } => {
                                        m.native_turn_id = turn_id.clone();
                                        rs_turn_update = Some(turn_id);
                                        rs_progress_update = Some(format!("{} đã nhận lượt thực thi...", agent_bg));
                                    }
                                    TurnEvent::TextDelta { text } => {
                                        m.body.push_str(&text);
                                        m.status_text.clear();
                                        rs_progress_update = Some(m.body.chars().take(120).collect());
                                    }
                                    TurnEvent::ToolActivity { summary } => {
                                        m.status_text = summary.clone();
                                        rs_progress_update = Some(summary);
                                    }
                                    TurnEvent::ApprovalDeclinedSafely { detail, .. } => {
                                        m.status_text = detail.clone();
                                        rs_progress_update = Some(detail);
                                    }
                                    _ => {}
                                }
                            }
                        }
                        if rs_turn_update.is_some() || rs_progress_update.is_some() {
                            if let Some(rs) = g.snapshot.v31.recovery_sessions.iter_mut().find(|r| r.recovery_session_id == rs_ev) {
                                if let Some(tid) = rs_turn_update {
                                    rs.native_turn_id = tid;
                                }
                                if let Some(ps) = rs_progress_update {
                                    rs.progress_summary = ps;
                                }
                            }
                        }
                        Some(g.snapshot.clone())
                    };
                    if let Some(sn) = snap_opt {
                        (on_ev)(sn);
                    }
                }
            });

            let outcome = {
                #[cfg(test)]
                if let Some(tf) = test_turn_fn {
                    tf(target_slot, &prompt_for_runtime, &ws_bg, ev_tx)
                } else {
                    let mut guard = handle_slot.lock().await;
                    match guard.as_mut() {
                        Some(SlotHandle::Agy(conn)) => {
                            let policy = if req_op_bg == "write_source" && !scope_bg.is_empty() {
                                NativeTurnPermissionPolicy::authorized_scoped_write(
                                    &ws_bg,
                                    scope_bg.clone(),
                                    "OrchestratorRecovery",
                                    lang_vi,
                                )
                            } else {
                                NativeTurnPermissionPolicy::read_only_in_workspace(
                                    &ws_bg,
                                    "OrchestratorRecovery",
                                    lang_vi,
                                )
                            };
                            conn.send_message(&prompt_for_runtime, None, &policy, None, ev_tx, cancel_rx).await
                        }
                        _ => {
                            drop(ev_tx);
                            TurnOutcome {
                                turn_id: String::new(),
                                end_kind: TurnEndKind::Failed,
                                final_text: String::new(),
                                model_observed: None,
                                effort_observed: None,
                                quota_snapshot: None,
                                error_detail: Some(format!("{} runtime handle không còn kết nối.", target_slot.display_name())),
                                uncertain_dispatch: false,
                                process_exited: true,
                                reused_connection: false,
                            }
                        }
                    }
                }
                #[cfg(not(test))]
                {
                    let mut guard = handle_slot.lock().await;
                    match guard.as_mut() {
                        Some(SlotHandle::Agy(conn)) => {
                            let policy = if req_op_bg == "write_source" && !scope_bg.is_empty() {
                                NativeTurnPermissionPolicy::authorized_scoped_write(
                                    &ws_bg,
                                    scope_bg.clone(),
                                    "OrchestratorRecovery",
                                    lang_vi,
                                )
                            } else {
                                NativeTurnPermissionPolicy::read_only_in_workspace(
                                    &ws_bg,
                                    "OrchestratorRecovery",
                                    lang_vi,
                                )
                            };
                            conn.send_message(&prompt_for_runtime, None, &policy, None, ev_tx, cancel_rx).await
                        }
                        _ => {
                            drop(ev_tx);
                            TurnOutcome {
                                turn_id: String::new(),
                                end_kind: TurnEndKind::Failed,
                                final_text: String::new(),
                                model_observed: None,
                                effort_observed: None,
                                quota_snapshot: None,
                                error_detail: Some(format!("{} runtime handle không còn kết nối.", target_slot.display_name())),
                                uncertain_dispatch: false,
                                process_exited: true,
                                reused_connection: false,
                            }
                        }
                    }
                }
            };
            let _ = pump.await;

            // Update dedicated Orchestrator channel message with real final result
            let final_text = if !outcome.final_text.trim().is_empty() {
                outcome.final_text.trim().to_string()
            } else {
                outcome.error_detail.clone().unwrap_or_default()
            };
            let status_key = match outcome.end_kind {
                TurnEndKind::Completed => "completed",
                TurnEndKind::Cancelled => "cancelled",
                TurnEndKind::Interrupted => "interrupted",
                _ => "failed",
            };
            let meta_tag = format!("WF={} | STEP={} | REC={}", wf_id_bg, step_id_bg, rs_id_bg);
            {
                let mut g = inner.lock().unwrap();
                let s = g.snapshot.slot_mut(target_slot);
                s.operation_state = SlotOperationState::Idle;
                if outcome.process_exited {
                    s.active_session_id.clear();
                    s.connection_state = SlotConnectionState::ConnectionFailed;
                }
                if let Some(m) = s.messages.iter_mut().find(|m| m.id == asst_msg_id) {
                    m.streaming = false;
                    m.status_text.clear();
                    m.status = status_key.to_string();
                    m.native_turn_id = outcome.turn_id.clone();
                    if !final_text.is_empty() {
                        m.body = final_text.clone();
                    }
                    if outcome.end_kind != TurnEndKind::Completed {
                        m.sender_kind = "error".to_string();
                    }
                }
            }
            let _ = store.upsert_conversation_message(&PersistedMessageRecord {
                provider: target_slot.default_provider().as_str().to_string(),
                native_session_id: native_sid,
                slot_id: target_slot.id_str().to_string(),
                message_uid: asst_uid,
                native_turn_id: outcome.turn_id.clone(),
                native_item_id: String::new(),
                operation_id: rs_id_bg.clone(),
                role: if outcome.end_kind == TurnEndKind::Completed { "assistant".into() } else { "error".into() },
                author: target_slot.display_name().to_string(),
                meta: meta_tag,
                content_md: final_text.clone(),
                seq_order: asst_seq,
                status: status_key.to_string(),
                provenance: "bridge_local".to_string(),
                created_at: chrono::DateTime::from_timestamp_millis(asst_created_ms)
                    .unwrap_or_else(Utc::now)
                    .to_rfc3339(),
            });

            // Auto-finalize ONLY from real turn outcome (NEVER fake completion on error/cancel/disconnect!)
            let fin_now = Utc::now().timestamp_millis();
            if outcome.end_kind == TurnEndKind::Completed && !final_text.trim().is_empty() {
                // Write real execution transcript artifact inside `<workspace>/.bridge/recovery/<rs_id>.md`
                let rec_dir = Path::new(&ws_bg).join(".bridge").join("recovery");
                let _ = std::fs::create_dir_all(&rec_dir);
                let transcript_path = rec_dir.join(format!("{}.md", rs_id_bg));
                let transcript_body = format!(
                    "# Báo cáo phục hồi {}\n- Agent: {}\n- Workflow: {} · Bước: {}\n- Native Turn: {}\n- Hoàn tất lúc: {}\n\n{}\n",
                    rs_id_bg,
                    target_slot.display_name(),
                    wf_id_bg,
                    step_id_bg,
                    outcome.turn_id,
                    chrono::DateTime::from_timestamp_millis(fin_now).unwrap_or_else(Utc::now).to_rfc3339(),
                    final_text
                );
                let mut digests = BTreeMap::new();
                let mut artifacts = Vec::new();
                let mut content_ref = String::new();
                if std::fs::write(&transcript_path, transcript_body.as_bytes()).is_ok() {
                    if let Ok(d) = sha256_real_file(&transcript_path) {
                        let pstr = transcript_path.to_string_lossy().to_string();
                        digests.insert(pstr.clone(), d);
                        artifacts.push(pstr.clone());
                        content_ref = pstr;
                    }
                }
                let ws_canon = Path::new(&ws_bg).canonicalize().ok();
                for rel in &scope_bg {
                    let candidate = Path::new(&ws_bg).join(rel);
                    let inside_ws = match (&ws_canon, candidate.canonicalize().ok()) {
                        (Some(root_c), Some(cand_c)) => cand_c.starts_with(root_c),
                        _ => !rel.contains(".."),
                    };
                    if inside_ws && candidate.is_file() {
                        if let Ok(d) = sha256_real_file(&candidate) {
                            let pstr = candidate.to_string_lossy().to_string();
                            digests.insert(pstr.clone(), d);
                            artifacts.push(pstr);
                        }
                    }
                }
                let ev_id = format!("EV-{}", &Uuid::new_v4().simple().to_string()[..8].to_uppercase());
                let fabricated_id_hash = sha256_bytes(rs_id_bg.as_bytes());
                let (grant_still_ok, sod_ok) = {
                    let mut g = inner.lock().unwrap();
                    let rs_status = g.snapshot.v31.recovery_sessions.iter()
                        .find(|r| r.recovery_session_id == rs_id_bg)
                        .map(|r| r.status.clone())
                        .unwrap_or_default();
                    let gr_ok = g.snapshot.v31.grants.iter_mut().any(|gr| {
                        gr.refresh_expiry(fin_now);
                        gr.grant_id == matched.grant_id && gr.status == GrantStatus::Active
                    });
                    let sod = if target_slot == SlotId::CarbonOrchestrator && req_op_bg != "write_source" {
                        let authors = g
                            .snapshot
                            .v31
                            .code_authors
                            .get(&wf_id_bg)
                            .cloned()
                            .unwrap_or_default();
                        verify_independent_verifier(target_slot.display_name(), &authors).is_ok()
                    } else {
                        true
                    };
                    (rs_status == "running" && gr_ok, sod)
                };
                if grant_still_ok && sod_ok && !digests.is_empty() && !digests.values().any(|d| d == &fabricated_id_hash) {
                    let plan_ver = { inner.lock().unwrap().snapshot.v31.current_plan_version(&wf_id_bg) };
                    let summary_short: String = final_text.chars().take(180).collect();
                    let ev = EvidenceLedgerRecord {
                        evidence_id: ev_id.clone(),
                        workflow_id: wf_id_bg.clone(),
                        stage_id: stage_id_bg.clone(),
                        step_id: step_id_bg.clone(),
                        attempt_no: 1,
                        operation_id: rs_id_bg.clone(),
                        agent: target_slot.display_name().to_string(),
                        plan_version: plan_ver,
                        kind: "orchestrator_recovery".into(),
                        title: summary_short.clone(),
                        source_digests: digests.clone(),
                        content_ref,
                        created_at_ms: fin_now,
                    };
                    let ev_valid = {
                        let g = inner.lock().unwrap();
                        evaluate_evidence_validity(
                            &ev,
                            &digests,
                            &g.snapshot.v31.explicitly_invalidated_evidence,
                        ) == EvidenceValidity::Valid
                    };
                    if ev_valid && store.v31_append_evidence(&ev).is_ok() {
                        let mut g = inner.lock().unwrap();
                        g.snapshot.v31.evidence_ledger.push(ev);
                        let mut updated_rs = None;
                        if let Some(rs) = g.snapshot.v31.recovery_sessions.iter_mut().find(|r| r.recovery_session_id == rs_id_bg) {
                            rs.status = "completed".into();
                            rs.finished_at_ms = Some(fin_now);
                            rs.returned_summary = summary_short;
                            rs.returned_evidence_id = ev_id.clone();
                            rs.progress_summary = format!("Đã trả bằng chứng thực tế ({} tệp SHA-256).", artifacts.len());
                            rs.artifact_paths = artifacts;
                            updated_rs = Some(rs.clone());
                        }
                        if let Some(rs_save) = updated_rs {
                            let _ = store.v31_upsert_recovery_session(&rs_save);
                        }
                        let _ = g.snapshot.v31.locks.release(&ws_bg, &rs_id_bg);
                        g.snapshot.v31.pending_requests.retain(|p| !(p.workflow_id == wf_id_bg && p.step_id == step_id_bg));
                        g.snapshot.v31.business_status.insert(wf_id_bg.clone(), BusinessStatus::Running);
                        g.push_event(
                            "V31-ORCH-DONE",
                            target_slot.display_name(),
                            format!("Phiên phục hồi {} hoàn tất với bằng chứng thực tế {} — tiếp tục {}.", rs_id_bg, ev_id, step_id_bg),
                            "Completed",
                        );
                    }
                } else {
                    let mut g = inner.lock().unwrap();
                    let mut updated_rs = None;
                    if let Some(rs) = g.snapshot.v31.recovery_sessions.iter_mut().find(|r| r.recovery_session_id == rs_id_bg) {
                        if rs.status == "running" {
                            rs.status = if !grant_still_ok { "revoked".into() } else { "failed".into() };
                            rs.finished_at_ms = Some(fin_now);
                            rs.returned_summary = if !grant_still_ok {
                                "Quyền đã hết hạn hoặc bị thu hồi trong lúc Orchestrator đang chạy.".into()
                            } else if !sod_ok {
                                "Vi phạm phân tách vai trò (SoD): agent kiểm chứng đã từng ghi mã nguồn của quy trình này.".into()
                            } else {
                                "Không tạo được bằng chứng SHA-256 hợp lệ từ hiện vật thực tế trên đĩa.".into()
                            };
                            updated_rs = Some(rs.clone());
                        }
                    }
                    if let Some(rs_save) = updated_rs {
                        let _ = store.v31_upsert_recovery_session(&rs_save);
                    }
                    let _ = g.snapshot.v31.locks.release(&ws_bg, &rs_id_bg);
                    g.snapshot.v31.business_status.insert(wf_id_bg.clone(), BusinessStatus::WaitingAction);
                }
            } else {
                let mut g = inner.lock().unwrap();
                let mut updated_rs = None;
                if let Some(rs) = g.snapshot.v31.recovery_sessions.iter_mut().find(|r| r.recovery_session_id == rs_id_bg) {
                    if rs.status == "running" {
                        rs.status = if outcome.uncertain_dispatch || outcome.end_kind == TurnEndKind::Interrupted {
                            "interrupted".into()
                        } else {
                            "failed".into()
                        };
                        rs.finished_at_ms = Some(fin_now);
                        rs.returned_summary = outcome
                            .error_detail
                            .unwrap_or_else(|| format!("Orchestrator kết thúc không thành công ({:?}).", outcome.end_kind));
                        rs.progress_summary = rs.returned_summary.clone();
                        updated_rs = Some(rs.clone());
                    }
                }
                if let Some(rs_save) = updated_rs {
                    let _ = store.v31_upsert_recovery_session(&rs_save);
                }
                if outcome.uncertain_dispatch {
                    g.snapshot.v31.locks.mark_interrupted(&ws_bg);
                } else {
                    let _ = g.snapshot.v31.locks.release(&ws_bg, &rs_id_bg);
                }
                g.snapshot.v31.business_status.insert(wf_id_bg.clone(), BusinessStatus::WaitingAction);
                g.push_event(
                    "V31-ORCH-FAIL",
                    target_slot.display_name(),
                    format!("Phiên phục hồi {} thất bại/ngắt quãng — giữ trạng thái chờ xử lý.", rs_id_bg),
                    "Blocked",
                );
            }
            {
                let mut g = inner.lock().unwrap();
                g.cancels.remove(&target_slot);
            }
            let snap_final = inner.lock().unwrap().snapshot.clone();
            (on_update)(snap_final);
        });

        Ok(rec)
    }

    /// Completes an Orchestrator recovery session ONLY with real artifact SHA-256 digests,
    /// enforcing anti-fabrication (`FABRICATED_EVIDENCE_REJECTED`), SoD, and active TTL grant.
    /// Test-only helper (production recovery auto-finalizes strictly from live Orchestrator turn end).
    #[cfg(test)]
    pub fn v31_complete_orchestrator_recovery(
        &self,
        recovery_session_id: &str,
        summary: &str,
        source_digests: BTreeMap<String, String>,
        verifier_agent: &str,
    ) -> Result<EvidenceLedgerRecord, String> {
        if source_digests.is_empty() {
            return Err("MISSING_SOURCE_DIGESTS: Bằng chứng phục hồi bắt buộc có SHA-256 nguồn từ hiện vật thực tế.".into());
        }
        let fabricated_hash = sha256_bytes(recovery_session_id.as_bytes());
        if source_digests.values().any(|d| d.eq_ignore_ascii_case(&fabricated_hash)) {
            return Err("FABRICATED_EVIDENCE_REJECTED: Không được phép tạo bằng chứng bằng cách băm recovery_session_id.".into());
        }
        let now_ms = Utc::now().timestamp_millis();
        let ev_id = format!("EV-{}", &Uuid::new_v4().simple().to_string()[..8].to_uppercase());
        let (ev, ws_to_release, wf_id) = {
            let mut g = self.inner.lock().unwrap();
            let rs_idx = g
                .snapshot
                .v31
                .recovery_sessions
                .iter()
                .position(|r| r.recovery_session_id == recovery_session_id)
                .ok_or_else(|| format!("Không tìm thấy phiên phục hồi '{}'.", recovery_session_id))?;
            let rs = g.snapshot.v31.recovery_sessions[rs_idx].clone();
            if rs.status == "revoked" {
                return Err("GRANT_REVOKED: Phiên phục hồi đã bị thu hồi quyền — không thể hoàn tất.".into());
            }
            if rs.status != "running" {
                return Err(format!("INVALID_RECOVERY_STATE: Phiên đang ở trạng thái '{}'.", rs.status));
            }
            let grant_ok = g.snapshot.v31.grants.iter_mut().any(|gr| {
                gr.refresh_expiry(now_ms);
                gr.grant_id == rs.grant_id && gr.status == GrantStatus::Active
            });
            if !grant_ok {
                return Err("GRANT_EXPIRED_OR_REVOKED: Quyền đã hết hạn hoặc bị thu hồi giữa chừng.".into());
            }
            if !verifier_agent.trim().is_empty() {
                let authors = g
                    .snapshot
                    .v31
                    .code_authors
                    .get(&rs.workflow_id)
                    .cloned()
                    .unwrap_or_default();
                verify_independent_verifier(verifier_agent, &authors).map_err(|e| e.to_string())?;
            }
            let plan_ver = g.snapshot.v31.current_plan_version(&rs.workflow_id);
            let ws_root = g
                .orchestration
                .task(&rs.workflow_id)
                .map(|t| t.workspace_path.clone())
                .or_else(|| {
                    g.snapshot
                        .registered_projects
                        .iter()
                        .find(|p| p.is_selected)
                        .map(|p| p.workspace_path.clone())
                })
                .unwrap_or_default();
            let first_real_path = source_digests
                .keys()
                .next()
                .cloned()
                .unwrap_or_default();
            if first_real_path.is_empty() || first_real_path.starts_with("recovery://") {
                return Err("INVALID_ARTIFACT_PATH: Bằng chứng phải tham chiếu tệp hiện vật thực tế trên đĩa.".into());
            }
            let ev = EvidenceLedgerRecord {
                evidence_id: ev_id.clone(),
                workflow_id: rs.workflow_id.clone(),
                stage_id: rs.stage_id.clone(),
                step_id: rs.step_id.clone(),
                attempt_no: 1,
                operation_id: recovery_session_id.to_string(),
                agent: rs.orchestrator_agent.clone(),
                plan_version: plan_ver,
                kind: "orchestrator_recovery".into(),
                title: summary.trim().to_string(),
                source_digests: source_digests.clone(),
                content_ref: first_real_path,
                created_at_ms: now_ms,
            };
            (ev, ws_root, rs.workflow_id)
        };

        self.store.v31_append_evidence(&ev)?;

        {
            let mut g = self.inner.lock().unwrap();
            let val = evaluate_evidence_validity(
                &ev,
                &source_digests,
                &g.snapshot.v31.explicitly_invalidated_evidence,
            );
            if val != EvidenceValidity::Valid {
                return Err("EVIDENCE_INVALID: Bằng chứng không khớp SHA-256.".into());
            }
            g.snapshot.v31.evidence_ledger.push(ev.clone());
            if let Some(rs) = g
                .snapshot
                .v31
                .recovery_sessions
                .iter_mut()
                .find(|r| r.recovery_session_id == recovery_session_id)
            {
                rs.status = "completed".into();
                rs.finished_at_ms = Some(now_ms);
                rs.returned_summary = summary.trim().to_string();
                rs.returned_evidence_id = ev_id.clone();
                rs.artifact_paths = source_digests.keys().cloned().collect();
            }
            let _ = g.snapshot
                .v31
                .locks
                .release(&ws_to_release, recovery_session_id);
            g.snapshot
                .v31
                .pending_requests
                .retain(|p| !(p.workflow_id == wf_id && p.step_id == ev.step_id));
            g.snapshot
                .v31
                .business_status
                .insert(wf_id.clone(), BusinessStatus::Running);
            g.push_event(
                "V31-ORCH-DONE",
                &ev.agent,
                format!(
                    "Phục hồi {} hoàn tất, đã trả bằng chứng {} và sẵn sàng tiếp tục tại điểm dừng {}.",
                    recovery_session_id, ev_id, ev.step_id
                ),
                "Completed",
            );
        }
        self.emit();
        Ok(ev)
    }

    pub fn v31_mark_recovery_interrupted(&self, workspace_root: &str, recovery_session_id: &str) {
        let mut updated_rs = None;
        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot.v31.locks.mark_interrupted(workspace_root);
            if let Some(rs) = g
                .snapshot
                .v31
                .recovery_sessions
                .iter_mut()
                .find(|r| r.recovery_session_id == recovery_session_id && r.status == "running")
            {
                rs.status = "interrupted".into();
                updated_rs = Some(rs.clone());
            }
            g.push_event(
                "V31-ORCH-INT",
                "Runtime",
                format!("Phiên phục hồi {} mất kết nối — giữ khóa Interrupted để đối soát.", recovery_session_id),
                "Interrupted",
            );
        }
        if let Some(rs) = updated_rs {
            let _ = self.store.v31_upsert_recovery_session(&rs);
        }
        self.emit();
    }

    pub fn v31_reconcile_interrupted_lock(
        &self,
        workspace_root: &str,
        confirmed_stopped: bool,
    ) -> Result<(), String> {
        if !confirmed_stopped {
            return Err("STOP_NOT_CONFIRMED: Phải xác nhận phiên cũ đã dừng hẳn trước khi nhả khóa treo.".into());
        }
        let reconciled_sessions: Vec<V31RecoverySession> = {
            let mut g = self.inner.lock().unwrap();
            let has_lock = g.snapshot.v31.locks.locks.contains_key(workspace_root);
            if has_lock {
                g.snapshot
                    .v31
                    .locks
                    .reconcile_interrupted(workspace_root, confirmed_stopped)
                    .map_err(|e| format!("{}: Phải xác nhận phiên cũ đã dừng hẳn trước khi nhả khóa treo.", e))?;
            }
            // P0-4: Also reconcile matching interrupted recovery_sessions in RAM + SQLite so Flowcard & Auto Mode exit `Disconnected`!
            let now_ms = Utc::now().timestamp_millis();
            let mut updated_recs = Vec::new();
            let norm_ws = workspace_root.trim().replace('\\', "/").to_ascii_lowercase();
            let mut affected_wfs: BTreeSet<String> = BTreeSet::new();
            let ws_by_wf: std::collections::HashMap<String, String> = g
                .orchestration
                .tasks
                .iter()
                .map(|t| {
                    (
                        t.task_id.clone(),
                        t.workspace_path.trim().replace('\\', "/").to_ascii_lowercase(),
                    )
                })
                .collect();
            for rs in &mut g.snapshot.v31.recovery_sessions {
                if rs.status == "interrupted" {
                    let rs_ws = ws_by_wf.get(&rs.workflow_id).map(String::as_str).unwrap_or("");
                    if norm_ws.is_empty() || rs_ws.is_empty() || rs_ws == norm_ws {
                        rs.status = "reconciled".into();
                        rs.finished_at_ms = Some(now_ms);
                        rs.progress_summary =
                            "Đã đối soát phiên bị gián đoạn và giải phóng khóa ghi an toàn.".into();
                        affected_wfs.insert(rs.workflow_id.clone());
                        updated_recs.push(rs.clone());
                    }
                }
            }
            if !has_lock && updated_recs.is_empty() {
                // Still delegate to locks to preserve LOCK_NOT_FOUND semantics if neither lock nor interrupted session exists
                let _ = g
                    .snapshot
                    .v31
                    .locks
                    .reconcile_interrupted(workspace_root, confirmed_stopped);
            }
            for wf in affected_wfs {
                if g.snapshot.v31.business_status.get(&wf).copied()
                    == Some(BusinessStatus::WaitingAction)
                {
                    g.snapshot
                        .v31
                        .business_status
                        .insert(wf, BusinessStatus::Running);
                }
            }
            g.push_event(
                "V31-LOCK-REC",
                "User",
                format!(
                    "Đã đối soát {} phiên gián đoạn và nhả khóa workspace '{}'.",
                    updated_recs.len(),
                    workspace_root
                ),
                "Clear",
            );
            updated_recs
        };
        for rs in &reconciled_sessions {
            let _ = self.store.v31_upsert_recovery_session(rs);
        }
        self.emit();
        Ok(())
    }

    /// Evaluates Auto Mode progress/stop decision using `AttemptMetrics` & `MAX_NO_PROGRESS_ATTEMPTS = 3`.
    pub fn v31_evaluate_auto_mode(
        &self,
        workflow_id: &str,
        metrics: Option<AttemptMetrics>,
        pc_online: bool,
        recovery_connected: bool,
        step_status: &str,
    ) -> AutoModeOutcome {
        let mut g = self.inner.lock().unwrap();
        v31_evaluate_auto_mode_locked(
            &mut g,
            workflow_id,
            metrics,
            pc_online,
            recovery_connected,
            step_status,
        )
    }

    /// Context-aware strictly read-only Flowcard Q&A ("Hỏi Codex tại Flowcard" — Section 9).
    /// Automatically attaches `(workflow, stage, step, plan_version, turns, evidence, defects,
    /// proposal, pending permissions, quality reports)`.
    /// Strictly refuses mutation commands and guides the user to the proper Bridge control.
    pub fn v31_ask_codex_flowcard(
        &self,
        workflow_id: &str,
        step_id: &str,
        question: &str,
    ) -> Result<V31FlowcardReadOnlyAnswer, String> {
        let q = question.trim();
        if q.is_empty() {
            return Err("Vui lòng nhập câu hỏi về bước hiện tại.".into());
        }
        let q_low = q.to_lowercase();
        // Strict read-only guard: never edit code, rerun, grant permissions, change plan, or transition state!
        let asks_mutation = q_low.contains("sửa code")
            || q_low.contains("sửa file")
            || q_low.contains("chỉnh sửa mã")
            || q_low.contains("chạy lại")
            || q_low.contains("chạy bước")
            || q_low.contains("cấp quyền")
            || q_low.contains("duyệt quyền")
            || q_low.contains("đổi kế hoạch")
            || q_low.contains("sửa kế hoạch")
            || q_low.contains("chuyển trạng thái")
            || q_low.contains("commit ngay")
            || q_low.contains("hủy quy trình");
        if asks_mutation {
            let guidance = if q_low.contains("cấp quyền") || q_low.contains("duyệt quyền") {
                "Vùng Hỏi Codex tại Flowcard chỉ dùng để giải đáp, không thể tự cấp quyền. Vui lòng dùng nút 'Xem và phê duyệt quyền' hoặc 'Duyệt danh sách tệp' ngay trên Flowcard này."
            } else if q_low.contains("kế hoạch") {
                "Vùng Hỏi Codex tại Flowcard không thể sửa kế hoạch. Hãy mở Kênh chung — Codex và chọn chế độ 'Điều chỉnh kế hoạch'."
            } else if q_low.contains("commit") {
                "Vùng Hỏi Codex tại Flowcard không thể thực hiện commit. Hãy dùng thanh Bảo toàn mã (Codex Luna — Low) ở đầu Quy trình sau khi nghiệm thu."
            } else {
                "Vùng Hỏi Codex tại Flowcard chỉ dùng để hỏi đáp theo ngữ cảnh — không sửa mã, không chạy lại quy trình và không chuyển trạng thái. Hãy dùng đúng nút hành động chính trên Flowcard."
            };
            let ans = V31FlowcardReadOnlyAnswer {
                workflow_id: workflow_id.to_string(),
                step_id: step_id.to_string(),
                kind: "ask_codex".into(),
                verdict: "read_only_refused_mutation".into(),
                text: guidance.to_string(),
                created_at_ms: Utc::now().timestamp_millis(),
            };
            let mut g = self.inner.lock().unwrap();
            g.snapshot.v31.last_flowcard_answer = Some(ans.clone());
            drop(g);
            self.emit();
            return Ok(ans);
        }

        let defects = self.store.v31_list_open_defects(workflow_id, step_id)?;
        let evs = self.store.v31_list_evidence_for_step(workflow_id, step_id)?;
        let plan_versions = self.store.v31_list_plan_versions(workflow_id).unwrap_or_default();
        let commits = self.store.v31_list_commit_hashes_for_workflow(workflow_id).unwrap_or_default();
        let (task_title, task_obj, op_count, latest_op_summary, proposal_opt, perm_opt, qrep_opt, proj) = {
            let g = self.inner.lock().unwrap();
            let t = g.orchestration.task(workflow_id);
            let title = t.map(|x| x.title.clone()).unwrap_or_else(|| workflow_id.to_string());
            let obj = t.map(|x| x.objective.clone()).unwrap_or_default();
            let ops_cnt = g
                .orchestration
                .operations
                .iter()
                .filter(|o| o.task_id == workflow_id)
                .count();
            let latest_op = g
                .orchestration
                .operations
                .iter()
                .filter(|o| o.task_id == workflow_id)
                .last()
                .map(|o| format!("{} ({})", o.kind.short_label(), o.state.label()))
                .unwrap_or_else(|| "Chưa có lượt thực thi".into());
            let prop = g
                .snapshot
                .v31
                .codex_proposals
                .iter()
                .find(|p| p.workflow_id == workflow_id && (step_id.is_empty() || p.step_id == step_id))
                .cloned();
            let perm = g
                .snapshot
                .v31
                .permission_requests
                .iter()
                .find(|p| {
                    p.workflow_id == workflow_id
                        && (p.status == "pending" || p.status == "needs_info")
                        && (step_id.is_empty() || p.step_id == step_id)
                })
                .cloned();
            let qrep = g
                .snapshot
                .v31
                .quality_reports
                .iter()
                .find(|r| r.workflow_id == workflow_id && (step_id.is_empty() || r.step_id == step_id))
                .cloned();
            let proj = project_flowcard_view(&g.snapshot, workflow_id, step_id);
            (title, obj, ops_cnt, latest_op, prop, perm, qrep, proj)
        };
        let pv_num = plan_versions.last().map(|p| p.version).unwrap_or(1);

        let text = if q_low.contains("tại sao") && (q_low.contains("quyền") || q_low.contains("tệp") || q_low.contains("file")) {
            if let Some(p) = perm_opt {
                let files_detail = if p.file_reasons.is_empty() {
                    p.file_scope.join(", ")
                } else {
                    p.file_reasons
                        .iter()
                        .map(|(f, r)| format!("• {}: {}", f, r))
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                format!(
                    "Lý do cần cấp quyền (bước {} · kế hoạch v{}):\n- Agent yêu cầu: {}\n- Lý do: {}\n- Phạm vi tệp:\n{}\n- Giới hạn an toàn: {}\n- Nếu từ chối: {}",
                    step_id, pv_num, p.orchestrator_agent, p.reason, files_detail, p.scope_limits, p.impact_if_denied
                )
            } else {
                format!(
                    "Bước {} (kế hoạch v{}) hiện không có yêu cầu cấp quyền tệp nào đang chờ duyệt.",
                    step_id, pv_num
                )
            }
        } else if q_low.contains("tại sao") || q_low.contains("lỗi") || q_low.contains("chặn") || q_low.contains("thất bại") {
            let mut parts = vec![format!(
                "Trạng thái hiện tại của '{}' (bước {}, kế hoạch v{}): {}.",
                task_title, step_id, pv_num, proj.state_label
            )];
            if let Some(prop) = proposal_opt {
                parts.push(format!(
                    "Phân loại nguyên nhân: {} ({}).",
                    prop.category.label_vi(),
                    prop.root_cause_or_hypothesis
                ));
                parts.push(format!("Đề xuất điều phối: {}", prop.recommended_option));
            }
            if !defects.is_empty() {
                parts.push(format!(
                    "Lỗi đã ghi nhận ({}): {}",
                    defects.len(),
                    defects
                        .iter()
                        .map(|d| format!("{} tại {}", d.message, d.path))
                        .collect::<Vec<_>>()
                        .join("; ")
                ));
            } else if !proj.problem_summary.is_empty() {
                parts.push(proj.problem_summary);
            }
            parts.join("\n")
        } else if q_low.contains("đạt được") || q_low.contains("xong gì") {
            format!(
                "Bước {} thuộc '{}' (kế hoạch v{}):\n- Đã đạt: {}\n- Số lượt thực thi: {} (gần nhất: {})\n- Bằng chứng lưu trong sổ cái: {} mục\n- Lịch sử commit đã xác minh: {} lượt.",
                step_id,
                task_title,
                pv_num,
                proj.achieved_summary,
                op_count,
                latest_op_summary,
                evs.len(),
                commits.len()
            )
        } else if q_low.contains("sẽ có gì") || q_low.contains("kết quả") || q_low.contains("hoàn thành") {
            let expected = proposal_opt
                .map(|p| p.expected_outcome)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    if !task_obj.is_empty() {
                        task_obj
                    } else {
                        "Hoàn tất mục tiêu bước, có đủ bằng chứng kiểm chứng độc lập để bạn nghiệm thu.".into()
                    }
                });
            format!(
                "Khi hoàn thành bước {} (kế hoạch v{}), bạn sẽ nhận được:\n{}\nViệc cần làm tiếp theo: {}",
                step_id, pv_num, expected, proj.next_user_action
            )
        } else if q_low.contains("nghiêm trọng") || q_low.contains("ảnh hưởng") || q_low.contains("rủi ro") {
            let mut lines = vec![format!("Đánh giá mức độ ảnh hưởng tại bước {}:", step_id)];
            lines.push(format!("- Ảnh hưởng hiện tại: {}", proj.impact_summary));
            if let Some(qr) = qrep_opt {
                lines.push(format!(
                    "- Báo cáo chất lượng gần nhất: {} ({} phát hiện).",
                    qr.verdict.label_vi(),
                    qr.findings.len()
                ));
            }
            if let Some(prop) = proposal_opt {
                lines.push(format!("- Tác động dự kiến: {}", prop.impact));
            }
            lines.join("\n")
        } else {
            format!(
                "Tóm tắt ngữ cảnh bước {} · '{}' (kế hoạch v{}):\n- Trạng thái: {}\n- Đang làm: {}\n- Đã đạt: {}\n- Còn thiếu: {}\n- Gợi ý bước tiếp theo: {}",
                step_id,
                task_title,
                pv_num,
                proj.state_label,
                proj.doing_summary,
                proj.achieved_summary,
                proj.missing_summary,
                proj.next_user_action
            )
        };

        let ans = V31FlowcardReadOnlyAnswer {
            workflow_id: workflow_id.to_string(),
            step_id: step_id.to_string(),
            kind: "ask_codex".into(),
            verdict: "read_only".into(),
            text,
            created_at_ms: Utc::now().timestamp_millis(),
        };
        let mut g = self.inner.lock().unwrap();
        g.snapshot.v31.last_flowcard_answer = Some(ans.clone());
        drop(g);
        self.emit();
        Ok(ans)
    }

    /// Proactive Codex diagnosis & structured proposal (Section 6).
    /// Classifies root cause across 12+ concrete categories before routing — never fabricates a
    /// root cause and replaces the legacy counter-reset Reassessment button.
    #[allow(clippy::too_many_arguments)]
    pub fn v31_diagnose_and_propose(
        &self,
        workflow_id: &str,
        stage_id: &str,
        step_id: &str,
        report_context: &str,
        category_override: Option<BlockerCategory>,
        proposed_files: Vec<String>,
        product_options: Vec<ProductDecisionOption>,
    ) -> Result<CodexProposalRecord, String> {
        let now_ms = Utc::now().timestamp_millis();
        let (
            disconnected,
            has_conflict,
            has_scope_req,
            has_pending_perm,
            has_sec_defect,
            has_missing_ev,
            task_targets,
            combined_text,
        ) = {
            let g = self.inner.lock().unwrap();
            let disc = g
                .snapshot
                .v31
                .recovery_sessions
                .iter()
                .any(|r| r.workflow_id == workflow_id && r.status == "interrupted");
            let conflict = g
                .snapshot
                .v31
                .locks
                .locks
                .values()
                .any(|l| l.workflow_id != workflow_id);
            let targets = g
                .orchestration
                .task(workflow_id)
                .map(|t| t.target_paths.clone())
                .unwrap_or_default();
            let has_out_of_scope_files = proposed_files.iter().any(|pf| {
                let norm = pf.trim().replace('\\', "/");
                !norm.is_empty()
                    && !targets
                        .iter()
                        .any(|t| t.trim().replace('\\', "/").eq_ignore_ascii_case(&norm))
            });
            let scope_req = has_out_of_scope_files
                || g.snapshot.v31.permission_requests.iter().any(|p| {
                    p.workflow_id == workflow_id
                        && p.status == "pending"
                        && (p.required_op == "scope_expansion" || p.required_op == "write_source")
                });
            let pend_perm = g
                .snapshot
                .v31
                .permission_requests
                .iter()
                .any(|p| p.workflow_id == workflow_id && p.status == "pending");
            let sec_def = g.snapshot.v31.open_defects.iter().any(|d| {
                d.workflow_id == workflow_id
                    && (d.defect.defect_code.to_ascii_lowercase().contains("sec")
                        || d.defect.message.to_lowercase().contains("bảo mật"))
            });
            let miss_ev = !g
                .snapshot
                .v31
                .evidence_ledger
                .iter()
                .any(|e| e.workflow_id == workflow_id && (step_id.is_empty() || e.step_id == step_id));
            let blocker_text = g
                .orchestration
                .task(workflow_id)
                .map(|t| t.blocker_reason.clone())
                .unwrap_or_default();
            let full_txt = if report_context.trim().is_empty() {
                blocker_text
            } else {
                format!("{} {}", blocker_text, report_context.trim())
            };
            (disc, conflict, scope_req, pend_perm, sec_def, miss_ev, targets, full_txt)
        };

        let (category, is_hypothesis) = if let Some(cat) = category_override {
            (cat, cat == BlockerCategory::Unknown)
        } else {
            classify_blocker_from_signals(
                &combined_text,
                disconnected,
                has_conflict,
                has_scope_req,
                has_pending_perm,
                has_sec_defect,
                has_missing_ev && combined_text.trim().is_empty(),
                !product_options.is_empty(),
            )
        };

        let (
            root_cause,
            recommended_option,
            rationale,
            recommended_agent,
            required_permissions,
            impact,
            expected_outcome,
            resume_condition,
            status,
        ) = match category {
            BlockerCategory::ToolGapGui => (
                "Agent thông thường không có quyền điều khiển giao diện máy thật để xác minh thực tế.".to_string(),
                "Giao Carbon Orchestrator kiểm chứng trực tiếp trên máy thật với quyền tạm thời có thời hạn.".to_string(),
                "Vấn đề là giới hạn công cụ kiểm chứng, không phải lỗi mã nguồn — không nên lặp vòng sửa code vô ích.".to_string(),
                "Carbon Orchestrator".to_string(),
                vec!["Quyền thao tác giao diện (GUI) có thời hạn".to_string()],
                "Tạm mở phiên kiểm chứng đọc/thao tác giao diện trên máy cục bộ, không sửa mã sản phẩm.".to_string(),
                "Thu được ảnh chụp, log hoặc tệp đầu ra thực tế tự động gắn vào đúng bước này.".to_string(),
                "Người dùng phê duyệt quyền GUI tại Flowcard và Carbon Orchestrator trả bằng chứng hợp lệ.".to_string(),
                "pending".to_string(),
            ),
            BlockerCategory::ProductPolicy => (
                if !combined_text.trim().is_empty() {
                    combined_text.trim().to_string()
                } else {
                    "Phát hiện điểm xung đột về quy tắc sản phẩm cần người dùng chốt phương án.".to_string()
                },
                "Dừng tại điểm chờ và để người dùng chọn phương án sản phẩm phù hợp trước khi sửa mã.".to_string(),
                "Thay đổi hành vi sản phẩm thuộc thẩm quyền người dùng, tách biệt với quyền thực thi kỹ thuật.".to_string(),
                "Codex (chờ quyết định người dùng)".to_string(),
                vec![],
                "Quyết định sẽ định hướng chính xác tệp và hành vi cần triển khai ở bước tiếp theo.".to_string(),
                "Sau khi chọn phương án, quy trình tạo đúng đề xuất phạm vi hoặc bước sửa tương ứng.".to_string(),
                "Người dùng chọn một phương án sản phẩm ngay trên Flowcard.".to_string(),
                "pending".to_string(),
            ),
            BlockerCategory::OutOfScope => (
                format!(
                    "Cần sửa tệp nằm ngoài phạm vi hiện tại ({}).",
                    if proposed_files.is_empty() {
                        "cần xác nhận danh sách tệp đề xuất".to_string()
                    } else {
                        proposed_files.join(", ")
                    }
                ),
                "Duyệt mở rộng phạm vi đúng các tệp được đề xuất (toàn bộ hoặc một phần) ngay tại Flowcard.".to_string(),
                "Mở rộng phạm vi theo từng tệp có lý do giúp bảo vệ phần mã ngoài nhiệm vụ.".to_string(),
                "Neon Orchestrator".to_string(),
                vec!["Quyền mở rộng phạm vi tệp có kiểm soát".to_string()],
                "Chỉ cho phép sửa các tệp bạn tích chọn; mọi tệp khác vẫn được giữ nguyên.".to_string(),
                "Agent hoàn tất sửa lỗi trong phạm vi mới và chuyển sang Carbon kiểm chứng lại.".to_string(),
                "Người dùng duyệt danh sách tệp tại Flowcard.".to_string(),
                "pending".to_string(),
            ),
            BlockerCategory::SecurityBug => (
                if !combined_text.trim().is_empty() {
                    combined_text.trim().to_string()
                } else {
                    "Phát hiện rủi ro bảo mật cần khắc phục trước khi nghiệm thu hoặc commit.".to_string()
                },
                "Lập đề xuất sửa lỗi bảo mật có phạm vi hẹp, sau đó kiểm chứng lại độc lập.".to_string(),
                "Lỗi bảo mật không được phép bỏ qua và cần người dùng duyệt phạm vi khắc phục.".to_string(),
                "Neon Orchestrator".to_string(),
                vec!["Quyền sửa tệp bảo mật bị ảnh hưởng".to_string()],
                "Ngăn rò rỉ dữ liệu, vượt quyền hoặc lỗ hổng thực thi trên máy người dùng.".to_string(),
                "Báo cáo bảo mật chuyển sang trạng thái Đạt với bằng chứng SHA-256 mới.".to_string(),
                "Người dùng phê duyệt đề xuất khắc phục và phạm vi tệp tương ứng.".to_string(),
                "pending".to_string(),
            ),
            BlockerCategory::MissingEvidence => (
                "Bước chưa có đủ bằng chứng xác minh độc lập gắn với phiên bản mã hiện tại.".to_string(),
                "Bổ sung lượt kiểm chứng độc lập — không sửa mã nguồn khi chưa có lỗi xác nhận.".to_string(),
                "Tránh sửa code vô lý làm phát sinh lỗi hồi quy khi mới chỉ thiếu bằng chứng.".to_string(),
                "Carbon".to_string(),
                vec![],
                "Chỉ đọc mã sản phẩm và tạo báo cáo/hiện vật kiểm chứng.".to_string(),
                "Bằng chứng hợp lệ được lưu vào sổ cái để bước đủ điều kiện nghiệm thu.".to_string(),
                "Hoàn tất lượt kiểm chứng độc lập bổ sung.".to_string(),
                "pending".to_string(),
            ),
            BlockerCategory::MissingVerificationEnv => (
                if !combined_text.trim().is_empty() {
                    combined_text.trim().to_string()
                } else {
                    "Môi trường hiện tại thiếu công cụ hoặc thiết bị vật lý để hoàn tất kiểm chứng.".to_string()
                },
                "Ghi nhận rõ giới hạn môi trường, chạy tối đa các kiểm tra khả dụng và đánh dấu phần cần thiết bị thật.".to_string(),
                "Tuyệt đối không báo Đạt giả khi thiếu môi trường kiểm chứng thực tế.".to_string(),
                "Carbon Orchestrator".to_string(),
                vec![],
                "Người dùng biết chính xác phần nào đã kiểm chứng và phần nào còn chờ thiết bị/môi trường.".to_string(),
                "Báo cáo kiểm tra ghi rõ trạng thái 'Không thể kiểm tra trong môi trường hiện tại' cho phần vượt giới hạn.".to_string(),
                "Chuẩn bị môi trường/thiết bị phù hợp hoặc xác nhận tiếp tục phần độc lập.".to_string(),
                "pending".to_string(),
            ),
            BlockerCategory::ToolRuntimeError => (
                if !combined_text.trim().is_empty() {
                    combined_text.trim().to_string()
                } else {
                    "Gặp sự cố công cụ hoặc môi trường chạy làm gián đoạn quá trình thực thi.".to_string()
                },
                "Giao Neon Orchestrator chẩn đoán, thu log và phục hồi môi trường chạy.".to_string(),
                "Lỗi runtime không phải lỗi nghiệp vụ nên cần phục hồi môi trường thay vì sửa mã hàng loạt.".to_string(),
                "Neon Orchestrator".to_string(),
                vec!["Quyền chẩn đoán môi trường và thu log".to_string()],
                "Khởi động lại dịch vụ/môi trường trong phạm vi dự án hiện tại.".to_string(),
                "Môi trường ổn định trở lại để tiếp tục đúng điểm dừng.".to_string(),
                "Hoàn tất phục hồi runtime và xác nhận môi trường sẵn sàng.".to_string(),
                "pending".to_string(),
            ),
            BlockerCategory::TransientConnectionError => (
                if !combined_text.trim().is_empty() {
                    combined_text.trim().to_string()
                } else {
                    "Gặp lỗi kết nối hoặc dịch vụ tạm thời gián đoạn.".to_string()
                },
                "Cho phép thử lại có giới hạn (tối đa 3 lần) mà không sửa mã nguồn hay tính vào ngân sách lỗi code.".to_string(),
                "Lỗi mạng tạm thời không nên chuyển thành vòng lặp sửa mã nguồn.".to_string(),
                "Bridge Runtime".to_string(),
                vec![],
                "Thử lại đúng thao tác đang chờ khi kết nối ổn định trở lại.".to_string(),
                "Khôi phục kiểm chứng/thực thi đúng điểm dừng mà không mất phần đã xong.".to_string(),
                "Kết nối / dịch vụ phản hồi ổn định trở lại.".to_string(),
                "pending".to_string(),
            ),
            BlockerCategory::ExternalServiceIncompatible => {
                let diag = diagnose_blocker_structured(
                    &combined_text,
                    disconnected,
                    has_conflict,
                    has_scope_req,
                    has_pending_perm,
                    has_sec_defect,
                    has_missing_ev,
                    !product_options.is_empty(),
                );
                (
                    diag.cause_vi,
                    diag.recommendation_vi,
                    "Lặp lại lệnh khi dịch vụ ngoài đang từ chối thao tác sẽ không thể thành công — dừng vòng lặp ngay.".to_string(),
                    "Chờ cập nhật dịch vụ ngoài hoặc quyết định điều chỉnh kế hoạch".to_string(),
                    vec![diag.required_decision_or_perm_vi],
                    diag.impact_vi,
                    "Sau khi phản hồi dịch vụ thay đổi, kiểm tra lại điều kiện sẽ tiếp tục đúng phần chưa xong.".to_string(),
                    diag.resume_condition_vi,
                    "pending".to_string(),
                )
            }
            BlockerCategory::Disconnected => (
                "Phiên thực thi bị mất kết nối trong lúc đang hoạt động.".to_string(),
                "Đối soát trạng thái phiên cũ, xác nhận đã dừng hẳn rồi mới khôi phục tại điểm dừng.".to_string(),
                "Bảo vệ workspace khỏi ghi đè đồng thời khi tiến trình cũ chưa chắc đã dừng.".to_string(),
                "Bridge Runtime".to_string(),
                vec![],
                "Giữ khóa bảo vệ workspace cho đến khi đối soát an toàn xong.".to_string(),
                "Khôi phục đúng điểm dừng mà không mất lịch sử hoặc phải tạo lại quy trình.".to_string(),
                "Kết nối ổn định trở lại và xác nhận đối soát phiên.".to_string(),
                "pending".to_string(),
            ),
            BlockerCategory::WriteConflict => (
                "Workspace đang có công việc khác giữ quyền ghi độc quyền.".to_string(),
                "Chờ công việc đang giữ khóa hoàn tất rồi mới tiếp tục bước ghi này; các bước chỉ đọc khác vẫn chạy bình thường.".to_string(),
                "Quy tắc Single-Writer ngăn xung đột tệp giữa nhiều workflow.".to_string(),
                "Bridge Runtime".to_string(),
                vec![],
                "Bảo toàn mã nguồn đang được sửa ở workflow khác.".to_string(),
                "Tự động mở khóa an toàn ngay khi phiên kia hoàn tất.".to_string(),
                "Khóa ghi workspace được giải phóng hợp lệ.".to_string(),
                "pending".to_string(),
            ),
            BlockerCategory::WaitingPermission => (
                if !combined_text.trim().is_empty() {
                    combined_text.trim().to_string()
                } else {
                    "Bước đang chờ bạn phê duyệt quyền thực thi trước khi tiếp tục.".to_string()
                },
                "Xem chi tiết yêu cầu quyền ngay trên Flowcard và chọn Duyệt hoặc Từ chối.".to_string(),
                "Mọi quyền nhạy cảm đều cần xác nhận rõ ràng của người dùng.".to_string(),
                "Agent theo yêu cầu quyền".to_string(),
                vec!["Phê duyệt yêu cầu quyền đang mở tại Flowcard".to_string()],
                "Cấp quyền có thời hạn trong phạm vi đã nêu; từ chối sẽ giữ quy trình dừng an toàn.".to_string(),
                "Quy trình tiếp tục ngay đúng bước đang chờ sau khi bạn duyệt.".to_string(),
                "Người dùng quyết định yêu cầu quyền tại Flowcard.".to_string(),
                "pending".to_string(),
            ),
            BlockerCategory::CodeError => (
                if !combined_text.trim().is_empty() {
                    combined_text.trim().to_string()
                } else {
                    "Phát hiện lỗi mã nguồn hoặc logic trong phạm vi tệp hiện tại.".to_string()
                },
                "Giao Neon sửa lỗi trong đúng phạm vi tệp đã cấp, sau đó Carbon kiểm chứng lại.".to_string(),
                "Lỗi nằm gọn trong phạm vi tệp được phép nên có thể khắc phục trực tiếp.".to_string(),
                "Neon".to_string(),
                vec![],
                "Chỉ chỉnh sửa các tệp đã cấp quyền của bước này.".to_string(),
                "Các bài kiểm thử đạt và bằng chứng mới được ghi nhận.".to_string(),
                "Hoàn tất sửa lỗi và vượt qua kiểm chứng độc lập.".to_string(),
                "pending".to_string(),
            ),
            BlockerCategory::NoSubstantiveProgress => (
                "Đã thử 3 lượt liên tiếp nhưng kết quả kiểm thử và mã lỗi không có tiến triển thực chất.".to_string(),
                "Dừng vòng sửa lặp, chuyển sang khảo sát nguyên nhân gốc hoặc điều chỉnh phương án thay thế.".to_string(),
                "Tránh tốn thời gian và token chạy lặp cùng một cách sửa không hiệu quả.".to_string(),
                "Codex (Khảo sát nguyên nhân gốc)".to_string(),
                vec![],
                "Tạm dừng tự động chạy lại cho đến khi chốt hướng đi mới.".to_string(),
                "Xác định đúng điểm vướng thực sự thay vì sửa mò.".to_string(),
                "Người dùng xem đề xuất thay thế hoặc điều chỉnh kế hoạch.".to_string(),
                "pending".to_string(),
            ),
            BlockerCategory::Unknown | BlockerCategory::None | BlockerCategory::Cancelled => (
                "Chưa đủ bằng chứng để khẳng định nguyên nhân gốc — không suy đoán tùy tiện.".to_string(),
                "Thực hiện lượt khảo sát chỉ đọc (thu log và đối chiếu trạng thái) để làm rõ nguyên nhân trước khi hành động.".to_string(),
                "Tránh sửa nhầm khi chưa xác minh nguyên nhân thực sự.".to_string(),
                "Codex (Khảo sát chỉ đọc)".to_string(),
                vec![],
                "Không thay đổi tệp sản phẩm trong lúc khảo sát.".to_string(),
                "Làm rõ nguyên nhân cụ thể và đưa ra đề xuất có bằng chứng.".to_string(),
                "Hoàn tất khảo sát chỉ đọc và phân loại được điểm chặn.".to_string(),
                "needs_survey".to_string(),
            ),
        };

        let effective_proposed_files = if !proposed_files.is_empty() {
            proposed_files
        } else if category == BlockerCategory::OutOfScope {
            task_targets
        } else {
            Vec::new()
        };

        let reuse_prop_id = {
            let g = self.inner.lock().unwrap();
            g.snapshot
                .v31
                .codex_proposals
                .iter()
                .find(|p| {
                    p.workflow_id == workflow_id
                        && p.category == category
                        && (p.status == "pending" || p.status == "needs_survey")
                })
                .map(|p| p.proposal_id.clone())
        };
        let prop = CodexProposalRecord {
            proposal_id: reuse_prop_id.unwrap_or_else(|| {
                format!("PROP-{}", &Uuid::new_v4().simple().to_string()[..8].to_uppercase())
            }),
            workflow_id: workflow_id.to_string(),
            stage_id: stage_id.to_string(),
            step_id: step_id.to_string(),
            category,
            is_hypothesis,
            root_cause_or_hypothesis: root_cause,
            recommended_option,
            rationale,
            recommended_agent,
            required_permissions,
            proposed_files: effective_proposed_files,
            impact,
            expected_outcome,
            resume_condition,
            product_options,
            selected_option_id: String::new(),
            status,
            created_at_ms: now_ms,
            updated_at_ms: now_ms,
        };
        self.store.v31_upsert_codex_proposal(&prop)?;
        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot.v31.codex_proposals.retain(|p| {
                !(p.proposal_id == prop.proposal_id
                    || (p.workflow_id == workflow_id
                        && p.step_id == step_id
                        && (p.status == "pending" || p.status == "needs_survey")))
            });
            g.snapshot.v31.codex_proposals.insert(0, prop.clone());
            if category == BlockerCategory::ProductPolicy {
                let att_no = *g
                    .snapshot
                    .v31
                    .no_progress_counts
                    .get(workflow_id)
                    .unwrap_or(&0);
                g.snapshot.v31.pending_requests.push(V31PendingBlocker {
                    workflow_id: workflow_id.to_string(),
                    step_id: step_id.to_string(),
                    blocking: true,
                    req: PendingRequestRef {
                        request_id: prop.proposal_id.clone(),
                        request_version: 1,
                        kind: "product_policy".into(),
                        recovery_session_id: String::new(),
                        attempt_no: att_no,
                        is_pending: true,
                    },
                });
            }
            g.snapshot
                .v31
                .business_status
                .insert(workflow_id.to_string(), BusinessStatus::WaitingAction);
            g.push_event(
                "V31-CODEX-PROPOSAL",
                "Codex",
                format!(
                    "Codex phân loại '{}' tại {} · {}: {}",
                    category.label_vi(),
                    workflow_id,
                    step_id,
                    prop.recommended_option
                ),
                category.label_vi(),
            );
        }
        self.emit();
        Ok(prop)
    }

    /// User selects a concrete Product Decision option on a Flowcard proposal (strictly separate
    /// from technical execution permission grants — Section 6 & 8).
    pub fn v31_select_product_decision(
        &self,
        proposal_id: &str,
        option_id: &str,
        actor: &str,
    ) -> Result<CodexProposalRecord, String> {
        let now_ms = Utc::now().timestamp_millis();
        let mut prop = {
            let g = self.inner.lock().unwrap();
            g.snapshot
                .v31
                .codex_proposals
                .iter()
                .find(|p| p.proposal_id == proposal_id)
                .cloned()
                .ok_or_else(|| format!("Không tìm thấy đề xuất '{}'.", proposal_id))?
        };
        let chosen = prop
            .product_options
            .iter()
            .find(|o| o.option_id == option_id)
            .cloned()
            .ok_or_else(|| format!("Không tìm thấy phương án '{}' trong đề xuất.", option_id))?;
        prop.selected_option_id = chosen.option_id.clone();
        prop.status = "decided".to_string();
        prop.updated_at_ms = now_ms;
        self.store.v31_upsert_codex_proposal(&prop)?;
        let _ = self.store.resolve_notification(&prop.proposal_id, "decided");
        {
            let mut g = self.inner.lock().unwrap();
            if let Some(existing) = g
                .snapshot
                .v31
                .codex_proposals
                .iter_mut()
                .find(|p| p.proposal_id == prop.proposal_id)
            {
                *existing = prop.clone();
            }
            g.snapshot.v31.pending_requests.retain(|p| {
                !(p.workflow_id == prop.workflow_id
                    && p.step_id == prop.step_id
                    && p.req.kind == "product_policy")
            });
            g.push_event(
                "V31-PRODUCT-DECISION",
                actor,
                format!(
                    "Người dùng chốt phương án '{}' ({}) cho {} · {}.",
                    chosen.title, chosen.option_id, prop.workflow_id, prop.step_id
                ),
                "Decided",
            );
        }
        self.emit();
        Ok(prop)
    }

    /// Accepts a Codex Proposal (creating the appropriate Flowcard Permission Request if permissions
    /// are needed, or unblocking cleanly without blind retry counter resets).
    pub fn v31_accept_codex_proposal(
        &self,
        proposal_id: &str,
        actor: &str,
    ) -> Result<(CodexProposalRecord, Option<V31PermissionRequest>), String> {
        let now_ms = Utc::now().timestamp_millis();
        let mut prop = {
            let g = self.inner.lock().unwrap();
            g.snapshot
                .v31
                .codex_proposals
                .iter()
                .find(|p| p.proposal_id == proposal_id)
                .cloned()
                .ok_or_else(|| format!("Không tìm thấy đề xuất '{}'.", proposal_id))?
        };
        if prop.category == BlockerCategory::ProductPolicy && prop.selected_option_id.is_empty() {
            return Err(
                "PRODUCT_DECISION_REQUIRED: Cần chọn một phương án sản phẩm cụ thể trước khi tiếp tục.".into(),
            );
        }
        prop.status = "accepted".to_string();
        prop.updated_at_ms = now_ms;
        self.store.v31_upsert_codex_proposal(&prop)?;
        // If legacy task had `reassessment_required == true`, accepting Codex's real diagnosis &
        // structured proposal cleanly satisfies the mandatory reassessment gate!
        let needs_reassess_unlock = {
            let g = self.inner.lock().unwrap();
            g.orchestration
                .task(&prop.workflow_id)
                .is_some_and(|t| t.reassessment_required && !t.reassessment_completed)
        };
        if needs_reassess_unlock {
            let _ = self.reassess_orchestrated_task(
                &prop.workflow_id,
                &format!(
                    "Codex phân loại '{}' và chốt đề xuất: {}",
                    prop.category.label_vi(),
                    prop.recommended_option
                ),
            );
        }

        let created_perm = match prop.category {
            BlockerCategory::ToolGapGui => Some(self.v31_create_permission_request_detailed(
                &prop.workflow_id,
                &prop.stage_id,
                &prop.step_id,
                "Carbon Orchestrator",
                "gui_control",
                &prop.recommended_option,
                prop.proposed_files.clone(),
                BTreeMap::new(),
                "verify_gui_runtime",
                true,
                30,
                &prop.root_cause_or_hypothesis,
                "",
                "",
            )?),
            BlockerCategory::OutOfScope | BlockerCategory::SecurityBug => {
                Some(self.v31_create_permission_request_detailed(
                    &prop.workflow_id,
                    &prop.stage_id,
                    &prop.step_id,
                    "Neon Orchestrator",
                    "write_source",
                    &prop.recommended_option,
                    prop.proposed_files.clone(),
                    BTreeMap::new(),
                    "",
                    false,
                    30,
                    &prop.root_cause_or_hypothesis,
                    "",
                    "",
                )?)
            }
            BlockerCategory::ToolRuntimeError => Some(self.v31_create_permission_request_detailed(
                &prop.workflow_id,
                &prop.stage_id,
                &prop.step_id,
                "Neon Orchestrator",
                "exec_command",
                &prop.recommended_option,
                prop.proposed_files.clone(),
                BTreeMap::new(),
                "recover_runtime_env",
                false,
                30,
                &prop.root_cause_or_hypothesis,
                "",
                "",
            )?),
            _ => None,
        };
        {
            let mut g = self.inner.lock().unwrap();
            if let Some(existing) = g
                .snapshot
                .v31
                .codex_proposals
                .iter_mut()
                .find(|p| p.proposal_id == prop.proposal_id)
            {
                *existing = prop.clone();
            }
            g.push_event(
                "V31-PROPOSAL-ACCEPT",
                actor,
                format!("Đã chấp nhận đề xuất {} ({}).", prop.proposal_id, prop.category.label_vi()),
                "Accepted",
            );
        }
        self.emit();
        Ok((prop, created_perm))
    }

    /// Real Read-Only Quality & Security Verification System (Section 10).
    /// Supports all 9 check groups, 5 scopes, and 6 distinct verdicts.
    /// NEVER mutates product source code; persists reports with SHA-256 digests and automatically
    /// flags `needs_reverify = true` when checked source files change on disk.
    #[allow(clippy::too_many_arguments)]
    pub fn v31_run_quality_check(
        &self,
        workflow_id: &str,
        stage_id: &str,
        step_id: &str,
        scope: QualityCheckScope,
        scope_target: &str,
        categories: Vec<QualityCheckCategory>,
        env_cannot_check_reason: Option<&str>,
    ) -> Result<QualityReportRecord, String> {
        let now_ms = Utc::now().timestamp_millis();
        let cats = if categories.is_empty() {
            vec![
                QualityCheckCategory::CodeLogic,
                QualityCheckCategory::Security,
                QualityCheckCategory::Functional,
                QualityCheckCategory::Regression,
            ]
        } else {
            categories
        };
        let (ws_root, target_paths, open_defs, step_evs) = {
            let g = self.inner.lock().unwrap();
            let task = g.orchestration.task(workflow_id);
            let ws = task
                .map(|t| t.workspace_path.clone())
                .or_else(|| {
                    g.snapshot
                        .registered_projects
                        .iter()
                        .find(|p| p.is_selected)
                        .map(|p| p.workspace_path.clone())
                })
                .unwrap_or_default();
            let mut paths = task.map(|t| t.target_paths.clone()).unwrap_or_default();
            // P2-4: For ModuleFeature / EntireProject scopes, perform a bounded read-only directory walk (up to 40 source files)
            let target_trim = scope_target.trim();
            if !target_trim.is_empty()
                && !paths.iter().any(|p| p.eq_ignore_ascii_case(target_trim))
            {
                let cand = Path::new(&ws).join(target_trim);
                if cand.is_file() {
                    paths.push(target_trim.to_string());
                } else if cand.is_dir()
                    && matches!(
                        scope,
                        QualityCheckScope::ModuleFeature | QualityCheckScope::EntireProject
                    )
                {
                    collect_bounded_source_files(&ws, &cand, &mut paths, 40);
                }
            } else if matches!(scope, QualityCheckScope::EntireProject) && paths.is_empty() && !ws.is_empty() {
                collect_bounded_source_files(&ws, Path::new(&ws), &mut paths, 40);
            }
            let defs: Vec<OpenDefectRecord> = g
                .snapshot
                .v31
                .open_defects
                .iter()
                .filter(|d| {
                    workflow_id.is_empty()
                        || (d.workflow_id == workflow_id
                            && (step_id.is_empty() || d.step_id == step_id))
                })
                .map(|d| d.defect.clone())
                .collect();
            let evs: Vec<EvidenceLedgerRecord> = g
                .snapshot
                .v31
                .evidence_ledger
                .iter()
                .filter(|e| {
                    workflow_id.is_empty()
                        || (e.workflow_id == workflow_id
                            && (step_id.is_empty() || e.step_id == step_id))
                })
                .cloned()
                .collect();
            (ws, paths, defs, evs)
        };

        let mut source_digests = BTreeMap::new();
        let mut findings: Vec<QualityFinding> = Vec::new();
        let mut checked_any_file = false;

        let check_security = cats.contains(&QualityCheckCategory::Security);
        let check_logic = cats.contains(&QualityCheckCategory::CodeLogic)
            || cats.contains(&QualityCheckCategory::Maintainability);
        let check_perf = cats.contains(&QualityCheckCategory::Performance);

        // Read-only static + SHA-256 scan over actual workspace files in scope
        for rel in &target_paths {
            let full = if Path::new(rel).is_absolute() {
                Path::new(rel).to_path_buf()
            } else {
                Path::new(&ws_root).join(rel)
            };
            if !full.is_file() {
                continue;
            }
            checked_any_file = true;
            if let Ok(sha) = sha256_real_file(&full) {
                source_digests.insert(normalize_slash_path(rel), sha);
            }
            if let Ok(content) = std::fs::read_to_string(&full) {
                let low = content.to_lowercase();
                if check_security {
                    for (pat, title, sev, fix) in [
                        (
                            "eval(",
                            "Phát hiện gọi eval() có nguy cơ chèn mã thực thi",
                            "Nghiêm trọng",
                            "Loại bỏ eval() và thay bằng bộ phân tích dữ liệu an toàn theo schema.",
                        ),
                        (
                            "dangerouslysetinnerhtml",
                            "Phát hiện dangerouslySetInnerHTML có nguy cơ XSS",
                            "Cao",
                            "Làm sạch HTML hoặc hiển thị văn bản thuần thay vì chèn HTML thô.",
                        ),
                        (
                            "api_key = \"",
                            "Phát hiện khả năng hardcode khóa bí mật trong mã nguồn",
                            "Nghiêm trọng",
                            "Đưa khóa bí mật ra biến môi trường hoặc kho bí mật được bảo vệ.",
                        ),
                        (
                            "password = \"",
                            "Phát hiện mật khẩu dạng chuỗi cố định trong mã nguồn",
                            "Nghiêm trọng",
                            "Xóa mật khẩu hardcode và nạp từ cơ chế xác thực an toàn.",
                        ),
                        (
                            "child_process.exec(",
                            "Phát hiện lệnh shell không tách tham số (Command Injection)",
                            "Cao",
                            "Chuyển sang execFile/spawn với mảng tham số cố định.",
                        ),
                    ] {
                        if low.contains(pat) {
                            findings.push(QualityFinding {
                                finding_id: format!(
                                    "FND-{}",
                                    &Uuid::new_v4().simple().to_string()[..6].to_uppercase()
                                ),
                                category: QualityCheckCategory::Security,
                                severity: sev.to_string(),
                                title: title.to_string(),
                                evidence: format!("Tìm thấy mẫu '{}' trong tệp '{}'.", pat, rel),
                                file_path: rel.clone(),
                                impact: "Có thể gây lỗ hổng bảo mật hoặc rò rỉ dữ liệu nếu đưa vào sử dụng.".to_string(),
                                proposed_fix: fix.to_string(),
                                confirmed: true,
                            });
                        }
                    }
                }
                if check_logic && content.contains("TODO_BROKEN") {
                    findings.push(QualityFinding {
                        finding_id: format!(
                            "FND-{}",
                            &Uuid::new_v4().simple().to_string()[..6].to_uppercase()
                        ),
                        category: QualityCheckCategory::CodeLogic,
                        severity: "Trung bình".into(),
                        title: "Còn đoạn mã đánh dấu chưa hoàn thiện (TODO_BROKEN)".into(),
                        evidence: format!("Tệp '{}' chứa đánh dấu TODO_BROKEN.", rel),
                        file_path: rel.clone(),
                        impact: "Hành vi tại nhánh này có thể lỗi khi người dùng thao tác.".into(),
                        proposed_fix: "Hoàn thiện logic và bổ sung bài kiểm thử tương ứng.".into(),
                        confirmed: true,
                    });
                }
                if check_perf && low.contains("while (true)") && !low.contains("break") {
                    findings.push(QualityFinding {
                        finding_id: format!(
                            "FND-{}",
                            &Uuid::new_v4().simple().to_string()[..6].to_uppercase()
                        ),
                        category: QualityCheckCategory::Performance,
                        severity: "Cao".into(),
                        title: "Nghi vấn vòng lặp không có điểm thoát rõ ràng".into(),
                        evidence: format!("Tệp '{}' chứa 'while (true)' không thấy lệnh break trực tiếp.", rel),
                        file_path: rel.clone(),
                        impact: "Có thể gây treo giao diện hoặc tăng CPU liên tục.".into(),
                        proposed_fix: "Kiểm tra điều kiện dừng và thêm giới hạn lặp an toàn.".into(),
                        confirmed: false,
                    });
                }
            }
        }

        // Incorporate persistent OpenDefects into confirmed findings!
        for d in &open_defs {
            let cat = if d.defect_code.to_ascii_lowercase().contains("sec")
                || d.message.to_lowercase().contains("bảo mật")
            {
                QualityCheckCategory::Security
            } else {
                QualityCheckCategory::CodeLogic
            };
            findings.push(QualityFinding {
                finding_id: format!("DEF-{}", d.defect_code),
                category: cat,
                severity: if cat == QualityCheckCategory::Security {
                    "Nghiêm trọng".into()
                } else {
                    "Cao".into()
                },
                title: format!("Lỗi còn mở: {}", d.defect_code),
                evidence: format!("{} (SHA {})", d.message, d.detected_at_sha),
                file_path: d.path.clone(),
                impact: "Ngăn bước đạt yêu cầu và chặn commit cho đến khi khắc phục và kiểm chứng lại.".into(),
                proposed_fix: "Lập đề xuất sửa lỗi trong phạm vi hẹp để người dùng duyệt trước khi sửa mã.".into(),
                confirmed: true,
            });
        }

        // Check evidence staleness against live source digests
        let any_ev_outdated = !step_evs.is_empty()
            && !source_digests.is_empty()
            && step_evs.iter().any(|ev| {
                ev.source_digests.iter().any(|(k, v)| {
                    let nk = normalize_slash_path(k);
                    source_digests.get(&nk).is_some_and(|live| live != v)
                })
            });

        let verdict = if let Some(reason) = env_cannot_check_reason.filter(|s| !s.trim().is_empty()) {
            findings.push(QualityFinding {
                finding_id: format!(
                    "ENV-{}",
                    &Uuid::new_v4().simple().to_string()[..6].to_uppercase()
                ),
                category: cats[0],
                severity: "Trung bình".into(),
                title: "Giới hạn môi trường kiểm chứng".into(),
                evidence: reason.trim().to_string(),
                file_path: String::new(),
                impact: "Chưa thể khẳng định Đạt cho phần phụ thuộc môi trường/thiết bị này.".into(),
                proposed_fix: "Kiểm chứng lại trên môi trường đủ điều kiện hoặc thiết bị thật.".into(),
                confirmed: false,
            });
            QualityCheckVerdict::NotCheckableInEnv
        } else if findings.iter().any(|f| f.confirmed) {
            QualityCheckVerdict::ConfirmedIssues
        } else if !findings.is_empty() {
            QualityCheckVerdict::SuspectedNeedsVerify
        } else if any_ev_outdated || (!checked_any_file && step_evs.is_empty()) {
            QualityCheckVerdict::InsufficientEvidence
        } else {
            QualityCheckVerdict::Passed
        };

        let proposed_plan_summary = if matches!(
            verdict,
            QualityCheckVerdict::ConfirmedIssues | QualityCheckVerdict::SuspectedNeedsVerify
        ) {
            format!(
                "Đề xuất kế hoạch khắc phục (chỉ chạy sau khi bạn phê duyệt): xử lý {} phát hiện tại phạm vi '{}' mà không tự sửa mã nguồn.",
                findings.len(),
                if scope_target.trim().is_empty() {
                    scope.label_vi()
                } else {
                    scope_target.trim()
                }
            )
        } else {
            String::new()
        };

        let summary = match verdict {
            QualityCheckVerdict::Passed => format!(
                "Đạt kiểm tra ({} nhóm · {} tệp đã đối chiếu SHA-256). Không phát hiện lỗi mới.",
                cats.len(),
                source_digests.len()
            ),
            QualityCheckVerdict::ConfirmedIssues => format!(
                "Phát hiện {} vấn đề xác nhận được cần xử lý (chỉ đọc, chưa tự sửa mã).",
                findings.iter().filter(|f| f.confirmed).count()
            ),
            QualityCheckVerdict::SuspectedNeedsVerify => format!(
                "Có {} nghi vấn cần kiểm chứng thêm trước khi kết luận.",
                findings.len()
            ),
            QualityCheckVerdict::InsufficientEvidence => {
                "Chưa đủ bằng chứng hoặc tệp nguồn đã thay đổi so với lần kiểm chứng trước.".to_string()
            }
            QualityCheckVerdict::NotCheckableInEnv => {
                "Không thể kiểm tra đầy đủ trong môi trường hiện tại — đã ghi rõ giới hạn.".to_string()
            }
            QualityCheckVerdict::NotChecked => "Chưa thực hiện kiểm tra.".to_string(),
        };

        let report = QualityReportRecord {
            report_id: format!("QCHK-{}", &Uuid::new_v4().simple().to_string()[..8].to_uppercase()),
            workflow_id: workflow_id.to_string(),
            stage_id: stage_id.to_string(),
            step_id: step_id.to_string(),
            scope,
            scope_target: if scope_target.trim().is_empty() {
                if !step_id.is_empty() {
                    step_id.to_string()
                } else {
                    workflow_id.to_string()
                }
            } else {
                scope_target.trim().to_string()
            },
            categories: cats,
            verdict,
            summary: summary.clone(),
            findings: findings.clone(),
            source_digests,
            needs_reverify: verdict == QualityCheckVerdict::InsufficientEvidence,
            proposed_plan_summary,
            created_at_ms: now_ms,
        };
        self.store.v31_upsert_quality_report(&report)?;
        // Refresh prior quality reports for this workflow against live SHA-256 digests so
        // any source change automatically flags older reports as `Cần kiểm chứng lại`.
        if !report.source_digests.is_empty() {
            let _ = self.v31_refresh_quality_reports_validity(workflow_id, &report.source_digests);
        }

        // Persist newly detected confirmed findings into `open_defects` so they survive rechecks!
        for f in &findings {
            if f.confirmed && !workflow_id.is_empty() && !f.finding_id.starts_with("DEF-") {
                let d = OpenDefectRecord {
                    defect_code: f.finding_id.clone(),
                    path: f.file_path.clone(),
                    detected_at_sha: report
                        .source_digests
                        .get(&normalize_slash_path(&f.file_path))
                        .cloned()
                        .unwrap_or_default(),
                    message: format!("[{}] {}", f.category.label_vi(), f.title),
                    detected_at_ms: now_ms,
                };
                let _ = self.store.v31_upsert_open_defect(workflow_id, step_id, &d);
                let mut g = self.inner.lock().unwrap();
                if !g
                    .snapshot
                    .v31
                    .open_defects
                    .iter()
                    .any(|x| x.workflow_id == workflow_id && x.defect.defect_code == d.defect_code)
                {
                    g.snapshot.v31.open_defects.push(V31OpenDefectItem {
                        workflow_id: workflow_id.to_string(),
                        step_id: step_id.to_string(),
                        defect: d,
                    });
                }
            }
        }

        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot.v31.quality_reports.insert(0, report.clone());
            if !workflow_id.is_empty()
                && matches!(
                    verdict,
                    QualityCheckVerdict::ConfirmedIssues | QualityCheckVerdict::InsufficientEvidence
                )
            {
                g.snapshot
                    .v31
                    .business_status
                    .insert(workflow_id.to_string(), BusinessStatus::NeedsReverify);
            }
            g.snapshot.v31.last_flowcard_answer = Some(V31FlowcardReadOnlyAnswer {
                workflow_id: workflow_id.to_string(),
                step_id: step_id.to_string(),
                kind: "quality_check".into(),
                verdict: verdict.as_key().to_string(),
                text: summary,
                created_at_ms: now_ms,
            });
            g.push_event(
                "V31-QUALITY-CHECK",
                "Carbon",
                format!(
                    "Kiểm tra chất lượng {} ({}): {}",
                    report.report_id,
                    report.scope.label_vi(),
                    report.verdict.label_vi()
                ),
                report.verdict.label_vi(),
            );
        }
        self.emit();
        Ok(report)
    }

    /// Re-evaluates all persisted quality reports for a workflow against live file SHA-256 digests.
    /// Automatically flips `needs_reverify = true` whenever any checked source file changed.
    pub fn v31_refresh_quality_reports_validity(
        &self,
        workflow_id: &str,
        live_digests: &BTreeMap<String, String>,
    ) -> usize {
        let mut invalidated_count = 0usize;
        let mut to_persist = Vec::new();
        {
            let mut g = self.inner.lock().unwrap();
            for rep in &mut g.snapshot.v31.quality_reports {
                if !workflow_id.is_empty() && rep.workflow_id != workflow_id {
                    continue;
                }
                if !rep.needs_reverify && !evaluate_quality_report_validity(rep, live_digests) {
                    rep.needs_reverify = true;
                    invalidated_count += 1;
                    to_persist.push(rep.clone());
                }
            }
            if invalidated_count > 0 && !workflow_id.is_empty() {
                g.snapshot
                    .v31
                    .business_status
                    .insert(workflow_id.to_string(), BusinessStatus::NeedsReverify);
            }
        }
        for rep in &to_persist {
            let _ = self.store.v31_upsert_quality_report(rep);
        }
        if invalidated_count > 0 {
            self.emit();
        }
        invalidated_count
    }

    /// Verifies REAL runtime availability of `Codex Luna – Low` (`gpt-6-luna` / `low`) from
    /// `snap.codex_env.availability` (Section 13 — NEVER blindly returns `true`!).
    pub fn v31_is_luna_low_runtime_available(&self) -> bool {
        let g = self.inner.lock().unwrap();
        let Some(avail) = g.snapshot.codex_env.availability.as_ref() else {
            return false;
        };
        if !avail.available {
            return false;
        }
        avail.available_models.iter().any(|m| {
            let id_low = m.id.trim().to_ascii_lowercase();
            let name_low = m.display_name.trim().to_ascii_lowercase();
            let is_luna = id_low == LUNA_MODEL_ID
                || id_low.contains("luna")
                || name_low.contains("luna");
            let supports_low = m.supported_efforts.is_empty()
                || m.supported_efforts
                    .iter()
                    .any(|e| e.eq_ignore_ascii_case(LUNA_EFFORT));
            is_luna && supports_low
        })
    }

    /// Runtime-verified wrapper for PC/Mobile UI: checks real Codex Luna – Low runtime availability
    /// (zero hardcoded `true`, zero fallback if unavailable -> `WaitingCommit`).
    pub fn v31_prepare_luna_commit_candidate_checked(
        &self,
        task_id: &str,
        commit_message_override: Option<&str>,
        origin: &str,
    ) -> Result<V31CommitCandidateEntry, String> {
        let luna_ok = self.v31_is_luna_low_runtime_available();
        self.v31_prepare_luna_commit_candidate(task_id, commit_message_override, luna_ok, origin)
    }

    /// Runtime-verified wrapper for PC/Mobile UI hunk selection.
    pub fn v31_select_candidate_hunks_checked(
        &self,
        task_id: &str,
        selected_hunk_ids: &[String],
        origin: &str,
    ) -> Result<V31CommitCandidateEntry, String> {
        let luna_ok = self.v31_is_luna_low_runtime_available();
        self.v31_select_candidate_hunks(task_id, selected_hunk_ids, luna_ok, origin)
    }

    /// Runtime-verified wrapper for PC/Mobile UI commit execution.
    pub fn v31_execute_luna_commit_checked(
        &self,
        candidate_id: &str,
        request_id: &str,
        actor: &str,
    ) -> Result<CommitExecutionResult, String> {
        let luna_ok = self.v31_is_luna_low_runtime_available();
        self.v31_execute_luna_commit(candidate_id, request_id, luna_ok, false, actor)
    }

    /// Rechecks a completed Flowcard against live digests and persistent defects — NEVER auto-edits code.
    pub fn v31_recheck_flowcard(
        &self,
        workflow_id: &str,
        step_id: &str,
        live_digests: &BTreeMap<String, String>,
        new_defects: &[OpenDefectRecord],
    ) -> Result<V31FlowcardReadOnlyAnswer, String> {
        for d in new_defects {
            self.store.v31_upsert_open_defect(workflow_id, step_id, d)?;
        }
        let defects = self.store.v31_list_open_defects(workflow_id, step_id)?;
        let evs = self.store.v31_list_evidence_for_step(workflow_id, step_id)?;
        let computed_digests: BTreeMap<String, String> = if live_digests.is_empty() {
            let task_opt = {
                let g = self.inner.lock().unwrap();
                g.orchestration
                    .task(step_id)
                    .or_else(|| g.orchestration.task(workflow_id))
                    .map(|t| (t.workspace_path.clone(), t.target_paths.clone()))
            };
            let mut m = BTreeMap::new();
            if let Some((ws, paths)) = task_opt {
                if !ws.trim().is_empty() {
                    for rel in paths {
                        let abs = std::path::Path::new(&ws).join(&rel);
                        if let Ok(bytes) = std::fs::read(&abs) {
                            let sha = crate::runtime::chat_images::sha256_hex_bytes(&bytes);
                            m.insert(rel.replace('\\', "/"), sha);
                        }
                    }
                }
            }
            m
        } else {
            live_digests.clone()
        };
        if !computed_digests.is_empty() {
            let _ = self.v31_refresh_quality_reports_validity(workflow_id, &computed_digests);
        }
        let verdict = {
            let g = self.inner.lock().unwrap();
            evaluate_step_recheck(
                &defects,
                &evs,
                &computed_digests,
                &g.snapshot.v31.explicitly_invalidated_evidence,
            )
        };
        let text = match verdict {
            "defect_persists" => format!(
                "Phát hiện {} lỗi còn mở tại {} · {} (không tự sửa mã). Cần người dùng quyết định bước tiếp theo.",
                defects.len(),
                workflow_id,
                step_id
            ),
            "evidence_outdated" => format!(
                "Bằng chứng của {} · {} đã lỗi thời so với SHA-256 hiện tại — cần kiểm chứng lại.",
                workflow_id, step_id
            ),
            _ => format!("Bằng chứng {} · {} vẫn hợp lệ.", workflow_id, step_id),
        };
        let ans = V31FlowcardReadOnlyAnswer {
            workflow_id: workflow_id.to_string(),
            step_id: step_id.to_string(),
            kind: "recheck".into(),
            verdict: verdict.to_string(),
            text,
            created_at_ms: Utc::now().timestamp_millis(),
        };
        {
            let mut g = self.inner.lock().unwrap();
            for d in new_defects {
                let exists = g.snapshot.v31.open_defects.iter().any(|x| {
                    x.workflow_id == workflow_id
                        && x.step_id == step_id
                        && x.defect.defect_code == d.defect_code
                });
                if !exists {
                    g.snapshot.v31.open_defects.push(V31OpenDefectItem {
                        workflow_id: workflow_id.to_string(),
                        step_id: step_id.to_string(),
                        defect: d.clone(),
                    });
                }
            }
            if verdict != "still_valid" {
                g.snapshot
                    .v31
                    .business_status
                    .insert(workflow_id.to_string(), BusinessStatus::NeedsReverify);
            }
            g.snapshot.v31.last_flowcard_answer = Some(ans.clone());
        }
        self.emit();
        Ok(ans)
    }

    /// Read-only Root Cause Analysis for failed or cancelled Flowcards.
    pub fn v31_analyze_flowcard_rca(
        &self,
        workflow_id: &str,
        step_id: &str,
    ) -> Result<V31FlowcardReadOnlyAnswer, String> {
        let defects = self.store.v31_list_open_defects(workflow_id, step_id)?;
        let runtime_diag = {
            let g = self.inner.lock().unwrap();
            let tid = if !step_id.trim().is_empty() && g.orchestration.task(step_id).is_some() {
                step_id
            } else {
                workflow_id
            };
            let task_blk = g
                .orchestration
                .task(tid)
                .map(|t| (t.state, t.blocker_reason.clone(), t.reassessment_required));
            let ops_summary: Vec<String> = g
                .orchestration
                .operations_for_task(tid)
                .iter()
                .rev()
                .take(4)
                .filter(|o| {
                    !o.blocker_reason.trim().is_empty()
                        || matches!(
                            o.state,
                            crate::orchestration::OperationState::Failed
                                | crate::orchestration::OperationState::Blocked
                                | crate::orchestration::OperationState::Cancelled
                                | crate::orchestration::OperationState::Unknown
                        )
                })
                .map(|o| {
                    format!(
                        "{} ({}) -> {}{}",
                        o.operation_id,
                        o.kind.short_label(),
                        o.state.label(),
                        if o.blocker_reason.trim().is_empty() {
                            String::new()
                        } else {
                            format!(": {}", o.blocker_reason.trim())
                        }
                    )
                })
                .collect();
            (task_blk, ops_summary)
        };
        let (has_diag, text) = if !defects.is_empty() {
            (
                true,
                defects
                    .iter()
                    .map(|d| format!("{} ({}): {}", d.defect_code, d.path, d.message))
                    .collect::<Vec<_>>()
                    .join(" | "),
            )
        } else if !runtime_diag.1.is_empty() {
            (true, format!("Phân tích nguyên nhân từ các lượt gần nhất: {}", runtime_diag.1.join(" | ")))
        } else if let Some((st, blk, reass_req)) = runtime_diag.0 {
            let detail = if !blk.trim().is_empty() {
                blk
            } else if reass_req {
                "Cần đánh giá lại kế hoạch (reassessment required).".to_string()
            } else {
                String::new()
            };
            if !detail.is_empty() {
                (true, format!("Trạng thái bước {:?}: {}", st, detail))
            } else {
                (false, "Chưa ghi nhận lỗi bền vững trong sổ lỗi. Kiểm tra nhật ký lượt thực thi, trạng thái quyền hoặc kết quả Auto Mode.".to_string())
            }
        } else {
            (false, "Chưa ghi nhận lỗi bền vững trong sổ lỗi. Kiểm tra nhật ký lượt thực thi, trạng thái quyền hoặc kết quả Auto Mode.".to_string())
        };
        let ans = V31FlowcardReadOnlyAnswer {
            workflow_id: workflow_id.to_string(),
            step_id: step_id.to_string(),
            kind: "rca".into(),
            verdict: if has_diag { "root_cause_found" } else { "no_recorded_defect" }.into(),
            text,
            created_at_ms: Utc::now().timestamp_millis(),
        };
        let mut g = self.inner.lock().unwrap();
        g.snapshot.v31.last_flowcard_answer = Some(ans.clone());
        drop(g);
        self.emit();
        Ok(ans)
    }

    /// Prepares a real Luna-Low `CommitCandidate` from `git diff -U3` inside `task.workspace_path`.
    /// Marks hunks matching `task.target_paths` as owned; unrelated/other-task hunks remain excluded.
    /// Zero fallback if `luna_available == false`.
    pub fn v31_prepare_luna_commit_candidate(
        &self,
        task_id: &str,
        commit_message_override: Option<&str>,
        luna_available: bool,
        origin: &str,
    ) -> Result<V31CommitCandidateEntry, String> {
        let (task, plan_ver, accepted_plan_ver, acc_id, ev_ok) = {
            let g = self.inner.lock().unwrap();
            let t = g
                .orchestration
                .task(task_id)
                .cloned()
                .ok_or_else(|| format!("Không tìm thấy tác vụ '{}'.", task_id))?;
            let pv = g.snapshot.v31.current_plan_version(task_id);
            let latest_acc = g.snapshot.v31.latest_acceptance(task_id);
            // P0-6: NEVER silently copy `plan_ver` into `accepted_plan_version`! Derive strictly from
            // `latest_acceptance` (or if legacy task accepted at v1 with no post-acceptance plan bump, v1).
            let (acc_pv, acc_id) = if let Some(a) = latest_acc {
                (a.plan_version, a.acceptance_id.clone())
            } else if t.user_accepted && pv <= 1 {
                (1, format!("ACC-{}", t.task_id))
            } else {
                (0, String::new())
            };
            let no_open_defects = !g
                .snapshot
                .v31
                .open_defects
                .iter()
                .any(|d| d.workflow_id == task_id);
            let ev_ok = (t.technical_accepted && t.user_accepted && no_open_defects)
                || (g
                    .snapshot
                    .v31
                    .evidence_ledger
                    .iter()
                    .any(|ev| ev.workflow_id == task_id && !ev.source_digests.is_empty())
                    && no_open_defects);
            (t, pv, acc_pv, acc_id, ev_ok)
        };

        if !luna_available {
            let mut g = self.inner.lock().unwrap();
            g.snapshot
                .v31
                .code_preservation
                .insert(task_id.to_string(), CodePreservationStatus::WaitingCommit);
            g.push_event(
                "V31-LUNA-WAIT",
                origin,
                format!("Codex Luna – Low không khả dụng — {} chuyển sang chờ commit (không fallback model).", task_id),
                "WaitingCommit",
            );
            drop(g);
            self.emit();
            return Err("LUNA_UNAVAILABLE: Codex Luna – Low tạm không khả dụng (không tự fallback sang model khác).".into());
        }

        let repo = Path::new(task.workspace_path.trim());
        let user_staged = git_staged_paths(repo).unwrap_or_default();
        let raw_diff = run_git_diff_raw(repo)?;
        let mut hunks = parse_git_diff_hunks(&raw_diff);
        let mut owned_keys = BTreeSet::new();
        for h in &mut hunks {
            if hunk_matches_task_targets(&h.path, &task.target_paths) {
                h.owner_workflow_id = task.task_id.clone();
                h.selected = true;
                owned_keys.insert(format!("{}#{}", h.path, h.hunk_id));
            } else {
                h.owner_workflow_id = "other_task_or_user".into();
                h.selected = false;
            }
        }
        let msg = commit_message_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("vcp({}): {}", task.task_id, task.title));

        let cand = create_commit_candidate(CreateCandidateInput {
            repo,
            workflow_id: &task.task_id,
            plan_version: plan_ver,
            accepted_plan_version: accepted_plan_ver,
            acceptance_id: &acc_id,
            evidence_all_valid: ev_ok,
            luna_available,
            hunks: &hunks,
            owned_hunk_keys: &owned_keys,
            commit_message: &msg,
            origin,
            allow_when_user_index_present: false,
        })
        .map_err(|e| {
            let status = e.status;
            let mut g = self.inner.lock().unwrap();
            g.snapshot
                .v31
                .code_preservation
                .insert(task_id.to_string(), status);
            format!(
                "{}: {}",
                e.error_code.unwrap_or_else(|| "COMMIT_BLOCKED".into()),
                e.message
            )
        })?;

        let raw_json = serde_json::to_string(&cand).unwrap_or_else(|_| "{}".into());
        self.store.v31_save_commit_candidate(
            &cand.candidate_id,
            &cand.workflow_id,
            cand.plan_version,
            &cand.acceptance_id,
            &cand.base_head_sha,
            &cand.commit_message,
            &cand.candidate_fingerprint,
            &cand.candidate_digest,
            &raw_json,
            "review_ready",
            cand.created_at_ms,
        )?;
        let entry = V31CommitCandidateEntry {
            candidate: cand,
            status: "review_ready".into(),
            last_commit_hash: String::new(),
            available_hunks: hunks,
            user_staged_paths: user_staged,
        };
        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot
                .v31
                .code_preservation
                .insert(task_id.to_string(), CodePreservationStatus::ReviewReady);
            g.snapshot
                .v31
                .commit_candidates
                .insert(task_id.to_string(), entry.clone());
        }
        self.emit();
        Ok(entry)
    }

    /// Rebuilds candidate ONLY from user-selected owned hunks (strictly forbids non-owned hunks).
    pub fn v31_select_candidate_hunks(
        &self,
        task_id: &str,
        selected_hunk_ids: &[String],
        luna_available: bool,
        origin: &str,
    ) -> Result<V31CommitCandidateEntry, String> {
        let (ws_path, existing, evidence_all_valid) = {
            let g = self.inner.lock().unwrap();
            let ws = g
                .orchestration
                .task(task_id)
                .map(|t| t.workspace_path.clone())
                .ok_or_else(|| format!("Không tìm thấy tác vụ '{}'.", task_id))?;
            let ent = g
                .snapshot
                .v31
                .commit_candidates
                .get(task_id)
                .cloned()
                .ok_or_else(|| "Chưa có commit candidate — hãy phân tích diff trước.".to_string())?;
            let has_open_defects = g
                .snapshot
                .v31
                .open_defects
                .iter()
                .any(|d| d.workflow_id == task_id);
            (ws, ent, !has_open_defects)
        };
        let wanted: BTreeSet<&str> = selected_hunk_ids.iter().map(String::as_str).collect();
        let mut updated_hunks = existing.available_hunks.clone();
        let mut owned_keys = BTreeSet::new();
        for h in &mut updated_hunks {
            let is_owned = h.owner_workflow_id == task_id;
            if is_owned {
                owned_keys.insert(format!("{}#{}", h.path, h.hunk_id));
            }
            if wanted.contains(h.hunk_id.as_str()) {
                if !is_owned {
                    return Err(format!(
                        "HUNK_NOT_OWNED: Không được chọn hunk '{}' vì thuộc tác vụ khác hoặc thay đổi riêng.",
                        h.hunk_id
                    ));
                }
                h.selected = true;
            } else {
                h.selected = false;
            }
        }
        let cand = create_commit_candidate(CreateCandidateInput {
            repo: Path::new(&ws_path),
            workflow_id: task_id,
            plan_version: existing.candidate.plan_version,
            accepted_plan_version: existing.candidate.accepted_plan_version,
            acceptance_id: &existing.candidate.acceptance_id,
            evidence_all_valid,
            luna_available,
            hunks: &updated_hunks,
            owned_hunk_keys: &owned_keys,
            commit_message: &existing.candidate.commit_message,
            origin,
            allow_when_user_index_present: false,
        })
        .map_err(|e| e.message)?;

        let raw_json = serde_json::to_string(&cand).unwrap_or_else(|_| "{}".into());
        self.store.v31_save_commit_candidate(
            &cand.candidate_id,
            &cand.workflow_id,
            cand.plan_version,
            &cand.acceptance_id,
            &cand.base_head_sha,
            &cand.commit_message,
            &cand.candidate_fingerprint,
            &cand.candidate_digest,
            &raw_json,
            "review_ready",
            cand.created_at_ms,
        )?;
        let entry = V31CommitCandidateEntry {
            candidate: cand,
            status: "review_ready".into(),
            last_commit_hash: String::new(),
            available_hunks: updated_hunks,
            user_staged_paths: existing.user_staged_paths,
        };
        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot
                .v31
                .code_preservation
                .insert(task_id.to_string(), CodePreservationStatus::ReviewReady);
            g.snapshot
                .v31
                .commit_candidates
                .insert(task_id.to_string(), entry.clone());
        }
        self.emit();
        Ok(entry)
    }

    pub fn v31_approve_luna_commit_candidate(
        &self,
        candidate_id: &str,
        candidate_digest: &str,
        actor: &str,
    ) -> Result<CommitApproval, String> {
        let (_st, db_digest, raw_json) = self
            .store
            .v31_get_commit_candidate(candidate_id)?
            .ok_or_else(|| "CANDIDATE_NOT_FOUND".to_string())?;
        if db_digest != candidate_digest {
            return Err("CANDIDATE_STALE: Digest không khớp bản trong SQLite.".into());
        }
        let cand: CommitCandidate = serde_json::from_str(&raw_json).map_err(|e| e.to_string())?;
        let approval = approve_commit_candidate(&cand, candidate_id, candidate_digest, actor)
            .map_err(|e| e.to_string())?;
        // P1-2: Persist CommitApproval JSON in SQLite so PC restart NEVER breaks execution of an approved candidate!
        let app_json = serde_json::to_string(&approval).unwrap_or_default();
        self.store
            .v31_save_commit_approval(candidate_id, &app_json)?;
        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot
                .v31
                .commit_approvals
                .insert(candidate_id.to_string(), approval.clone());
            g.snapshot
                .v31
                .code_preservation
                .insert(cand.workflow_id.clone(), CodePreservationStatus::Approved);
            if let Some(ent) = g.snapshot.v31.commit_candidates.get_mut(&cand.workflow_id) {
                ent.status = "approved".into();
            }
        }
        self.emit();
        Ok(approval)
    }

    pub fn v31_execute_luna_commit(
        &self,
        candidate_id: &str,
        request_id: &str,
        luna_available: bool,
        simulate_lost_ack: bool,
        actor: &str,
    ) -> Result<CommitExecutionResult, String> {
        let (status_s, db_digest, raw_json) = self
            .store
            .v31_get_commit_candidate(candidate_id)?
            .ok_or_else(|| "CANDIDATE_NOT_FOUND".to_string())?;
        let cand: CommitCandidate = serde_json::from_str(&raw_json).map_err(|e| e.to_string())?;
        if cand.candidate_digest != db_digest {
            return Err("CANDIDATE_TAMPERED: Digest JSON không khớp SQLite.".into());
        }
        let (ws_path, cur_pv) = {
            let g = self.inner.lock().unwrap();
            let ws = g
                .orchestration
                .task(&cand.workflow_id)
                .map(|t| t.workspace_path.clone())
                .ok_or_else(|| format!("Không tìm thấy tác vụ '{}'.", cand.workflow_id))?;
            let pv = g.snapshot.v31.current_plan_version(&cand.workflow_id);
            (ws, pv)
        };
        let approval = if status_s == "approved" {
            let cached = {
                let g = self.inner.lock().unwrap();
                g.snapshot.v31.commit_approvals.get(candidate_id).cloned()
            };
            cached.filter(|a| a.candidate_digest == db_digest)
        } else {
            None
        };
        let ws_mutex = crate::runtime::streamlined_wf::workspace_commit_mutex(&ws_path);
        let _ws_guard = ws_mutex.lock().unwrap_or_else(|e| e.into_inner());
        let ws_key = Path::new(&ws_path).to_string_lossy().to_string();
        let mut locks_copy = {
            let g = self.inner.lock().unwrap();
            let mut single = crate::orchestration::v31_hardening::WorkspaceLockTable::default();
            if let Some(existing) = g.snapshot.v31.locks.locks.get(&ws_key) {
                single.locks.insert(ws_key.clone(), existing.clone());
            }
            single
        };
        let res = execute_local_commit(
            Path::new(&ws_path),
            &self.store,
            &mut locks_copy,
            &cand,
            approval.as_ref(),
            &cand.commit_message,
            cur_pv,
            request_id,
            luna_available,
            simulate_lost_ack,
        );
        {
            let mut g = self.inner.lock().unwrap();
            if let Some(rec) = locks_copy.locks.remove(&ws_key) {
                g.snapshot.v31.locks.locks.insert(ws_key, rec);
            } else {
                // Only remove if no other operation acquired it meanwhile
                if g.snapshot
                    .v31
                    .locks
                    .locks
                    .get(&ws_key)
                    .is_some_and(|r| r.lock_kind == "commit_tx" && r.workflow_id == cand.workflow_id)
                {
                    g.snapshot.v31.locks.locks.remove(&ws_key);
                }
            }
            g.snapshot
                .v31
                .code_preservation
                .insert(cand.workflow_id.clone(), res.status);
            if let Some(ent) = g.snapshot.v31.commit_candidates.get_mut(&cand.workflow_id) {
                ent.status = if res.status == CodePreservationStatus::Committed {
                    "committed".into()
                } else if res.status == CodePreservationStatus::LostAck {
                    "lost_ack".into()
                } else {
                    ent.status.clone()
                };
                if !res.commit_hash.is_empty() {
                    ent.last_commit_hash = res.commit_hash.clone();
                }
            }
            if res.status == CodePreservationStatus::Committed {
                g.push_event(
                    "V31-LUNA-COMMIT",
                    actor,
                    format!("Luna – Low đã commit {}: {}", cand.workflow_id, res.commit_hash),
                    "Committed",
                );
            }
        }
        if res.status == CodePreservationStatus::Committed {
            let _ = self
                .store
                .v31_update_commit_candidate_status(candidate_id, "committed");
            crate::runtime::streamlined_wf::bump_workspace_git_epoch(&ws_path);
        }
        self.emit();
        Ok(res)
    }

    pub fn v31_reconcile_luna_commit(
        &self,
        candidate_id: &str,
        request_id: &str,
    ) -> Result<CommitExecutionResult, String> {
        let (_st, _dig, raw_json) = self
            .store
            .v31_get_commit_candidate(candidate_id)?
            .ok_or_else(|| "CANDIDATE_NOT_FOUND".to_string())?;
        let cand: CommitCandidate = serde_json::from_str(&raw_json).map_err(|e| e.to_string())?;
        let res = match reconcile_commit_after_disconnect(
            &self.store,
            request_id,
            &cand.candidate_fingerprint,
        ) {
            Some(commit_hash) => CommitExecutionResult {
                ok: true,
                status: CodePreservationStatus::Committed,
                deduplicated: true,
                commit_hash: commit_hash.clone(),
                error_code: None,
                message: format!("Đã đối soát commit sau mất kết nối: {}", commit_hash),
            },
            None => CommitExecutionResult {
                ok: false,
                status: CodePreservationStatus::LostAck,
                deduplicated: false,
                commit_hash: String::new(),
                error_code: Some("COMMIT_NOT_FOUND".into()),
                message: "Chưa tìm thấy bản ghi commit trong sổ cái cho request này.".into(),
            },
        };
        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot
                .v31
                .code_preservation
                .insert(cand.workflow_id.clone(), res.status);
            if res.ok && !res.commit_hash.is_empty() {
                if let Some(ent) = g.snapshot.v31.commit_candidates.get_mut(&cand.workflow_id) {
                    ent.status = "committed".into();
                    ent.last_commit_hash = res.commit_hash.clone();
                }
                let _ = self
                    .store
                    .v31_update_commit_candidate_status(candidate_id, "committed");
            }
        }
        self.emit();
        Ok(res)
    }
}

/// Shared Auto Mode evaluator invoked both by live `OrchestrationRuntimeCtx::step_next_orchestration_internal`
/// and by `RuntimeManager::v31_evaluate_auto_mode` (eliminating duplicate Auto Mode state paths!).
pub(super) fn v31_evaluate_auto_mode_locked(
    g: &mut super::RuntimeInner,
    workflow_id: &str,
    metrics: Option<AttemptMetrics>,
    pc_online: bool,
    recovery_connected: bool,
    step_status: &str,
) -> AutoModeOutcome {
    let cancelled = g
        .orchestration
        .task(workflow_id)
        .is_some_and(|t| t.state == TaskState::Cancelled);
    if let Some(curr) = metrics {
        let prev = g.snapshot.v31.attempt_metrics.get(workflow_id).cloned();
        let fps = g
            .snapshot
            .v31
            .failed_fingerprints
            .entry(workflow_id.to_string())
            .or_default();
        let progressed = evaluate_substantive_progress(prev.as_ref(), &curr, fps);
        if progressed {
            g.snapshot.v31.no_progress_counts.insert(workflow_id.to_string(), 0);
        } else if curr.tests_failed > 0 {
            fps.push(format!("{}|{}", curr.tree_sha, curr.error_code));
            let c = g
                .snapshot
                .v31
                .no_progress_counts
                .entry(workflow_id.to_string())
                .or_insert(0);
            *c += 1;
        }
        g.snapshot
            .v31
            .attempt_metrics
            .insert(workflow_id.to_string(), curr);
    }
    let no_prog = *g
        .snapshot
        .v31
        .no_progress_counts
        .get(workflow_id)
        .unwrap_or(&0);
    let has_conflict = g
        .snapshot
        .v31
        .locks
        .locks
        .values()
        .any(|l| l.workflow_id != workflow_id);
    let pending_kind = g
        .snapshot
        .v31
        .pending_requests
        .iter()
        .find(|p| p.workflow_id == workflow_id && p.blocking)
        .map(|p| p.req.kind.clone());
    let has_defects = g
        .snapshot
        .v31
        .open_defects
        .iter()
        .any(|d| d.workflow_id == workflow_id);
    let outcome = classify_auto_mode_step(
        cancelled,
        pc_online,
        recovery_connected,
        no_prog,
        has_conflict,
        pending_kind.as_deref(),
        step_status,
        has_defects,
    );
    g.snapshot
        .v31
        .last_auto_outcome
        .insert(workflow_id.to_string(), outcome.clone());
    if let Some(cp) = g.snapshot.v31.checkpoints.get_mut(workflow_id) {
        cp.no_progress_count = no_prog;
        if let Some(fps) = g.snapshot.v31.failed_fingerprints.get(workflow_id) {
            cp.failed_fingerprints = fps.clone();
        }
        cp.updated_at = Utc::now().to_rfc3339();
    }
    outcome
}

/// Computes a deterministic digest of currently active, non-expired grants and rejections for `task_id`.
/// Expired grants (`!g.is_valid_at(now_ms)`) are excluded so TTL expiry cleanly invalidates the digest.
pub(super) fn active_grants_digest_for_task_locked(
    g: &super::RuntimeInner,
    task_id: &str,
    now_ms: i64,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    for gr in &g.snapshot.v31.grants {
        if gr.workflow_id == task_id
            && matches!(gr.status, GrantStatus::Active)
            && gr.expires_at_ms > now_ms
        {
            let mut scope = gr.file_scope.clone();
            scope.sort();
            let mut ops = gr.allowed_operations.clone();
            ops.sort();
            parts.push(format!("v31:{}:{}:{}", gr.grant_id, ops.join(","), scope.join(",")));
        }
    }
    for ap in g.governance.snapshot().approvals {
        if ap.task_id == task_id && ap.status == crate::governance::ApprovalStatus::Approved {
            parts.push(format!("gov:{}:{}", ap.approval_id, ap.action_kind));
        }
    }
    if let Some(d_arc) = g.task_dynamic_grants.get(task_id) {
        if let Ok(dg) = d_arc.lock() {
            let mut ep = dg.extra_approved_write_paths.clone();
            ep.sort();
            let mut cmds: Vec<String> = dg
                .approved_command_patterns
                .iter()
                .map(|c| c.normalized_command.clone())
                .collect();
            cmds.sort();
            let mut dels = dg.approved_delete_paths.clone();
            dels.sort();
            if !ep.is_empty() || !cmds.is_empty() || !dels.is_empty() {
                parts.push(format!("dyn:w={}|c={}|d={}", ep.join(","), cmds.join(","), dels.join(",")));
            }
        }
    }
    if let Some(rp) = g.snapshot.streamlined.rejected_permissions.get(task_id) {
        parts.push(format!("rej:{}", rp.rejected_items_summary.trim()));
    }
    parts.sort();
    let hex = crate::orchestration::workspace::sha256_bytes(parts.join(";").as_bytes());
    hex.chars().take(16).collect()
}

/// Builds and records a structured, durable `ResumeCheckpoint` + deduplicated `CodexProposalRecord`
/// inside `g` when a step deterministically halts (external incompatibility, explicit `BLOCKED`,
/// missing verification verdict, or `no_progress >= 3`). Caller MUST persist the returned values
/// outside `self.inner.lock()`!
pub(super) fn v31_record_step_blocker_checkpoint_locked(
    g: &mut super::RuntimeInner,
    task_id: &str,
    op_id: &str,
    op_kind: crate::orchestration::OperationKind,
    diag: &StructuredBlockerDiagnosis,
    tree_sha: &str,
    probe_summary: &str,
    halted_immediately: bool,
) -> (ResumeCheckpoint, CodexProposalRecord) {
    let now = Utc::now();
    let now_ms = now.timestamp_millis();
    let now_iso = now.to_rfc3339();
    let plan_version = g
        .snapshot
        .v31
        .plan_versions
        .get(task_id)
        .and_then(|v| v.last())
        .map(|p| p.version)
        .unwrap_or(1);
    let grants_digest = active_grants_digest_for_task_locked(g, task_id, now_ms);
    let probe_digest = crate::orchestration::workspace::sha256_bytes(probe_summary.trim().as_bytes())
        .chars()
        .take(16)
        .collect::<String>();
    let op_family = if op_kind == crate::orchestration::OperationKind::IndependentVerification {
        "verify"
    } else if op_kind == crate::orchestration::OperationKind::SurveyOrResearch {
        "survey"
    } else {
        "exec"
    };
    let cond_fp = compute_blocker_condition_fingerprint(
        task_id,
        op_family,
        diag.category,
        &diag.canonical_error_code,
        tree_sha,
        &grants_digest,
        &diag.canonical_error_code,
        plan_version,
    );
    let completed_parts: Vec<String> = g
        .orchestration
        .operations
        .iter()
        .filter(|o| {
            o.task_id == task_id
                && o.operation_id != op_id
                && o.state == crate::orchestration::OperationState::Completed
        })
        .map(|o| o.operation_id.clone())
        .collect();
    let no_prog = *g.snapshot.v31.no_progress_counts.get(task_id).unwrap_or(&0);
    let mut fps = g
        .snapshot
        .v31
        .failed_fingerprints
        .get(task_id)
        .cloned()
        .unwrap_or_default();
    if !fps.contains(&cond_fp) {
        fps.push(cond_fp.clone());
    }
    g.snapshot
        .v31
        .failed_fingerprints
        .insert(task_id.to_string(), fps.clone());

    let cp = ResumeCheckpoint {
        workflow_id: task_id.to_string(),
        stage_id: format!("STG-{}-01", task_id),
        step_id: op_id.to_string(),
        operation_id: op_id.to_string(),
        attempt_no: no_prog.max(1),
        recovery_session_id: g
            .snapshot
            .v31
            .checkpoints
            .get(task_id)
            .map(|c| c.recovery_session_id.clone())
            .unwrap_or_default(),
        completed_parts,
        saved_at_ms: now_ms,
        blocker_category: Some(diag.category),
        condition_fingerprint: cond_fp.clone(),
        canonical_error_code: diag.canonical_error_code.clone(),
        no_progress_count: no_prog,
        failed_fingerprints: fps,
        pending_continuation_op_id: op_id.to_string(),
        pending_continuation_kind: op_kind.as_str().to_string(),
        last_probe_digest: probe_digest,
        last_probe_summary: probe_summary.trim().to_string(),
        cause_vi: diag.cause_vi.clone(),
        evidence_vi: diag.evidence_vi.clone(),
        impact_vi: diag.impact_vi.clone(),
        recommendation_vi: diag.recommendation_vi.clone(),
        required_decision_or_perm_vi: diag.required_decision_or_perm_vi.clone(),
        resume_condition_vi: diag.resume_condition_vi.clone(),
        halted_immediately,
        updated_at: now_iso,
    };
    g.snapshot
        .v31
        .checkpoints
        .insert(task_id.to_string(), cp.clone());
    g.snapshot
        .v31
        .business_status
        .insert(task_id.to_string(), BusinessStatus::WaitingAction);

    // Deduplicate active CodexProposalRecord by `(workflow_id, category)` so unchanged blockers
    // never spam duplicate proposal records!
    let existing_prop_id = g
        .snapshot
        .v31
        .codex_proposals
        .iter()
        .find(|p| {
            p.workflow_id == task_id
                && p.category == diag.category
                && (p.status == "pending" || p.status == "needs_survey")
        })
        .map(|p| p.proposal_id.clone());
    let prop = CodexProposalRecord {
        proposal_id: existing_prop_id.unwrap_or_else(|| {
            format!("PROP-{}", &Uuid::new_v4().simple().to_string()[..8].to_uppercase())
        }),
        workflow_id: task_id.to_string(),
        stage_id: cp.stage_id.clone(),
        step_id: op_id.to_string(),
        category: diag.category,
        is_hypothesis: diag.is_hypothesis,
        root_cause_or_hypothesis: diag.cause_vi.clone(),
        recommended_option: diag.recommendation_vi.clone(),
        rationale: if !diag.proposed_diagnostic_check_vi.is_empty() {
            diag.proposed_diagnostic_check_vi.clone()
        } else {
            diag.impact_vi.clone()
        },
        recommended_agent: if diag.category == BlockerCategory::Unknown {
            "Codex (Khảo sát chỉ đọc)".to_string()
        } else if diag.category == BlockerCategory::ExternalServiceIncompatible {
            "Chờ dịch vụ ngoài / điều chỉnh kế hoạch".to_string()
        } else {
            "Bridge Runtime".to_string()
        },
        required_permissions: if diag.required_decision_or_perm_vi.trim().is_empty() {
            Vec::new()
        } else {
            vec![diag.required_decision_or_perm_vi.clone()]
        },
        proposed_files: Vec::new(),
        impact: diag.impact_vi.clone(),
        expected_outcome: if !diag.missing_data_vi.is_empty() {
            format!("Cần bổ sung: {}", diag.missing_data_vi)
        } else {
            "Tiếp tục đúng bước chưa hoàn tất sau khi điều kiện thay đổi.".to_string()
        },
        resume_condition: diag.resume_condition_vi.clone(),
        product_options: Vec::new(),
        selected_option_id: String::new(),
        status: if diag.category == BlockerCategory::Unknown {
            "needs_survey".to_string()
        } else {
            "pending".to_string()
        },
        created_at_ms: now_ms,
        updated_at_ms: now_ms,
    };
    g.snapshot.v31.codex_proposals.retain(|p| {
        !(p.proposal_id == prop.proposal_id
            || (p.workflow_id == task_id
                && p.category == diag.category
                && (p.status == "pending" || p.status == "needs_survey")))
    });
    g.snapshot.v31.codex_proposals.insert(0, prop.clone());
    (cp, prop)
}

/// Result returned by `v31_recheck_blocker_condition_and_resume`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConditionRecheckResult {
    pub resumed: bool,
    pub dispatched_op_id: Option<String>,
    pub message_vi: String,
    pub new_category: Option<BlockerCategory>,
    pub new_fingerprint: String,
}

impl RuntimeManager {
    /// Rechecks external/workspace/grant conditions for a blocked task WITHOUT burning agent loops
    /// while conditions remain unchanged.
    /// - When still blocked: updates `ResumeCheckpoint` in-place, persists to SQLite, dispatches 0 turns.
    /// - When condition resolved: preserves `completed_parts` intact, requeues strictly
    ///   `pending_continuation_op_id`, and dispatches only if allowed by control state & `spawn_live_turn`.
    pub fn v31_recheck_blocker_condition_and_resume(
        self: &Arc<Self>,
        task_id: &str,
        probe_override: Option<String>,
        spawn_live_turn: bool,
    ) -> Result<ConditionRecheckResult, String> {
        // Resolve task, workspace & checkpoint snapshot without holding lock across disk/probe I/O.
        let (tid, ws_path, targets, cp_opt, manual_pause, ctrl_state, has_unknown) = {
            let g = self.inner.lock().unwrap();
            let tid = if task_id.trim().is_empty() {
                g.orchestration.control.active_task_id.clone()
            } else {
                task_id.trim().to_string()
            };
            let task = g
                .orchestration
                .task(&tid)
                .cloned()
                .ok_or_else(|| format!("Không tìm thấy bước '{}'.", tid))?;
            let cp = g.snapshot.v31.checkpoints.get(&tid).cloned();
            let unknown = g.orchestration.operations.iter().any(|o| {
                o.task_id == tid
                    && (o.state == crate::orchestration::OperationState::Unknown
                        || (o.state == crate::orchestration::OperationState::Interrupting
                            && !o.stop_confirmed))
            });
            (
                tid,
                task.workspace_path,
                task.target_paths,
                cp,
                g.orchestration.control.manual_pause_active,
                g.orchestration.control.control_state,
                unknown,
            )
        };

        if has_unknown {
            return Ok(ConditionRecheckResult {
                resumed: false,
                dispatched_op_id: None,
                message_vi:
                    "Bước đang có lượt Unknown chưa xác nhận dừng — cần đối soát trước khi kiểm tra lại điều kiện."
                        .to_string(),
                new_category: Some(BlockerCategory::Disconnected),
                new_fingerprint: cp_opt
                    .as_ref()
                    .map(|c| c.condition_fingerprint.clone())
                    .unwrap_or_default(),
            });
        }
        if matches!(
            ctrl_state,
            crate::orchestration::OrchestrationControlState::Cancelled
                | crate::orchestration::OrchestrationControlState::CancelRequested
        ) {
            return Ok(ConditionRecheckResult {
                resumed: false,
                dispatched_op_id: None,
                message_vi: "Quy trình đã hủy — không tự tiếp tục bước bị chặn.".to_string(),
                new_category: Some(BlockerCategory::Cancelled),
                new_fingerprint: cp_opt
                    .as_ref()
                    .map(|c| c.condition_fingerprint.clone())
                    .unwrap_or_default(),
            });
        }

        // Compute live target file SHA-256 manifest outside lock!
        let live_tree_sha = if targets.is_empty() {
            String::new()
        } else {
            super::compute_target_files_digest_manifest(&ws_path, &targets)
                .ok()
                .and_then(|m| serde_json::to_string(&m).ok())
                .unwrap_or_default()
        };

        // Call optional test/runtime probe hook outside lock!
        let probe_text = if let Some(ov) = probe_override {
            ov
        } else {
            #[cfg(test)]
            {
                if let Some(probe_fn) = self.test_condition_probe_fn.lock().unwrap().clone() {
                    probe_fn(&tid, &ws_path)
                } else {
                    String::new()
                }
            }
            #[cfg(not(test))]
            {
                // V4.0 §9: Perform a real lightweight read-only host condition probe instead of returning `""`!
                let (live_head, live_dirty) =
                    crate::runtime::v4_router::probe_live_git_repo_state(&ws_path);
                let ws_ok = std::path::Path::new(&ws_path).is_dir();
                let mut probe_parts = Vec::new();
                probe_parts.push(format!("workspace_ok={}", ws_ok));
                if !live_head.is_empty() {
                    probe_parts.push(format!("head={}", &live_head[..live_head.len().min(12)]));
                }
                probe_parts.push(format!("dirty_count={}", live_dirty.len()));
                let any_target_exists = targets.iter().any(|p| {
                    let cand = std::path::Path::new(&ws_path).join(p);
                    cand.exists()
                });
                probe_parts.push(format!("target_accessible={}", any_target_exists));
                probe_parts.push(format!("checked_at_ms={}", Utc::now().timestamp_millis()));
                probe_parts.join(" ")
            }
        };

        let now = Utc::now();
        let now_ms = now.timestamp_millis();
        let now_iso = now.to_rfc3339();
        let probe_low = probe_text.to_lowercase();
        let probe_has_401_only = (probe_low.contains("401") || probe_low.contains("unauthorized"))
            && !probe_low.contains("session_valid\":true")
            && !probe_low.contains("session_valid\": true")
            && !probe_low.contains("verdict: pass")
            && !probe_low.contains("verdict: approve");
        let probe_reports_blocker =
            crate::orchestration::plan::response_reports_explicit_blocker(&probe_text).is_some()
                || has_explicit_remote_operation_rejection(&probe_low)
                || has_transient_network_signal(&probe_low)
                || (contains_http_status(&probe_low, "404") && !probe_low.contains("resolved"))
                || probe_has_401_only;

        let (
            persist_cp,
            delete_cp_tid,
            task_to_save,
            op_to_save,
            ctrl_to_save,
            result,
        ) = {
            let mut g = self.inner.lock().unwrap();
            let Some(cp) = g.snapshot.v31.checkpoints.get(&tid).cloned() else {
                return Ok(ConditionRecheckResult {
                    resumed: false,
                    dispatched_op_id: None,
                    message_vi: "Không có điểm dừng điều kiện nào đang chờ kiểm tra lại."
                        .to_string(),
                    new_category: None,
                    new_fingerprint: String::new(),
                });
            };

            let has_rejected_perm = g
                .snapshot
                .streamlined
                .rejected_permissions
                .contains_key(&tid);
            let grants_digest = active_grants_digest_for_task_locked(&g, &tid, now_ms);
            let plan_version = g
                .snapshot
                .v31
                .plan_versions
                .get(&tid)
                .and_then(|v| v.last())
                .map(|p| p.version)
                .unwrap_or(1);
            let probe_digest = if probe_text.trim().is_empty() {
                cp.last_probe_digest.clone()
            } else {
                crate::orchestration::workspace::sha256_bytes(probe_text.trim().as_bytes())
                    .chars()
                    .take(16)
                    .collect()
            };

            // Respect rejected permissions strictly: never silently clear & resume without new approval!
            let now_ms_cp = now.timestamp_millis();
            let active_del_active = g
                .v4
                .active_delegation_for_task(&tid, now_ms_cp)
                .is_some();
            if active_del_active && cp.blocker_category == Some(BlockerCategory::WaitingPermission) && !has_rejected_perm {
                // Delegation active and user has NOT rejected permission -> Sol broker handles it cleanly
            }
            if has_rejected_perm && cp.blocker_category == Some(BlockerCategory::WaitingPermission) {
                let mut upd = cp.clone();
                upd.last_probe_summary = if probe_text.trim().is_empty() {
                    "Quyền đã bị người dùng từ chối — không tự động hỏi lại hoặc tiếp tục."
                        .to_string()
                } else {
                    probe_text.trim().to_string()
                };
                upd.updated_at = now_iso;
                g.snapshot.v31.checkpoints.insert(tid.clone(), upd.clone());
                return Ok(ConditionRecheckResult {
                    resumed: false,
                    dispatched_op_id: None,
                    message_vi: upd.last_probe_summary.clone(),
                    new_category: Some(BlockerCategory::WaitingPermission),
                    new_fingerprint: upd.condition_fingerprint.clone(),
                });
            }

            // If probe returned a blocker OR no new probe/digest/grant evidence arrived: stay parked!
            let recomputed_fp = compute_blocker_condition_fingerprint(
                &tid,
                match cp.pending_continuation_kind.as_str() {
                    "independent_verification" => "verify",
                    "survey_or_research" => "survey",
                    _ => "exec",
                },
                cp.blocker_category.unwrap_or(BlockerCategory::Unknown),
                &cp.canonical_error_code,
                &live_tree_sha,
                &grants_digest,
                &cp.canonical_error_code,
                plan_version,
            );
            let nothing_changed = probe_text.trim().is_empty()
                && probe_digest == cp.last_probe_digest
                && recomputed_fp == cp.condition_fingerprint;

            if probe_reports_blocker || nothing_changed {
                let diag = if !probe_text.trim().is_empty() {
                    diagnose_blocker_structured(
                        &probe_text,
                        false,
                        false,
                        false,
                        false,
                        false,
                        probe_has_401_only,
                        false,
                    )
                } else {
                    StructuredBlockerDiagnosis {
                        category: cp.blocker_category.unwrap_or(BlockerCategory::Unknown),
                        is_hypothesis: cp.blocker_category == Some(BlockerCategory::Unknown),
                        canonical_error_code: cp.canonical_error_code.clone(),
                        cause_vi: cp.cause_vi.clone(),
                        evidence_vi: cp.evidence_vi.clone(),
                        impact_vi: cp.impact_vi.clone(),
                        recommendation_vi: cp.recommendation_vi.clone(),
                        required_decision_or_perm_vi: cp.required_decision_or_perm_vi.clone(),
                        resume_condition_vi: cp.resume_condition_vi.clone(),
                        proposed_diagnostic_check_vi: String::new(),
                        missing_data_vi: String::new(),
                        deterministic_stop: true,
                    }
                };
                let new_fp = compute_blocker_condition_fingerprint(
                    &tid,
                    match cp.pending_continuation_kind.as_str() {
                        "independent_verification" => "verify",
                        "survey_or_research" => "survey",
                        _ => "exec",
                    },
                    diag.category,
                    &diag.canonical_error_code,
                    &live_tree_sha,
                    &grants_digest,
                    &diag.canonical_error_code,
                    plan_version,
                );
                let mut upd = cp.clone();
                upd.blocker_category = Some(diag.category);
                upd.condition_fingerprint = new_fp.clone();
                upd.canonical_error_code = diag.canonical_error_code.clone();
                upd.last_probe_digest = probe_digest;
                upd.last_probe_summary = if probe_text.trim().is_empty() {
                    "Điều kiện chưa thay đổi — giữ nguyên điểm dừng (0 lượt agent mới)."
                        .to_string()
                } else {
                    format!("Kiểm tra lại: {}", diag.evidence_vi)
                };
                upd.cause_vi = diag.cause_vi.clone();
                upd.evidence_vi = diag.evidence_vi.clone();
                upd.impact_vi = diag.impact_vi.clone();
                upd.recommendation_vi = diag.recommendation_vi.clone();
                upd.required_decision_or_perm_vi = diag.required_decision_or_perm_vi.clone();
                upd.resume_condition_vi = diag.resume_condition_vi.clone();
                upd.updated_at = now_iso;
                g.snapshot.v31.checkpoints.insert(tid.clone(), upd.clone());
                let msg = if probe_has_401_only {
                    "Kiểm tra lại nhận HTTP 401 — chỉ chứng minh endpoint tồn tại và yêu cầu đăng nhập, chưa phải xác thực thành công. Giữ nguyên điểm dừng.".to_string()
                } else if nothing_changed {
                    "Điều kiện chặn chưa thay đổi — cập nhật tại chỗ, không gọi lặp agent."
                        .to_string()
                } else {
                    format!("Điều kiện vẫn đang chặn ({}). Đã cập nhật tại chỗ.", diag.cause_vi)
                };
                g.sync_orchestration_snapshot();
                (
                    Some(upd),
                    None,
                    None,
                    None,
                    None,
                    ConditionRecheckResult {
                        resumed: false,
                        dispatched_op_id: None,
                        message_vi: msg,
                        new_category: Some(diag.category),
                        new_fingerprint: new_fp,
                    },
                )
            } else {
                // Condition genuinely changed / resolved! Preserve `completed_parts` and requeue
                // strictly `pending_continuation_op_id`!
                let cont_id = if !cp.pending_continuation_op_id.is_empty() {
                    cp.pending_continuation_op_id.clone()
                } else {
                    cp.operation_id.clone()
                };
                let is_upstream_completed_part = cp.completed_parts.iter().any(|p| p == &cont_id);
                let op_saved = if let Some(op_m) = g.orchestration.operation_mut(&cont_id) {
                    if !is_upstream_completed_part
                        && op_m.state != crate::orchestration::OperationState::Unknown
                    {
                        op_m.state = crate::orchestration::OperationState::Queued;
                        op_m.waiting_reason = None;
                        op_m.blocker_reason.clear();
                        let completed_note = if cp.completed_parts.is_empty() {
                            "không có".to_string()
                        } else {
                            cp.completed_parts.join(", ")
                        };
                        let probe_note = if probe_text.trim().is_empty() {
                            "Tệp nguồn/quyền đã thay đổi".to_string()
                        } else {
                            probe_text.trim().to_string()
                        };
                        let marker = format!(
                            "[CẬP NHẬT ĐIỀU KIỆN ĐÃ THAY ĐỔI]: {}. Chỉ tiếp tục phần chưa hoàn tất (KHÔNG chạy lại các phần đã hoàn thành: [{}]).",
                            probe_note, completed_note
                        );
                        if !op_m.step_objective.contains("[CẬP NHẬT ĐIỀU KIỆN ĐÃ THAY ĐỔI]") {
                            op_m.step_objective = format!("{}\n{}", op_m.step_objective.trim(), marker);
                        }
                        op_m.updated_at = now_iso.clone();
                        Some(op_m.clone())
                    } else {
                        None
                    }
                } else {
                    None
                };
                let task_saved = if let Some(t_m) = g.orchestration.task_mut(&tid) {
                    if matches!(
                        t_m.state,
                        crate::orchestration::TaskState::Blocked
                            | crate::orchestration::TaskState::Failed
                    ) {
                        t_m.state = crate::orchestration::TaskState::InProgress;
                    }
                    t_m.blocker_reason.clear();
                    t_m.reassessment_required = false;
                    t_m.reassessment_completed = true;
                    t_m.updated_at = now_iso.clone();
                    Some(t_m.clone())
                } else {
                    None
                };
                g.snapshot.v31.checkpoints.remove(&tid);
                g.snapshot.v31.no_progress_counts.insert(tid.clone(), 0);
                g.snapshot.v31.business_status.insert(
                    tid.clone(),
                    if manual_pause {
                        BusinessStatus::WaitingAction
                    } else {
                        BusinessStatus::Running
                    },
                );
                let ctrl_saved = if !manual_pause
                    && !matches!(
                        ctrl_state,
                        crate::orchestration::OrchestrationControlState::Paused
                            | crate::orchestration::OrchestrationControlState::PauseRequested
                    )
                {
                    g.orchestration.control.active_task_id = tid.clone();
                    g.orchestration.control.control_state =
                        crate::orchestration::OrchestrationControlState::Idle;
                    g.orchestration.control.last_feedback =
                        "Điều kiện đã thay đổi — sẵn sàng tiếp tục đúng phần chưa hoàn tất."
                            .to_string();
                    g.orchestration.control.updated_at = now_iso;
                    Some(g.orchestration.control.clone())
                } else {
                    None
                };
                g.sync_orchestration_snapshot();
                (
                    None,
                    Some(tid.clone()),
                    task_saved,
                    op_saved,
                    ctrl_saved,
                    ConditionRecheckResult {
                        resumed: true,
                        dispatched_op_id: None,
                        message_vi:
                            "Điều kiện đã thay đổi — đã mở khóa đúng bước chưa hoàn tất (giữ nguyên các phần đã xong)."
                                .to_string(),
                        new_category: None,
                        new_fingerprint: probe_digest,
                    },
                )
            }
        };

        if let Some(ref cp) = persist_cp {
            let _ = self.store.upsert_v31_blocker_checkpoint(cp);
        }
        if let Some(ref del_tid) = delete_cp_tid {
            let _ = self.store.delete_v31_blocker_checkpoint(del_tid);
        }
        if let Some(ref t) = task_to_save {
            let _ = self.store.upsert_orchestrated_task(t);
        }
        if let Some(ref o) = op_to_save {
            let _ = self.store.upsert_orchestration_operation(o);
        }
        if let Some(ref c) = ctrl_to_save {
            let _ = self.store.save_orchestration_control(c);
        }

        let mut final_res = result;
        if final_res.resumed
            && spawn_live_turn
            && !manual_pause
            && !ctrl_state.blocks_new_dispatch()
        {
            if let Ok(dispatched) = self.step_next_orchestration(&ws_path) {
                final_res.dispatched_op_id = Some(dispatched);
            }
        }
        self.emit();
        Ok(final_res)
    }
}

/// Single authoritative 14-state Flowcard & 7-question plain-Vietnamese projection (Sections 4 & 5).
/// Used identically by Windows PC Slint UI (`main.rs`) and Mobile SwiftUI (`dto.rs`) so Mobile
/// NEVER maintains conflicting workflow state logic!
pub fn project_flowcard_view(
    snap: &RuntimeSnapshot,
    workflow_id: &str,
    step_id: &str,
) -> FlowcardViewProjection {
    let task_opt = snap
        .orchestration
        .tasks
        .iter()
        .find(|t| t.task_id == workflow_id);
    let task_ops: Vec<&crate::orchestration::RuntimeOperation> = snap
        .orchestration
        .operations
        .iter()
        .filter(|o| o.task_id == workflow_id)
        .collect();
    let step_op_opt = if !step_id.is_empty() {
        task_ops
            .iter()
            .copied()
            .find(|o| o.operation_id == step_id)
            .or_else(|| {
                task_ops
                    .iter()
                    .rev()
                    .copied()
                    .find(|o| o.state != crate::orchestration::OperationState::Cancelled)
            })
            .or_else(|| task_ops.last().copied())
    } else {
        task_ops
            .iter()
            .rev()
            .copied()
            .find(|o| o.state != crate::orchestration::OperationState::Cancelled)
            .or_else(|| task_ops.last().copied())
    };
    let eff_step_id = step_op_opt
        .map(|o| o.operation_id.as_str())
        .unwrap_or(if step_id.is_empty() { "step-active" } else { step_id });
    let step_title = step_op_opt
        .map(|o| o.kind.short_label().to_string())
        .or_else(|| task_opt.map(|t| t.title.clone()))
        .unwrap_or_else(|| "Bước hiện tại".to_string());
    let task_op_ids: BTreeSet<&str> = task_ops.iter().map(|o| o.operation_id.as_str()).collect();
    let turn_count = snap
        .orchestration
        .attempts
        .iter()
        .filter(|a| {
            task_op_ids.contains(a.operation_id.as_str())
                && (step_op_opt.is_none() || a.operation_id == eff_step_id)
        })
        .count() as u32;
    let stage_rec = snap
        .v31
        .stages
        .iter()
        .find(|s| s.workflow_id == workflow_id)
        .cloned();
    let stage_id = stage_rec
        .as_ref()
        .map(|s| s.stage_id.clone())
        .unwrap_or_else(|| format!("STG-{}-01", workflow_id));
    let stage_title = stage_rec
        .as_ref()
        .map(|s| s.title.clone())
        .unwrap_or_else(|| "Giai đoạn 1 · Triển khai & Kiểm chứng".to_string());

    let pending_perm = snap.v31.permission_requests.iter().find(|p| {
        p.workflow_id == workflow_id
            && (p.status == "pending" || p.status == "needs_info")
            && (step_id.is_empty() || p.step_id == eff_step_id || p.step_id == step_id)
    });
    let active_proposal = snap.v31.codex_proposals.iter().find(|p| {
        p.workflow_id == workflow_id
            && (p.status == "pending" || p.status == "needs_survey")
            && (step_id.is_empty() || p.step_id == eff_step_id || p.step_id == step_id)
    });
    let active_rec = snap.v31.recovery_sessions.iter().find(|r| {
        r.workflow_id == workflow_id
            && (step_id.is_empty() || r.step_id == eff_step_id || r.step_id == step_id)
    });
    let step_evs: Vec<&EvidenceLedgerRecord> = snap
        .v31
        .evidence_ledger
        .iter()
        .filter(|e| e.workflow_id == workflow_id)
        .collect();
    let open_defs: Vec<&V31OpenDefectItem> = snap
        .v31
        .open_defects
        .iter()
        .filter(|d| d.workflow_id == workflow_id)
        .collect();
    let latest_qrep = snap
        .v31
        .quality_reports
        .iter()
        .find(|r| r.workflow_id == workflow_id);

    let has_invalidated_ev = step_evs
        .iter()
        .any(|e| snap.v31.explicitly_invalidated_evidence.contains(&e.evidence_id))
        || latest_qrep.is_some_and(|r| r.needs_reverify)
        || snap.v31.business_status.get(workflow_id).copied()
            == Some(BusinessStatus::NeedsReverify);
    let plan_ver_now = snap.v31.current_plan_version(workflow_id);
    let accepted_plan_ver = snap
        .v31
        .latest_acceptance(workflow_id)
        .map(|a| a.plan_version)
        .unwrap_or_else(|| {
            if task_opt.is_some_and(|t| t.user_accepted) && plan_ver_now <= 1 {
                1
            } else {
                0
            }
        });
    let plan_version_unaccepted = plan_ver_now > 1 && accepted_plan_ver < plan_ver_now;
    let has_interrupted_rec = active_rec.is_some_and(|r| r.status == "interrupted")
        || snap
            .v31
            .locks
            .locks
            .values()
            .any(|l| {
                l.workflow_id == workflow_id
                    && l.status == crate::orchestration::v31_hardening::WorkspaceLockStatus::Interrupted
            });

    let task_state = task_opt.map(|t| t.state).unwrap_or(TaskState::Draft);
    let op_state = step_op_opt.map(|o| o.state);
    let user_accepted = task_opt.is_some_and(|t| t.user_accepted);
    let tech_accepted = task_opt.is_some_and(|t| t.technical_accepted);
    let needs_reassess = task_opt.is_some_and(|t| t.reassessment_required);
    let blocker_text = task_opt
        .map(|t| t.blocker_reason.trim().to_string())
        .unwrap_or_default();

    // Canonical 14-state derivation (strict priority — NEVER show green Completed or stale Cancelled
    // when the workflow is Blocked, requires Codex diagnosis, has open defects, or awaits approval!)
    let explicit_step_cancelled = !step_id.is_empty()
        && op_state == Some(crate::orchestration::OperationState::Cancelled)
        && !needs_reassess
        && task_state != TaskState::Blocked;
    let state = if task_state == TaskState::Cancelled || explicit_step_cancelled {
        FlowcardDisplayState::Cancelled
    } else if has_interrupted_rec
        || op_state == Some(crate::orchestration::OperationState::Interrupted)
    {
        FlowcardDisplayState::Disconnected
    } else if active_proposal.is_some_and(|p| p.category == BlockerCategory::ProductPolicy) {
        FlowcardDisplayState::WaitingProductDecision
    } else if let Some(prm) = pending_perm {
        if prm.required_op == "scope_expansion"
            || (prm.required_op == "write_source" && !prm.file_scope.is_empty())
        {
            FlowcardDisplayState::WaitingScopeExpansion
        } else {
            FlowcardDisplayState::WaitingPermission
        }
    } else if has_invalidated_ev {
        FlowcardDisplayState::InvalidatedEvidence
    } else if active_rec.is_some_and(|r| r.status == "running")
        || op_state == Some(crate::orchestration::OperationState::Running)
    {
        if snap.codex_mediating_permission {
            FlowcardDisplayState::Analyzing
        } else {
            FlowcardDisplayState::InProgress
        }
    } else if snap.codex_mediating_permission
        || active_proposal.is_some_and(|p| p.status == "needs_survey")
    {
        FlowcardDisplayState::Analyzing
    } else if task_state == TaskState::Failed
        || op_state == Some(crate::orchestration::OperationState::Failed)
    {
        FlowcardDisplayState::Failed
    } else if needs_reassess
        || !open_defs.is_empty()
        || task_state == TaskState::Blocked
        || op_state == Some(crate::orchestration::OperationState::Blocked)
        || active_proposal.is_some()
        || !blocker_text.is_empty()
    {
        FlowcardDisplayState::Blocked
    } else if task_state == TaskState::WaitingVerification
        || (tech_accepted && step_evs.is_empty() && !user_accepted)
    {
        FlowcardDisplayState::MissingEvidence
    } else if task_state == TaskState::WaitingTechnicalAcceptance
        || (task_state == TaskState::Accepted && !user_accepted)
        || plan_version_unaccepted
    {
        FlowcardDisplayState::WaitingAcceptance
    } else if user_accepted
        || (task_state == TaskState::Completed && blocker_text.is_empty() && open_defs.is_empty())
        || (op_state == Some(crate::orchestration::OperationState::Completed)
            && blocker_text.is_empty()
            && open_defs.is_empty()
            && !matches!(task_state, TaskState::Blocked | TaskState::Failed | TaskState::Paused))
    {
        FlowcardDisplayState::Completed
    } else {
        FlowcardDisplayState::NotStarted
    };

    let doing_summary = match state {
        FlowcardDisplayState::InProgress => active_rec
            .filter(|r| r.status == "running")
            .map(|r| format!("{} đang thực hiện: {}", r.orchestrator_agent, r.progress_summary))
            .unwrap_or_else(|| format!("Đang thực hiện bước '{}'.", step_title)),
        FlowcardDisplayState::Analyzing => {
            "Codex đang phân tích nguyên nhân thực tế và đối chiếu bằng chứng trước khi đề xuất bước tiếp theo.".to_string()
        }
        FlowcardDisplayState::Completed => format!("Đã hoàn tất bước '{}'.", step_title),
        FlowcardDisplayState::NotStarted => format!("Chờ bắt đầu bước '{}'.", step_title),
        _ => format!("Đang dừng tại bước '{}' ở trạng thái {}.", step_title, state.label_vi()),
    };

    let completed_ops = task_ops
        .iter()
        .filter(|o| o.state == crate::orchestration::OperationState::Completed)
        .count();
    let active_acceptance = user_accepted
        && !needs_reassess
        && !matches!(task_state, TaskState::Blocked | TaskState::Failed | TaskState::Cancelled)
        && blocker_text.is_empty();
    let achieved_summary = if completed_ops > 0 || !step_evs.is_empty() {
        format!(
            "Đã hoàn thành {}/{} lượt bước, lưu {} bằng chứng xác minh{}.",
            completed_ops,
            task_ops.len().max(1),
            step_evs.len(),
            if active_acceptance { " và đã được bạn nghiệm thu" } else { "" }
        )
    } else {
        "Chưa có lượt hoàn thành hoặc bằng chứng xác minh nào được ghi nhận.".to_string()
    };

    let missing_summary = match state {
        FlowcardDisplayState::WaitingPermission => {
            "Cần bạn xem xét và phê duyệt yêu cầu quyền có thời hạn ngay trên thẻ này.".into()
        }
        FlowcardDisplayState::WaitingScopeExpansion => {
            "Cần bạn chọn tệp được phép bổ sung vào phạm vi sửa đổi (toàn bộ hoặc một phần).".into()
        }
        FlowcardDisplayState::WaitingProductDecision => {
            "Cần bạn chọn phương án sản phẩm phù hợp để Codex chốt hướng triển khai.".into()
        }
        FlowcardDisplayState::MissingEvidence => {
            "Thiếu bằng chứng kiểm chứng độc lập cho phiên bản mã hiện tại.".into()
        }
        FlowcardDisplayState::InvalidatedEvidence => {
            "Mã nguồn đã thay đổi sau lần kiểm chứng trước nên bằng chứng cũ không còn hiệu lực.".into()
        }
        FlowcardDisplayState::WaitingAcceptance => {
            "Đã đủ điều kiện kỹ thuật — còn chờ bạn xem bằng chứng và xác nhận nghiệm thu.".into()
        }
        FlowcardDisplayState::Completed => "Không còn điều kiện bắt buộc nào bị thiếu.".into(),
        _ => {
            if !blocker_text.is_empty() {
                blocker_text.clone()
            } else {
                "Cần hoàn tất bước hiện tại và thu đủ bằng chứng xác minh.".into()
            }
        }
    };

    let problem_summary = if let Some(prop) = active_proposal {
        format!(
            "{}: {}",
            prop.category.label_vi(),
            prop.root_cause_or_hypothesis
        )
    } else if !open_defs.is_empty() {
        format!(
            "Còn {} lỗi đang mở: {}",
            open_defs.len(),
            open_defs
                .iter()
                .take(2)
                .map(|d| d.defect.message.as_str())
                .collect::<Vec<_>>()
                .join("; ")
        )
    } else if let Some(prm) = pending_perm {
        prm.reason.clone()
    } else if !blocker_text.is_empty() {
        blocker_text.clone()
    } else {
        "Không có sự cố nghiêm trọng được ghi nhận.".to_string()
    };

    let impact_summary = if let Some(prop) = active_proposal {
        prop.impact.clone()
    } else if let Some(prm) = pending_perm {
        prm.impact_if_denied.clone()
    } else if !open_defs.is_empty() {
        "Chặn hoàn tất bước và chặn commit cho đến khi khắc phục và kiểm chứng lại.".to_string()
    } else if has_interrupted_rec {
        "Khóa ghi workspace đang được giữ để tránh ghi đè trước khi đối soát phiên cũ.".to_string()
    } else {
        "Các quy trình độc lập khác không bị ảnh hưởng.".to_string()
    };

    let codex_proposal_summary = if let Some(prop) = active_proposal {
        format!(
            "{} (Khuyến nghị: {} · Agent: {})",
            prop.recommended_option, prop.rationale, prop.recommended_agent
        )
    } else if let Some(prm) = pending_perm {
        format!(
            "Cấp quyền cho {} ({} phút) để thực hiện: {}",
            prm.orchestrator_agent, prm.ttl_minutes, prm.work_description
        )
    } else if let Some(qr) = latest_qrep.filter(|r| !r.proposed_plan_summary.is_empty()) {
        qr.proposed_plan_summary.clone()
    } else {
        match state {
            FlowcardDisplayState::Completed => {
                "Bước đã đạt. Bạn có thể bấm 'Kiểm tra lại' bất cứ lúc nào nếu muốn rà soát chất lượng/bảo mật.".into()
            }
            FlowcardDisplayState::WaitingAcceptance => {
                "Kiểm chứng đã hoàn tất. Mời bạn xem bằng chứng và bấm nghiệm thu.".into()
            }
            _ => "Codex sẵn sàng phân tích chi tiết và đề xuất phương án ngay khi có điểm chặn.".into(),
        }
    };

    let next_user_action = format!("Hành động gợi ý: {}.", state.primary_action_label_vi());

    let plan_ver = snap.v31.current_plan_version(workflow_id);
    let active_grants = snap
        .v31
        .grants
        .iter()
        .filter(|g| g.workflow_id == workflow_id && g.status == GrantStatus::Active)
        .count();
    let technical_details = format!(
        "Workflow: {} · Giai đoạn: {} · Bước: {} · Kế hoạch v{} · {} lượt · {} quyền còn hiệu lực · {} bằng chứng · {} lỗi mở",
        workflow_id,
        stage_id,
        eff_step_id,
        plan_ver,
        turn_count,
        active_grants,
        step_evs.len(),
        open_defs.len()
    );

    // Commit UI belongs strictly at Workflow level ONLY when verified/accepted, plan version accepted,
    // AND no pending permission, proposal, interrupted recovery, blocker, open defect, or invalidated evidence!
    let workflow_unblocked = !needs_reassess
        && !matches!(task_state, TaskState::Blocked | TaskState::Failed | TaskState::Cancelled)
        && blocker_text.is_empty()
        && open_defs.is_empty()
        && !has_invalidated_ev
        && !plan_version_unaccepted
        && pending_perm.is_none()
        && active_proposal.is_none()
        && !has_interrupted_rec;
    let workflow_commit_eligible = workflow_unblocked
        && (user_accepted
            || tech_accepted
            || snap.v31.commit_candidates.contains_key(workflow_id)
            || matches!(
                snap.v31.code_preservation.get(workflow_id).copied(),
                Some(
                    CodePreservationStatus::WaitingCommit
                        | CodePreservationStatus::ReviewReady
                        | CodePreservationStatus::Approved
                        | CodePreservationStatus::Committed
                        | CodePreservationStatus::LostAck
                        | CodePreservationStatus::BlockedDrift
                        | CodePreservationStatus::BlockedIndex
                )
            ));

    FlowcardViewProjection {
        workflow_id: workflow_id.to_string(),
        stage_id,
        stage_title,
        step_id: eff_step_id.to_string(),
        step_title,
        turn_count,
        state,
        state_key: state.key().to_string(),
        state_label: state.label_vi().to_string(),
        state_tone: state.tone().to_string(),
        primary_action_key: state.primary_action_key().to_string(),
        primary_action_label: state.primary_action_label_vi().to_string(),
        doing_summary,
        achieved_summary,
        missing_summary,
        problem_summary,
        impact_summary,
        codex_proposal_summary,
        next_user_action,
        technical_details,
        workflow_commit_eligible,
    }
}

/// Bounded read-only workspace file collector for ModuleFeature / EntireProject quality checks (P2-4).
fn collect_bounded_source_files(ws_root: &str, dir: &Path, out: &mut Vec<String>, cap: usize) {
    if out.len() >= cap {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let root_path = Path::new(ws_root);
    for entry in entries.flatten() {
        if out.len() >= cap {
            break;
        }
        let p = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.')
            || matches!(
                name.as_str(),
                "node_modules" | "target" | "dist" | "build" | "__pycache__" | ".git"
            )
        {
            continue;
        }
        if p.is_dir() {
            collect_bounded_source_files(ws_root, &p, out, cap);
        } else if p.is_file() {
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if matches!(
                ext.as_str(),
                "rs" | "ts" | "tsx" | "js" | "jsx" | "swift" | "slint" | "py" | "go" | "json" | "toml"
            ) {
                let rel = p
                    .strip_prefix(root_path)
                    .map(|r| r.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|_| p.to_string_lossy().replace('\\', "/"));
                if !out.iter().any(|x| x.eq_ignore_ascii_case(&rel)) {
                    out.push(rel);
                }
            }
        }
    }
}

#[cfg(test)]
mod coordinator_switch_handover_tests {
    use super::*;
    use crate::runtime::LiveMessage;

    fn make_live_msg(id: u64, slot_id: &str, sender_kind: &str, body: &str) -> LiveMessage {
        LiveMessage {
            id,
            message_uid: format!("uid-{}", id),
            native_turn_id: String::new(),
            native_item_id: String::new(),
            slot_id: slot_id.to_string(),
            sender_kind: sender_kind.to_string(),
            author: slot_id.to_string(),
            model_badge: String::new(),
            meta: String::new(),
            body: body.to_string(),
            provenance: "live".to_string(),
            status: if sender_kind == "error" { "failed" } else { "completed" }.to_string(),
            status_text: String::new(),
            streaming: false,
            seq_order: id as i64 * 10,
            created_at_ms: 1_700_000_000_000 + id as i64,
        }
    }

    #[test]
    fn coordinator_agent_normalizes_and_persists_in_sqlite() {
        let dir = std::env::temp_dir().join(format!("bridge_coord_sw_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        let db = dir.join("state.db");
        let store = crate::storage::StateStore::open_at(db).expect("open store");
        let def = store.load_app_settings().expect("load defaults");
        assert_eq!(def.coordinator_agent, "codex");

        store.set_app_setting("coordinator_agent", "CARBON").expect("set carbon");
        let loaded = store.load_app_settings().expect("reload");
        assert_eq!(loaded.coordinator_agent, "carbon");

        store.set_app_setting("coordinator_agent", "unknown-agent").expect("set invalid");
        let normalized = store.load_app_settings().expect("reload fallback");
        assert_eq!(normalized.coordinator_agent, "codex");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn two_way_handover_packet_carries_unanswered_prompt_once_per_watermark() {
        let dir = std::env::temp_dir().join(format!("bridge_ho_pkt_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        let db = dir.join("state.db");
        let store = crate::storage::StateStore::open_at(db).expect("open store");
        let rt = RuntimeManager::new(store, std::sync::Arc::new(|_| {})).expect("init rt");

        {
            let mut g = rt.inner.lock().unwrap();
            g.snapshot.app_settings.coordinator_agent = "carbon".to_string();
            g.snapshot.slot_mut(SlotId::Codex).messages.push(make_live_msg(
                1,
                "codex",
                "you",
                "Kiểm tra lỗi mất tiếng khi xuất WAV",
            ));
            g.snapshot.slot_mut(SlotId::Codex).messages.push(make_live_msg(
                2,
                "codex",
                "error",
                "You have hit your usage limit (429)",
            ));
        }

        let snap = rt.snapshot();
        assert!(snap.is_carbon_coordinator());
        assert_eq!(snap.active_coordinator_slot(), SlotId::Carbon);
        assert!(snap.codex_quota_exhausted());

        let first = build_delta_context_for_recipient(
            &snap,
            "C:\\ws\\demo",
            GeneralChatMode::Exchange,
            SlotId::Carbon,
            "carbon-sess-1",
        )
        .expect("handover context should be built");
        assert!(first.wire_prefix.contains("BÀN GIAO NGỮ CẢNH ĐIỀU PHỐI"));
        assert!(first.wire_prefix.contains("Kiểm tra lỗi mất tiếng khi xuất WAV"));
        assert!(first.wire_prefix.contains("chưa được Codex trả lời"));
        assert!(first.handover_watermark_seq > 0);
        assert!(first.handover_watermark_key.starts_with("wm_handover:"));

        // Once watermark is acknowledged, the exact same handover packet is NOT repeated
        {
            let mut g = rt.inner.lock().unwrap();
            g.snapshot
                .v31
                .context_watermarks
                .insert(first.handover_watermark_key.clone(), first.handover_watermark_seq);
        }
        let snap2 = rt.snapshot();
        let second = build_delta_context_for_recipient(
            &snap2,
            "C:\\ws\\demo",
            GeneralChatMode::Exchange,
            SlotId::Carbon,
            "carbon-sess-1",
        );
        assert!(second.is_none(), "acknowledged handover must not repeat");

        // Reverse handover Carbon -> Codex
        {
            let mut g = rt.inner.lock().unwrap();
            g.snapshot.app_settings.coordinator_agent = "codex".to_string();
            g.snapshot.slot_mut(SlotId::Carbon).messages.push(make_live_msg(
                5,
                "carbon",
                "agent",
                "Carbon đã thống nhất chia thành 2 bước sửa nhỏ.",
            ));
        }
        let snap3 = rt.snapshot();
        let back = build_delta_context_for_recipient(
            &snap3,
            "C:\\ws\\demo",
            GeneralChatMode::Exchange,
            SlotId::Codex,
            "codex-sess-1",
        )
        .expect("reverse handover to Codex should be built");
        assert!(back.wire_prefix.contains("Carbon → Codex"));
        assert!(back.wire_prefix.contains("Carbon đã thống nhất chia thành 2 bước sửa nhỏ."));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn carbon_plan_message_extracts_plan_card_in_mobile_dto() {
        let dir = std::env::temp_dir().join(format!("bridge_carbon_plan_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(&dir);
        let db = dir.join("state.db");
        let store = crate::storage::StateStore::open_at(db).expect("open store");
        let rt = RuntimeManager::new(store, std::sync::Arc::new(|_| {})).expect("init rt");
        let snap = rt.snapshot();
        let cache = std::sync::Mutex::new(crate::markdown::MarkdownRenderCache::default());
        let msg = make_live_msg(
            42,
            "carbon",
            "agent",
            "Kế hoạch đề xuất:\n```bridge-plan\n{\"title\":\"Sửa xuất WAV\",\"objective\":\"Giữ nguyên âm thanh gốc\",\"target_paths\":[\"src/wav.rs\"],\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\"}\n```",
        );
        let dto = crate::mobile_sync::dto::project_message_dto(
            &msg,
            SlotId::Carbon,
            "",
            &snap,
            &cache,
            32_768,
        );
        assert!(
            dto.plan_card.is_some(),
            "Carbon coordinator messages must extract bridge-plan cards just like Codex"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
