//! Bridge V2 — V3.1 Production Runtime Operations.
//!
//! Wires `orchestration::v31_hardening`, `runtime::commit_luna`, and `storage::StateStore::v31_*`
//! directly into live `RuntimeManager` execution paths shared identically by Windows Slint UI
//! and Mobile SwiftUI (`mobile_sync`).

use super::{RuntimeManager, RuntimeSnapshot};
use crate::orchestration::v31_hardening::{
    authorize_transition, check_agent_write_sod, check_grant_usable, classify_auto_mode_step,
    evaluate_evidence_validity, evaluate_step_recheck, evaluate_substantive_progress,
    is_writable_chat_channel, norm_agent_id, suggested_mode_switch_for_text,
    validate_plan_patch_origin, verify_independent_verifier, AcceptanceHistoryRecord,
    AttemptMetrics, AutoModeOutcome, BlockerCategory, BusinessStatus, CodePreservationStatus,
    EvidenceLedgerRecord, EvidenceValidity, GeneralChatMode, GrantAuditEntry, GrantCheckContext,
    GrantKind, GrantRecord, GrantStatus, OpenDefectRecord, PendingRequestRef, PlanPatchRequest,
    PlanVersionRecord, ResumeCheckpoint, TransitionAuthContext, WorkflowStageRecord,
    WorkspaceLockTable, WriteFileCategory,
};
use crate::orchestration::TaskState;
use crate::runtime::commit_luna::{
    approve_commit_candidate, create_commit_candidate, execute_local_commit, git_staged_paths,
    parse_git_diff_hunks, reconcile_commit_after_disconnect, CommitApproval, CommitCandidate,
    CommitExecutionResult, CreateCandidateInput, DiffHunk,
};
use crate::storage::StateStore;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::process::Command;
use uuid::Uuid;

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct V31RecoverySession {
    pub recovery_session_id: String,
    pub workflow_id: String,
    pub stage_id: String,
    pub step_id: String,
    pub orchestrator_agent: String,
    pub required_op: String,
    pub reason: String,
    pub grant_id: String,
    pub status: String, // "running" | "completed" | "interrupted" | "revoked"
    pub returned_summary: String,
    pub returned_evidence_id: String,
    pub started_at_ms: i64,
    pub finished_at_ms: Option<i64>,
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
    pub recovery_sessions: Vec<V31RecoverySession>,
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
    pub last_mode_suggestion: Option<GeneralChatMode>,
    pub last_chat_mode_used: GeneralChatMode,
    pub last_flowcard_answer: Option<V31FlowcardReadOnlyAnswer>,
    pub last_auto_outcome: HashMap<String, AutoModeOutcome>,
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
        s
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

/// Validates and prepares prompt wrapping according to V3.1 Decision 2.1 (4 explicit chat modes).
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
            "[CHẾ ĐỘ: {} — CHỈ ĐỌC, KHÔNG SỬA MÃ NGUỒN, KHÔNG TỰ TẠO WORKFLOW]\n\n{}",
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

impl RuntimeManager {
    pub fn v31_host_id(&self) -> String {
        std::env::var("COMPUTERNAME")
            .or_else(|_| std::env::var("HOSTNAME"))
            .unwrap_or_else(|_| "local-pc".to_string())
    }

    /// Sends a General Chat message enforcing all 4 explicit V3.1 chat modes (`Exchange`, `Survey`, `Plan`, `AdjustPlan`).
    pub fn v31_send_general_chat(
        &self,
        channel_id: &str,
        mode_raw: &str,
        raw_prompt: String,
        plan_wrapped_prompt: Option<String>,
        workspace: &str,
    ) -> Result<Option<GeneralChatMode>, String> {
        let mode = GeneralChatMode::from_str_lossy(mode_raw);
        let (final_prompt, suggestion) =
            prepare_general_chat_prompt(channel_id, mode, &raw_prompt, plan_wrapped_prompt)?;
        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot.v31.last_chat_mode_used = mode;
            g.snapshot.v31.last_mode_suggestion = suggestion;
        }
        let is_group = channel_id.trim().eq_ignore_ascii_case("general")
            || channel_id.trim().eq_ignore_ascii_case("group");
        let ask_plan_opt = if mode == GeneralChatMode::Plan {
            Some(final_prompt.clone())
        } else {
            None
        };
        self.send_group_interaction_message(
            is_group,
            false,
            ask_plan_opt,
            final_prompt,
            workspace,
        )?;
        self.emit();
        Ok(suggestion)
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
            for rs in g.snapshot.v31.recovery_sessions.iter_mut() {
                if rs.grant_id == rec.grant_id && rs.status == "running" {
                    rs.status = "revoked".into();
                    rs.finished_at_ms = Some(now_ms);
                    rs.returned_summary = format!("Đã thu hồi quyền {}: {}", rec.grant_id, reason);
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

    /// Records a blocker (e.g. GUI tool gap / permission limit), saves a resume checkpoint,
    /// creates a pending approval request, and NEVER burns `MAX_NO_PROGRESS_ATTEMPTS = 3` for non-code blockers.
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
        drop(g);
        self.emit();
        cp
    }

    /// Starts a scoped Neon/Carbon Orchestrator recovery session verified through `check_grant_usable` & Single-Writer lock.
    #[allow(clippy::too_many_arguments)]
    pub fn v31_start_orchestrator_recovery(
        &self,
        workflow_id: &str,
        stage_id: &str,
        step_id: &str,
        orchestrator_agent: &str,
        required_op: &str,
        file_scope: &[String],
        _command_spec: Option<&str>,
        reason: &str,
    ) -> Result<V31RecoverySession, String> {
        let now_ms = Utc::now().timestamp_millis();
        let host_id = self.v31_host_id();
        let rs_id = format!("REC-{}", &Uuid::new_v4().simple().to_string()[..8].to_uppercase());

        // Enforce 9-dimension TTL grant check & Single-Writer lock atomically.
        let rec = {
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
                agent: orchestrator_agent,
                operation: required_op,
                paths: file_scope,
            };
            let matched = g
                .snapshot
                .v31
                .grants
                .iter_mut()
                .find_map(|gr| {
                    if check_grant_usable(gr, now_ms, &ctx).is_ok() {
                        Some(gr.clone())
                    } else {
                        None
                    }
                })
                .ok_or_else(|| {
                    "MISSING_OR_EXPIRED_GRANT: Cần cấp quyền hợp lệ (còn hạn TTL, chưa thu hồi) trước khi chạy Orchestrator phục hồi."
                        .to_string()
                })?;

            // Check SoD if Carbon Orchestrator requests ProductSource writes
            let norm_orch = norm_agent_id(orchestrator_agent);
            if norm_orch == "carbon_orch" && required_op == "write_source" {
                let authors = g
                    .snapshot
                    .v31
                    .code_authors
                    .entry(workflow_id.to_string())
                    .or_default();
                let _ = check_agent_write_sod(
                    orchestrator_agent,
                    WriteFileCategory::ProductSource,
                    true,
                    authors,
                )
                .map_err(|e| e.to_string())?;
            }

            // Acquire workspace Single-Writer lock if write/GUI operation
            let _ = g
                .snapshot
                .v31
                .locks
                .acquire(crate::orchestration::v31_hardening::WorkspaceLockRecord {
                    workspace_root: ws_root.clone(),
                    workflow_id: workflow_id.to_string(),
                    step_id: step_id.to_string(),
                    agent: orchestrator_agent.to_string(),
                    operation_id: rs_id.clone(),
                    lock_kind: required_op.to_string(),
                    paths: file_scope.to_vec(),
                    status: crate::orchestration::v31_hardening::WorkspaceLockStatus::Active,
                    acquired_at_ms: now_ms,
                })
                .map_err(|e| format!("{}: Workspace đang bị phiên khác giữ khóa ghi.", e))?;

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
                });
            cp.recovery_session_id = rs_id.clone();

            let rs = V31RecoverySession {
                recovery_session_id: rs_id.clone(),
                workflow_id: workflow_id.to_string(),
                stage_id: stage_id.to_string(),
                step_id: step_id.to_string(),
                orchestrator_agent: orchestrator_agent.to_string(),
                required_op: required_op.to_string(),
                reason: reason.to_string(),
                grant_id: matched.grant_id,
                status: "running".into(),
                returned_summary: String::new(),
                returned_evidence_id: String::new(),
                started_at_ms: now_ms,
                finished_at_ms: None,
            };
            g.snapshot.v31.recovery_sessions.insert(0, rs.clone());
            g.snapshot
                .v31
                .business_status
                .insert(workflow_id.to_string(), BusinessStatus::Running);
            g.push_event(
                "V31-ORCH-START",
                orchestrator_agent,
                format!("Bắt đầu phiên phục hồi {} cho {} · {}.", rs_id, workflow_id, step_id),
                "Running",
            );
            rs
        };
        self.emit();
        Ok(rec)
    }

    /// Completes an Orchestrator recovery session, appends immutable evidence to SQLite, verifies SoD,
    /// releases workspace lock, and resumes the workflow at its exact `ResumeCheckpoint`.
    pub fn v31_complete_orchestrator_recovery(
        &self,
        recovery_session_id: &str,
        summary: &str,
        source_digests: BTreeMap<String, String>,
        verifier_agent: &str,
    ) -> Result<EvidenceLedgerRecord, String> {
        if source_digests.is_empty() {
            return Err("MISSING_SOURCE_DIGESTS: Bằng chứng phục hồi bắt buộc có SHA-256 nguồn.".into());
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
            // Enforce grant STILL active & unexpired at completion
            let grant_ok = g.snapshot.v31.grants.iter_mut().any(|gr| {
                gr.refresh_expiry(now_ms);
                gr.grant_id == rs.grant_id && gr.status == GrantStatus::Active
            });
            if !grant_ok {
                return Err("GRANT_EXPIRED_OR_REVOKED: Quyền đã hết hạn hoặc bị thu hồi giữa chừng.".into());
            }
            // Enforce SoD against self-verification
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
                content_ref: format!("recovery://{}", recovery_session_id),
                created_at_ms: now_ms,
            };
            (ev, ws_root, rs.workflow_id)
        };

        // Persist immutable evidence in append-only SQLite ledger first!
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
        }
        g.push_event(
            "V31-ORCH-INT",
            "Runtime",
            format!("Phiên phục hồi {} mất kết nối — giữ khóa Interrupted để đối soát.", recovery_session_id),
            "Interrupted",
        );
        drop(g);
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
        let mut g = self.inner.lock().unwrap();
        g.snapshot
            .v31
            .locks
            .reconcile_interrupted(workspace_root, confirmed_stopped)
            .map_err(|e| format!("{}: Phải xác nhận phiên cũ đã dừng hẳn trước khi nhả khóa treo.", e))?;
        g.push_event(
            "V31-LOCK-REC",
            "User",
            format!("Đã đối soát và nhả khóa workspace '{}'.", workspace_root),
            "Clear",
        );
        drop(g);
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
        outcome
    }

    /// Read-only Flowcard Q&A ("Hỏi Codex tại Flowcard"). Never mutates workflow state or files.
    pub fn v31_ask_codex_flowcard(
        &self,
        workflow_id: &str,
        step_id: &str,
        question: &str,
    ) -> Result<V31FlowcardReadOnlyAnswer, String> {
        let defects = self.store.v31_list_open_defects(workflow_id, step_id)?;
        let evs = self.store.v31_list_evidence_for_step(workflow_id, step_id)?;
        let text = format!(
            "[Chỉ đọc — không thay đổi workflow] Ngữ cảnh {} · Bước {}: {} bằng chứng trong sổ cái, {} lỗi đang mở. Câu hỏi: '{}'",
            workflow_id,
            step_id,
            evs.len(),
            defects.len(),
            question.trim()
        );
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
        let verdict = {
            let g = self.inner.lock().unwrap();
            evaluate_step_recheck(
                &defects,
                &evs,
                live_digests,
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
        let text = if !defects.is_empty() {
            defects
                .iter()
                .map(|d| format!("{} ({}): {}", d.defect_code, d.path, d.message))
                .collect::<Vec<_>>()
                .join(" | ")
        } else {
            "Chưa ghi nhận lỗi bền vững trong sổ lỗi. Kiểm tra nhật ký lượt thực thi, trạng thái quyền hoặc kết quả Auto Mode.".to_string()
        };
        let ans = V31FlowcardReadOnlyAnswer {
            workflow_id: workflow_id.to_string(),
            step_id: step_id.to_string(),
            kind: "rca".into(),
            verdict: if defects.is_empty() { "no_recorded_defect" } else { "root_cause_found" }.into(),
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
        let (task, plan_ver, acc_id, ev_ok) = {
            let g = self.inner.lock().unwrap();
            let t = g
                .orchestration
                .task(task_id)
                .cloned()
                .ok_or_else(|| format!("Không tìm thấy tác vụ '{}'.", task_id))?;
            let pv = g.snapshot.v31.current_plan_version(task_id);
            let acc_id = g
                .snapshot
                .v31
                .latest_acceptance(task_id)
                .map(|a| a.acceptance_id.clone())
                .unwrap_or_else(|| {
                    if t.user_accepted {
                        format!("ACC-{}", t.task_id)
                    } else {
                        String::new()
                    }
                });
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
            (t, pv, acc_id, ev_ok)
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
            accepted_plan_version: plan_ver,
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
        let (ws_path, existing) = {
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
            (ws, ent)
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
            evidence_all_valid: true,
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
        self.store
            .v31_update_commit_candidate_status(candidate_id, "approved")?;
        {
            let mut g = self.inner.lock().unwrap();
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
            Some(CommitApproval {
                candidate_id: cand.candidate_id.clone(),
                candidate_digest: db_digest,
                approved_at_ms: Utc::now().timestamp_millis(),
                approved_by: actor.to_string(),
            })
        } else {
            None
        };
        let res = {
            let mut g = self.inner.lock().unwrap();
            execute_local_commit(
                Path::new(&ws_path),
                &self.store,
                &mut g.snapshot.v31.locks,
                &cand,
                approval.as_ref(),
                &cand.commit_message,
                cur_pv,
                request_id,
                luna_available,
                simulate_lost_ack,
            )
        };
        {
            let mut g = self.inner.lock().unwrap();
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
                let _ = self
                    .store
                    .v31_update_commit_candidate_status(candidate_id, "committed");
                g.push_event(
                    "V31-LUNA-COMMIT",
                    actor,
                    format!("Luna – Low đã commit {}: {}", cand.workflow_id, res.commit_hash),
                    "Committed",
                );
            }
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
