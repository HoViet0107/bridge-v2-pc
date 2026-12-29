//! Bridge V2 — V3.1 Technical Hardening Core Module.
//!
//! Implements the finalized product decisions and P0 hardening invariants:
//! - Decision 2.1: Only `general` channel accepts user input; default mode is `Exchange` (`Trao đổi`);
//!   no auto mode-switch or auto workflow creation in `Exchange`; 7 agent channels are read-only.
//! - Decision 2.2: Independent Auto Mode toggle; hardcoded `MAX_NO_PROGRESS_ATTEMPTS = 3` (no 2..5 knob);
//!   waiting/disconnect/lock states never count as failed attempts; `Cancelled` never auto-restarts.
//! - Decision 2.3: Commit agent locked to `gpt-6-luna` / `low` ONLY — zero fallback to any other model;
//!   `waiting_commit` never blocks independent workflows.
//! - P0-01: Centralized `authorize_transition` gate + 3-phase grant -> precondition check -> execute split.
//! - P0-02: 9-dimension `GrantRecord`, real-clock TTL expiry, isolated `OrchestratorTempRescue`, mid-flight revoke.
//! - P0-03: Append-only `EvidenceRecord` ledger, persistent `OpenDefect`s, selective SHA-256 invalidation.
//! - P0-04: `PlanVersion` + immutable `AcceptanceRecord` history; plan adjustment strictly from `general`/`adjust_plan`.
//! - P0-05: Workspace-level `Single-Writer` locks (`Active`/`Interrupted`) + `SoD` (Carbon artifact vs source write).
//! - P0-06: Generalized 12-state Auto Mode classifier & substantive progress evaluator.
//! - P0-08: Authoritative PC `SyncHubState` (`command_id` dedupe, `domain_revisions`, `REVISION_CONFLICT`,
//!   out-of-order event rejection, per-device isolated UI view state).

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub const MAX_NO_PROGRESS_ATTEMPTS: u32 = 3;
pub const LUNA_MODEL_ID: &str = "gpt-6-luna";
pub const LUNA_EFFORT: &str = "low";

// ---------------------------------------------------------------------------
// Decision 2.1: Chat Modes & Channel Rules
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum GeneralChatMode {
    #[default]
    Exchange,
    Survey,
    QualityCheck,
    Plan,
    AdjustPlan,
}

impl GeneralChatMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Exchange => "exchange",
            Self::Survey => "survey",
            Self::QualityCheck => "quality_check",
            Self::Plan => "plan",
            Self::AdjustPlan => "adjust_plan",
        }
    }

    pub fn label_vi(self) -> &'static str {
        match self {
            Self::Exchange => "Trao đổi",
            Self::Survey => "Khảo sát",
            Self::QualityCheck => "Kiểm tra chất lượng",
            Self::Plan => "Lập kế hoạch",
            Self::AdjustPlan => "Điều chỉnh kế hoạch",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "survey" | "khảo sát" => Self::Survey,
            "quality_check" | "quality" | "kiểm tra chất lượng" | "kiểm tra bảo mật" => {
                Self::QualityCheck
            }
            "plan" | "lập kế hoạch" => Self::Plan,
            "adjust_plan" | "điều chỉnh kế hoạch" => Self::AdjustPlan,
            _ => Self::Exchange,
        }
    }
}

pub fn is_writable_chat_channel(channel_id: &str) -> bool {
    channel_id.trim().eq_ignore_ascii_case("general")
}

/// Suggests (never forces!) a mode switch when user asks for planning/survey/quality/adjustment while in `Exchange`.
pub fn suggested_mode_switch_for_text(mode: GeneralChatMode, text: &str) -> Option<GeneralChatMode> {
    if mode != GeneralChatMode::Exchange {
        return None;
    }
    let lower = text.to_lowercase();
    if lower.contains("điều chỉnh kế hoạch")
        || lower.contains("sửa kế hoạch")
        || lower.contains("thêm bước")
    {
        return Some(GeneralChatMode::AdjustPlan);
    }
    if lower.contains("kiểm tra chất lượng")
        || lower.contains("kiểm tra bảo mật")
        || lower.contains("rà soát lỗi")
        || lower.contains("đánh giá bảo mật")
        || lower.contains("audit code")
    {
        return Some(GeneralChatMode::QualityCheck);
    }
    if lower.contains("lập kế hoạch")
        || lower.contains("tạo workflow")
        || lower.contains("tạo kế hoạch")
    {
        return Some(GeneralChatMode::Plan);
    }
    if lower.contains("khảo sát") || lower.contains("nghiên cứu") || lower.contains("tìm hiểu") {
        return Some(GeneralChatMode::Survey);
    }
    None
}

// ---------------------------------------------------------------------------
// Dual Status Projection & Stage Hierarchy
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BusinessStatus {
    NotStarted,
    Running,
    WaitingAction,
    NeedsReverify,
    Accepted,
    Failed,
    Cancelled,
}

impl BusinessStatus {
    pub fn label_vi(self) -> &'static str {
        match self {
            Self::NotStarted => "Chưa chạy",
            Self::Running => "Đang chạy",
            Self::WaitingAction => "Chờ bạn xử lý",
            Self::NeedsReverify => "Cần kiểm chứng lại",
            Self::Accepted => "Hoàn thành",
            Self::Failed => "Bị chặn / Thất bại",
            Self::Cancelled => "Đã hủy",
        }
    }

    /// Light Theme semantic color token: green / amber / red / blue / gray.
    pub fn color_tone(self) -> &'static str {
        match self {
            Self::Accepted => "green",
            Self::WaitingAction | Self::NeedsReverify => "amber",
            Self::Failed | Self::Cancelled => "red",
            Self::Running => "blue",
            Self::NotStarted => "gray",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CodePreservationStatus {
    NotReady,
    WaitingCommit,
    ReviewReady,
    Approved,
    Committed,
    LostAck,
    CandidateStale,
    BlockedDrift,
    BlockedLock,
    BlockedIndex,
    Failed,
}

impl CodePreservationStatus {
    pub fn label_vi(self) -> &'static str {
        match self {
            Self::NotReady => "Chưa commit",
            Self::WaitingCommit => "Chờ commit (Luna tạm ngừng)",
            Self::ReviewReady => "Chờ duyệt candidate",
            Self::Approved => "Đã duyệt candidate",
            Self::Committed => "Đã bảo toàn mã",
            Self::LostAck => "Mất ACK — cần đối soát",
            Self::CandidateStale => "Candidate đã đổi sau duyệt",
            Self::BlockedDrift => "Chặn commit (lệch mã)",
            Self::BlockedLock => "Chờ khóa ghi workspace",
            Self::BlockedIndex => "Bảo vệ Git index người dùng",
            Self::Failed => "Commit thất bại",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowStageRecord {
    pub stage_id: String,
    pub workflow_id: String,
    pub title: String,
    pub order_index: u32,
    pub step_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ResumeCheckpoint {
    pub workflow_id: String,
    pub stage_id: String,
    pub step_id: String,
    pub operation_id: String,
    pub attempt_no: u32,
    pub recovery_session_id: String,
    pub completed_parts: Vec<String>,
    pub saved_at_ms: i64,
    #[serde(default)]
    pub blocker_category: Option<BlockerCategory>,
    #[serde(default)]
    pub condition_fingerprint: String,
    #[serde(default)]
    pub canonical_error_code: String,
    #[serde(default)]
    pub no_progress_count: u32,
    #[serde(default)]
    pub failed_fingerprints: Vec<String>,
    #[serde(default)]
    pub pending_continuation_op_id: String,
    #[serde(default)]
    pub pending_continuation_kind: String,
    #[serde(default)]
    pub last_probe_digest: String,
    #[serde(default)]
    pub last_probe_summary: String,
    #[serde(default)]
    pub cause_vi: String,
    #[serde(default)]
    pub evidence_vi: String,
    #[serde(default)]
    pub impact_vi: String,
    #[serde(default)]
    pub recommendation_vi: String,
    #[serde(default)]
    pub required_decision_or_perm_vi: String,
    #[serde(default)]
    pub resume_condition_vi: String,
    #[serde(default)]
    pub halted_immediately: bool,
    #[serde(default)]
    pub updated_at: String,
}

// ---------------------------------------------------------------------------
// P0-04: PlanVersion & Immutable AcceptanceHistory
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanVersionRecord {
    pub workflow_id: String,
    pub version: u32,
    pub summary: String,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AcceptanceHistoryRecord {
    pub acceptance_id: String,
    pub workflow_id: String,
    pub plan_version: u32,
    pub accepted_at_ms: i64,
    pub accepted_by: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlanPatchRequest {
    pub patch_id: String,
    pub source_channel: String,
    pub source_mode: GeneralChatMode,
    pub workflow_id: String,
    pub base_plan_version: u32,
    pub summary: String,
    pub affected_paths: Vec<String>,
}

pub fn validate_plan_patch_origin(
    caller_channel: &str,
    caller_mode: GeneralChatMode,
    patch: &PlanPatchRequest,
    current_plan_version: u32,
) -> Result<(), &'static str> {
    if !is_writable_chat_channel(caller_channel) {
        return Err("ADJUST_OUTSIDE_GENERAL_CHAT");
    }
    if caller_mode != GeneralChatMode::AdjustPlan {
        return Err("ADJUST_WRONG_CHAT_MODE");
    }
    if !is_writable_chat_channel(&patch.source_channel)
        || patch.source_mode != GeneralChatMode::AdjustPlan
    {
        return Err("INVALID_PATCH_ORIGIN");
    }
    if patch.base_plan_version != current_plan_version {
        return Err("STALE_PLAN_VERSION");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// P0-02: 9-Dimension GrantRecord, Real-Clock TTL & Mid-Flight Revoke
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantKind {
    OrchestratorTempRescue,
    StepNormalScope,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GrantStatus {
    Active,
    Expired,
    Revoked,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrantAuditEntry {
    pub at_ms: i64,
    pub action: String,
    pub actor: String,
    pub note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GrantRecord {
    pub grant_id: String,
    pub host_id: String,
    pub workspace_root: String,
    pub workflow_id: String,
    pub stage_id: String,
    pub step_id: String,
    pub recovery_session_id: String,
    pub grantee_agent: String,
    pub grant_kind: GrantKind,
    pub file_scope: Vec<String>,
    pub allowed_operations: Vec<String>,
    pub command_spec: Option<String>,
    pub expires_at_ms: i64,
    pub status: GrantStatus,
    pub audit_history: Vec<GrantAuditEntry>,
}

impl GrantRecord {
    pub fn refresh_expiry(&mut self, now_ms: i64) {
        if self.status == GrantStatus::Active && now_ms >= self.expires_at_ms {
            self.status = GrantStatus::Expired;
            self.audit_history.push(GrantAuditEntry {
                at_ms: now_ms,
                action: "expired".to_string(),
                actor: "system_clock".to_string(),
                note: "TTL elapsed".to_string(),
            });
        }
    }

    pub fn is_isolated_temp_rescue(&self) -> bool {
        self.grant_kind == GrantKind::OrchestratorTempRescue
    }

    pub fn revoke(&mut self, now_ms: i64, actor: &str, reason: &str) {
        self.status = GrantStatus::Revoked;
        self.audit_history.push(GrantAuditEntry {
            at_ms: now_ms,
            action: "revoked".to_string(),
            actor: actor.to_string(),
            note: reason.to_string(),
        });
    }
}

#[derive(Debug, Clone, Default)]
pub struct GrantCheckContext<'a> {
    pub host_id: &'a str,
    pub workspace_root: &'a str,
    pub workflow_id: &'a str,
    pub stage_id: &'a str,
    pub step_id: &'a str,
    pub recovery_session_id: &'a str,
    pub agent: &'a str,
    pub operation: &'a str,
    pub paths: &'a [String],
}

fn norm_rel_path(raw: &str) -> Result<String, &'static str> {
    let s = raw.trim().replace('\\', "/").to_ascii_lowercase();
    if s.is_empty() || s.split('/').any(|seg| seg == "..") {
        return Err("PATH_TRAVERSAL_REJECTED");
    }
    Ok(s)
}

pub(crate) fn norm_agent_id(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        "carbon" | "slot4" | "slot-4" => "carbon".to_string(),
        "carbon orchestrator" | "carbon_orch" | "carbon-orch" | "carbon_orchestrator" => {
            "carbon_orch".to_string()
        }
        "neon" | "slot3" | "slot-3" => "neon".to_string(),
        "neon orchestrator" | "neon_orch" | "neon-orch" | "neon_orchestrator" => {
            "neon_orch".to_string()
        }
        other => other.to_string(),
    }
}

pub fn check_grant_usable(
    grant: &mut GrantRecord,
    now_ms: i64,
    ctx: &GrantCheckContext<'_>,
) -> Result<(), &'static str> {
    grant.refresh_expiry(now_ms);
    match grant.status {
        GrantStatus::Expired => return Err("GRANT_EXPIRED"),
        GrantStatus::Revoked => return Err("GRANT_REVOKED"),
        GrantStatus::Active => {}
    }
    if ctx.host_id.is_empty() || grant.host_id != ctx.host_id {
        return Err("HOST_MISMATCH");
    }
    if ctx.workspace_root.is_empty()
        || norm_rel_path(&grant.workspace_root)? != norm_rel_path(ctx.workspace_root)?
    {
        return Err("WORKSPACE_MISMATCH");
    }
    if ctx.workflow_id.is_empty() || grant.workflow_id != ctx.workflow_id {
        return Err("WORKFLOW_MISMATCH");
    }
    if !grant.stage_id.is_empty() && grant.stage_id != ctx.stage_id {
        return Err("STAGE_MISMATCH");
    }
    if !grant.step_id.is_empty() && grant.step_id != ctx.step_id {
        return Err("STEP_MISMATCH");
    }
    if !grant.recovery_session_id.is_empty()
        && grant.recovery_session_id != ctx.recovery_session_id
    {
        return Err("WRONG_RECOVERY_SESSION");
    }
    if ctx.agent.is_empty() || norm_agent_id(&grant.grantee_agent) != norm_agent_id(ctx.agent) {
        return Err("AGENT_MISMATCH");
    }
    if ctx.operation.is_empty()
        || !grant.allowed_operations.iter().any(|op| op == ctx.operation)
    {
        return Err("OPERATION_NOT_ALLOWED");
    }
    if ctx.operation == "exec_command"
        && grant
            .command_spec
            .as_deref()
            .map(str::trim)
            .unwrap_or("")
            .is_empty()
    {
        return Err("COMMAND_SPEC_MISSING");
    }
    for req_path in ctx.paths {
        let req_norm = norm_rel_path(req_path)?;
        if !grant
            .file_scope
            .iter()
            .filter_map(|p| norm_rel_path(p).ok())
            .any(|p| p == req_norm)
        {
            return Err("PATH_OUT_OF_GRANT_SCOPE");
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// P0-01: Centralized `authorize_transition` Gate (3-Phase Split)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PendingRequestRef {
    pub request_id: String,
    pub request_version: u32,
    pub kind: String,
    pub recovery_session_id: String,
    pub attempt_no: u32,
    pub is_pending: bool,
}

#[derive(Debug)]
pub struct TransitionAuthContext<'a> {
    pub pc_online: bool,
    pub workflow_cancelled: bool,
    pub require_not_cancelled: bool,
    pub expected_stage_id: Option<&'a str>,
    pub actual_stage_id: &'a str,
    pub incomplete_dependencies: &'a [String],
    pub expected_request_kind: Option<&'a str>,
    pub active_request: Option<&'a PendingRequestRef>,
    pub caller_request_id: Option<&'a str>,
    pub caller_request_version: Option<u32>,
    pub caller_recovery_session_id: Option<&'a str>,
    pub caller_attempt_no: Option<u32>,
    pub required_grant: Option<(&'a mut GrantRecord, GrantCheckContext<'a>)>,
    pub now_ms: i64,
}

pub fn authorize_transition(ctx: TransitionAuthContext<'_>) -> Result<(), &'static str> {
    if !ctx.pc_online {
        return Err("PC_OFFLINE");
    }
    if ctx.require_not_cancelled && ctx.workflow_cancelled {
        return Err("WORKFLOW_CANCELLED");
    }
    if let Some(exp_stage) = ctx.expected_stage_id {
        if exp_stage != ctx.actual_stage_id {
            return Err("STAGE_MISMATCH");
        }
    }
    if !ctx.incomplete_dependencies.is_empty() {
        return Err("DEPS_NOT_COMPLETED");
    }
    if let Some(expected_kind) = ctx.expected_request_kind {
        let req = ctx.active_request.ok_or("NO_ACTIVE_REQUEST")?;
        if !req.is_pending {
            return Err("NO_ACTIVE_REQUEST");
        }
        if req.kind != expected_kind {
            return Err("PRECONDITION_FAILED");
        }
        // Fail-closed: caller MUST supply request_id & request_version!
        let req_id = ctx.caller_request_id.ok_or("MISSING_REQUEST_ID")?;
        if req.request_id != req_id {
            return Err("STALE_REQUEST_ID");
        }
        let req_ver = ctx.caller_request_version.ok_or("MISSING_REQUEST_VERSION")?;
        if req.request_version != req_ver {
            return Err("STALE_REQUEST_VERSION");
        }
        if !req.recovery_session_id.is_empty() {
            let rec_id = ctx
                .caller_recovery_session_id
                .ok_or("WRONG_RECOVERY_SESSION")?;
            if req.recovery_session_id != rec_id {
                return Err("WRONG_RECOVERY_SESSION");
            }
        }
        if let Some(att_no) = ctx.caller_attempt_no {
            if req.attempt_no != att_no {
                return Err("STALE_ATTEMPT");
            }
        }
    }
    if let Some((grant, g_ctx)) = ctx.required_grant {
        check_grant_usable(grant, ctx.now_ms, &g_ctx)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// P0-05: Workspace Single-Writer Locks & SoD (Carbon artifact vs source write)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkspaceLockStatus {
    Active,
    Interrupted,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceLockRecord {
    pub workspace_root: String,
    pub workflow_id: String,
    pub step_id: String,
    pub agent: String,
    pub operation_id: String,
    pub lock_kind: String,
    pub paths: Vec<String>,
    pub acquired_at_ms: i64,
    pub status: WorkspaceLockStatus,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorkspaceLockTable {
    pub locks: HashMap<String, WorkspaceLockRecord>,
}

impl WorkspaceLockTable {
    pub fn acquire(&mut self, incoming: WorkspaceLockRecord) -> Result<bool, &'static str> {
        if let Some(existing) = self.locks.get(&incoming.workspace_root) {
            if existing.status == WorkspaceLockStatus::Interrupted {
                return Err("LOCK_INTERRUPTED");
            }
            let same_owner = existing.workflow_id == incoming.workflow_id
                && existing.agent == incoming.agent
                && existing.operation_id == incoming.operation_id;
            if !same_owner {
                return Err("WORKSPACE_LOCKED");
            }
            return Ok(true); // reused
        }
        self.locks.insert(incoming.workspace_root.clone(), incoming);
        Ok(false)
    }

    pub fn release(&mut self, workspace_root: &str, operation_id: &str) -> Result<(), &'static str> {
        if let Some(existing) = self.locks.get(workspace_root) {
            if !operation_id.is_empty() && existing.operation_id != operation_id {
                return Err("NOT_LOCK_OWNER");
            }
            self.locks.remove(workspace_root);
        }
        Ok(())
    }

    pub fn mark_interrupted(&mut self, workspace_root: &str) {
        if let Some(existing) = self.locks.get_mut(workspace_root) {
            existing.status = WorkspaceLockStatus::Interrupted;
        }
    }

    pub fn reconcile_interrupted(
        &mut self,
        workspace_root: &str,
        confirmed_stopped: bool,
    ) -> Result<(), &'static str> {
        if !self.locks.contains_key(workspace_root) {
            return Ok(());
        }
        if !confirmed_stopped {
            return Err("STOP_NOT_CONFIRMED");
        }
        self.locks.remove(workspace_root);
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteFileCategory {
    Artifact,
    TestData,
    ProductSource,
}

pub fn check_agent_write_sod(
    agent: &str,
    category: WriteFileCategory,
    user_approved_source_write: bool,
    code_authors: &mut BTreeSet<String>,
) -> Result<bool, &'static str> {
    let norm = norm_agent_id(agent);
    let is_verifier_role = norm == "carbon" || norm == "carbon_orch";
    if is_verifier_role && category == WriteFileCategory::ProductSource {
        if !user_approved_source_write {
            return Err("READ_ONLY_AGENT_UPGRADE_REQUIRED");
        }
        code_authors.insert(norm);
        return Ok(true); // sod_reassigned = true: self-verification revoked!
    }
    if category == WriteFileCategory::ProductSource {
        code_authors.insert(norm);
    }
    Ok(false)
}

pub fn verify_independent_verifier(
    verifier_agent: &str,
    code_authors: &BTreeSet<String>,
) -> Result<(), &'static str> {
    let v_norm = norm_agent_id(verifier_agent);
    let conflict = code_authors.iter().any(|author| {
        let a_norm = norm_agent_id(author);
        a_norm == v_norm
            || (a_norm == "carbon" && v_norm == "carbon_orch")
            || (a_norm == "carbon_orch" && v_norm == "carbon")
    });
    if conflict {
        return Err("SOD_SELF_VERIFY_BLOCKED");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// P0-03: Immutable Evidence Ledger & Persistent OpenDefects
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceValidity {
    Valid,
    Invalidated,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvidenceLedgerRecord {
    pub evidence_id: String,
    pub workflow_id: String,
    pub stage_id: String,
    pub step_id: String,
    pub attempt_no: u32,
    pub operation_id: String,
    pub agent: String,
    pub plan_version: u32,
    pub kind: String,
    pub title: String,
    pub source_digests: BTreeMap<String, String>,
    pub content_ref: String,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OpenDefectRecord {
    pub defect_code: String,
    pub path: String,
    pub detected_at_sha: String,
    pub message: String,
    pub detected_at_ms: i64,
}

pub fn evaluate_evidence_validity(
    ev: &EvidenceLedgerRecord,
    live_digests: &BTreeMap<String, String>,
    explicitly_invalidated: &BTreeSet<String>,
) -> EvidenceValidity {
    if explicitly_invalidated.contains(&ev.evidence_id) || ev.source_digests.is_empty() {
        return EvidenceValidity::Invalidated;
    }
    for (path, recorded_sha) in &ev.source_digests {
        match live_digests.get(path) {
            Some(current_sha) if current_sha == recorded_sha => {}
            _ => return EvidenceValidity::Invalidated,
        }
    }
    EvidenceValidity::Valid
}

/// Evaluates step recheck: persistent `open_defects` ALWAYS survive repeated rechecks until fixed
/// by new code producing a new SHA-256 digest and new evidence.
pub fn evaluate_step_recheck(
    open_defects: &[OpenDefectRecord],
    step_evidence: &[EvidenceLedgerRecord],
    live_digests: &BTreeMap<String, String>,
    explicitly_invalidated: &BTreeSet<String>,
) -> &'static str {
    if !open_defects.is_empty() {
        return "defect_persists";
    }
    if step_evidence.iter().any(|ev| {
        evaluate_evidence_validity(ev, live_digests, explicitly_invalidated)
            != EvidenceValidity::Valid
    }) {
        return "evidence_outdated";
    }
    "still_valid"
}

// ---------------------------------------------------------------------------
// P0-06: Generalized Auto Mode 12-State Classifier & Substantive Progress
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttemptMetrics {
    pub tests_passed: u32,
    pub tests_failed: u32,
    pub tree_sha: String,
    pub error_code: String,
}

pub fn evaluate_substantive_progress(
    prev: Option<&AttemptMetrics>,
    curr: &AttemptMetrics,
    failed_fingerprints: &[String],
) -> bool {
    if curr.tests_failed == 0 && curr.tests_passed > 0 {
        return true;
    }
    let fp = format!("{}|{}", curr.tree_sha, curr.error_code);
    if failed_fingerprints.iter().any(|x| x == &fp) {
        return false;
    }
    if let Some(p) = prev {
        // Strict substantive progress: fewer failing tests without dropping passing tests, OR more passing tests without adding failures.
        if curr.tests_failed < p.tests_failed && curr.tests_passed >= p.tests_passed {
            return true;
        }
        if curr.tests_passed > p.tests_passed && curr.tests_failed <= p.tests_failed {
            return true;
        }
        return false; // A new error code or changed note text with equal/worse failures is NOT progress.
    }
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BlockerCategory {
    None,
    CodeError,
    SecurityBug,
    OutOfScope,
    WaitingPermission,
    ToolGapGui,
    MissingVerificationEnv,
    MissingEvidence,
    ProductPolicy,
    ToolRuntimeError,
    TransientConnectionError,
    ExternalServiceIncompatible,
    Disconnected,
    WriteConflict,
    NoSubstantiveProgress,
    Cancelled,
    Unknown,
}

impl BlockerCategory {
    /// Only actual failed fix/verify iterations count toward `MAX_NO_PROGRESS_ATTEMPTS = 3`.
    /// Waiting for permissions, product decisions, tool/runtime recovery, external service
    /// incompatibility, transient network drops, disconnects, conflicts, or unknown root causes
    /// NEVER count as failed code-fix attempts.
    pub fn counts_as_failed_attempt(self) -> bool {
        matches!(
            self,
            Self::CodeError | Self::SecurityBug | Self::MissingEvidence
        )
    }

    /// True when repeating a code-fix turn under unchanged conditions cannot resolve the blocker
    /// and auto-revision loops MUST halt immediately.
    pub fn is_deterministic_non_code_halt(self) -> bool {
        matches!(
            self,
            Self::ExternalServiceIncompatible
                | Self::WaitingPermission
                | Self::OutOfScope
                | Self::ProductPolicy
                | Self::Disconnected
                | Self::WriteConflict
                | Self::ToolGapGui
                | Self::MissingVerificationEnv
                | Self::NoSubstantiveProgress
                | Self::Cancelled
                | Self::Unknown
        )
    }

    /// True when the failure is eligible for bounded transport retry on the same operation
    /// (never enqueueing a fake code-edit revision cycle).
    pub fn allows_bounded_transport_retry(self) -> bool {
        matches!(self, Self::TransientConnectionError)
    }

    pub fn as_key(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::CodeError => "code_error",
            Self::SecurityBug => "security_bug",
            Self::OutOfScope => "out_of_scope",
            Self::WaitingPermission => "waiting_permission",
            Self::ToolGapGui => "tool_gap_gui",
            Self::MissingVerificationEnv => "missing_verification_env",
            Self::MissingEvidence => "missing_evidence",
            Self::ProductPolicy => "product_policy",
            Self::ToolRuntimeError => "tool_runtime_error",
            Self::TransientConnectionError => "transient_connection_error",
            Self::ExternalServiceIncompatible => "external_service_incompatible",
            Self::Disconnected => "disconnected",
            Self::WriteConflict => "write_conflict",
            Self::NoSubstantiveProgress => "no_substantive_progress",
            Self::Cancelled => "cancelled",
            Self::Unknown => "unknown",
        }
    }

    pub fn label_vi(self) -> &'static str {
        match self {
            Self::None => "Không có điểm chặn",
            Self::CodeError => "Lỗi mã nguồn hoặc logic",
            Self::SecurityBug => "Lỗi bảo mật",
            Self::OutOfScope => "Thiếu phạm vi tệp",
            Self::WaitingPermission => "Thiếu quyền thực thi",
            Self::ToolGapGui => "Thiếu quyền thao tác giao diện",
            Self::MissingVerificationEnv => "Thiếu môi trường kiểm chứng",
            Self::MissingEvidence => "Thiếu bằng chứng kiểm chứng",
            Self::ProductPolicy => "Cần quyết định sản phẩm",
            Self::ToolRuntimeError => "Lỗi công cụ hoặc môi trường chạy",
            Self::TransientConnectionError => "Lỗi kết nối tạm thời",
            Self::ExternalServiceIncompatible => "Dịch vụ ngoài từ chối thao tác / không tương thích",
            Self::Disconnected => "Mất kết nối",
            Self::WriteConflict => "Xung đột với công việc khác",
            Self::NoSubstantiveProgress => "Không có tiến triển sau 3 lượt liên tiếp",
            Self::Cancelled => "Đã hủy",
            Self::Unknown => "Nguyên nhân chưa xác định",
        }
    }
}

/// Structured, domain-agnostic diagnosis attached to blocked Flowcards and `ResumeCheckpoint`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructuredBlockerDiagnosis {
    pub category: BlockerCategory,
    pub is_hypothesis: bool,
    pub canonical_error_code: String,
    pub cause_vi: String,
    pub evidence_vi: String,
    pub impact_vi: String,
    pub recommendation_vi: String,
    pub required_decision_or_perm_vi: String,
    pub resume_condition_vi: String,
    pub proposed_diagnostic_check_vi: String,
    pub missing_data_vi: String,
    pub deterministic_stop: bool,
}

pub(crate) fn contains_http_status(low: &str, code: &str) -> bool {
    let bytes = low.as_bytes();
    let needle = code.as_bytes();
    if needle.is_empty() || bytes.len() < needle.len() {
        return false;
    }
    let mut start = 0;
    while let Some(rel) = low[start..].find(code) {
        let idx = start + rel;
        let before_ok = idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric();
        let after_idx = idx + needle.len();
        let after_ok = after_idx == bytes.len() || !bytes[after_idx].is_ascii_alphanumeric();
        if before_ok && after_ok {
            return true;
        }
        start = idx + needle.len();
    }
    false
}

pub(crate) fn has_explicit_remote_operation_rejection(low: &str) -> bool {
    low.contains("unknown-operation")
        || low.contains("unknown_operation")
        || low.contains("unsupported operation")
        || low.contains("unsupported_operation")
        || low.contains("invalid operation")
        || low.contains("invalid_operation")
        || low.contains("operation not supported")
        || low.contains("method not allowed")
        || contains_http_status(low, "405")
        || contains_http_status(low, "501")
        || low.contains("not implemented")
        || low.contains("pgrst202")
        || (low.contains("function ") && low.contains("does not exist"))
        || low.contains("schema mismatch")
        || low.contains("không tương thích phiên bản")
        || low.contains("từ chối thao tác")
}

pub(crate) fn has_transient_network_signal(low: &str) -> bool {
    low.contains("econnreset")
        || low.contains("econnrefused")
        || low.contains("etimedout")
        || low.contains("enotfound")
        || low.contains("ehostunreach")
        || low.contains("socket hang up")
        || low.contains("connection reset")
        || low.contains("connection refused")
        || low.contains("network timeout")
        || low.contains("gateway timeout")
        || low.contains("service unavailable")
        || low.contains("bad gateway")
        || low.contains("too many requests")
        || low.contains("rate limit")
        || low.contains("dns lookup")
        || low.contains("mất mạng tạm thời")
        || low.contains("lỗi kết nối tạm thời")
        || contains_http_status(low, "502")
        || contains_http_status(low, "503")
        || contains_http_status(low, "504")
        || contains_http_status(low, "429")
}

fn excerpt_clean_evidence(report_text: &str) -> String {
    let compact: Vec<&str> = report_text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .take(4)
        .collect();
    let joined = compact.join(" | ");
    if joined.len() <= 360 {
        joined
    } else {
        let mut end = 360;
        while !joined.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}…", &joined[..end])
    }
}

/// Pure, non-fabricating blocker classifier used by Coordinator before routing any next step.
/// Returns `(category, is_hypothesis)`. Never invents a concrete root cause when evidence is absent.
#[allow(clippy::too_many_arguments)]
pub fn classify_blocker_from_signals(
    report_text: &str,
    disconnected: bool,
    has_write_conflict: bool,
    has_scope_request: bool,
    has_pending_perm: bool,
    has_security_defect: bool,
    has_missing_evidence: bool,
    has_product_question: bool,
) -> (BlockerCategory, bool) {
    if disconnected {
        return (BlockerCategory::Disconnected, false);
    }
    if has_write_conflict {
        return (BlockerCategory::WriteConflict, false);
    }
    if has_product_question {
        return (BlockerCategory::ProductPolicy, false);
    }
    if has_security_defect {
        return (BlockerCategory::SecurityBug, false);
    }
    if has_scope_request {
        return (BlockerCategory::OutOfScope, false);
    }
    let low = report_text.to_lowercase();
    if low.contains("quyết định sản phẩm")
        || low.contains("product decision")
        || low.contains("chính sách sản phẩm")
        || low.contains("chọn phương án")
    {
        return (BlockerCategory::ProductPolicy, false);
    }
    if low.contains("bảo mật")
        || low.contains("security")
        || low.contains("cve")
        || low.contains("xss")
        || low.contains("sql injection")
        || low.contains("lộ bí mật")
        || low.contains("token leak")
    {
        return (BlockerCategory::SecurityBug, false);
    }
    if low.contains("gui")
        || low.contains("giao diện thật")
        || low.contains("không thể thao tác chuột")
        || low.contains("không thể mở ứng dụng")
        || low.contains("electron window")
        || low.contains("máy thật")
    {
        return (BlockerCategory::ToolGapGui, false);
    }
    if low.contains("ngoài phạm vi")
        || low.contains("out of scope")
        || low.contains("mở rộng phạm vi")
        || low.contains("target_paths")
    {
        return (BlockerCategory::OutOfScope, false);
    }
    if low.contains("thiếu môi trường")
        || low.contains("missing environment")
        || low.contains("chưa cài")
        || low.contains("no macos")
        || low.contains("không có thiết bị")
    {
        return (BlockerCategory::MissingVerificationEnv, false);
    }
    if has_pending_perm
        || low.contains("thiếu quyền")
        || low.contains("permission denied")
        || low.contains("chưa cấp quyền")
        || low.contains("chờ phê duyệt vận hành")
    {
        return (BlockerCategory::WaitingPermission, false);
    }
    // Check explicit external service rejection / incompatibility BEFORE generic CodeError/ToolRuntimeError!
    let has_404 = contains_http_status(&low, "404") || low.contains("not found");
    let has_401 = contains_http_status(&low, "401") || low.contains("unauthorized");
    let has_403 = contains_http_status(&low, "403");
    if has_explicit_remote_operation_rejection(&low) {
        return (BlockerCategory::ExternalServiceIncompatible, false);
    }
    // Transient network / gateway drops (bounded retry eligible, never fake code edits)
    if has_transient_network_signal(&low) {
        return (BlockerCategory::TransientConnectionError, false);
    }
    // Bare HTTP 404 WITHOUT operation-rejection proof: DO NOT assume missing deploy!
    if has_404 && !has_401 && !has_403 {
        return (BlockerCategory::Unknown, true);
    }
    if has_404 && (has_401 || has_403) {
        // Sibling endpoint reachable and demanding auth while target endpoint returns 404:
        // treat as hypothesis requiring version/route comparison instead of blindly declaring code bug.
        return (BlockerCategory::Unknown, true);
    }
    if has_401 {
        // HTTP 401 alone only proves endpoint exists and requires authentication.
        return (BlockerCategory::MissingEvidence, true);
    }
    if low.contains("runtime error")
        || low.contains("crash")
        || low.contains("exit code")
        || low.contains("không khởi động được")
        || low.contains("timeout")
        || low.contains("lỗi công cụ")
    {
        return (BlockerCategory::ToolRuntimeError, false);
    }
    if has_missing_evidence
        || low.contains("thiếu bằng chứng")
        || low.contains("missing evidence")
        || low.contains("chưa có ảnh")
        || low.contains("chưa kiểm chứng")
        || low.contains("đang kiểm tra")
    {
        return (BlockerCategory::MissingEvidence, false);
    }
    if low.contains("assert")
        || low.contains("test fail")
        || low.contains("compile error")
        || low.contains("lỗi code")
        || low.contains("lỗi logic")
        || low.contains("bug")
        || low.contains("failed")
    {
        return (BlockerCategory::CodeError, false);
    }
    (BlockerCategory::Unknown, true)
}

/// Produces a normalized, general-purpose `StructuredBlockerDiagnosis` for any workflow or project.
#[allow(clippy::too_many_arguments)]
pub fn diagnose_blocker_structured(
    report_text: &str,
    disconnected: bool,
    has_write_conflict: bool,
    has_scope_request: bool,
    has_pending_perm: bool,
    has_security_defect: bool,
    has_missing_evidence: bool,
    has_product_question: bool,
) -> StructuredBlockerDiagnosis {
    let (category, is_hypothesis) = classify_blocker_from_signals(
        report_text,
        disconnected,
        has_write_conflict,
        has_scope_request,
        has_pending_perm,
        has_security_defect,
        has_missing_evidence,
        has_product_question,
    );
    let low = report_text.to_lowercase();
    let has_401 = contains_http_status(&low, "401") || low.contains("unauthorized");
    let has_404 = contains_http_status(&low, "404") || low.contains("not found");
    let excerpt = excerpt_clean_evidence(report_text);
    let auth_401_note = if has_401 {
        " Lưu ý: HTTP 401 chỉ chứng minh endpoint tồn tại và yêu cầu đăng nhập, chưa phải kết quả xác thực phiên thành công."
    } else {
        ""
    };

    let canonical_error_code = match category {
        BlockerCategory::ExternalServiceIncompatible => {
            if low.contains("unknown-operation") || low.contains("unknown_operation") {
                if has_404 {
                    "ext_op_rejected:404:unknown_operation".to_string()
                } else {
                    "ext_op_rejected:unknown_operation".to_string()
                }
            } else if low.contains("pgrst202") || low.contains("does not exist") {
                "ext_op_rejected:missing_remote_rpc".to_string()
            } else if contains_http_status(&low, "405") {
                "ext_op_rejected:405:method_not_allowed".to_string()
            } else if contains_http_status(&low, "501") {
                "ext_op_rejected:501:not_implemented".to_string()
            } else {
                "ext_op_rejected:contract_mismatch".to_string()
            }
        }
        BlockerCategory::TransientConnectionError => {
            if low.contains("econnreset") || low.contains("connection reset") {
                "transient_net:econnreset".to_string()
            } else if low.contains("etimedout") || low.contains("timeout") {
                "transient_net:timeout".to_string()
            } else if contains_http_status(&low, "503") {
                "transient_net:http_503".to_string()
            } else if contains_http_status(&low, "502") {
                "transient_net:http_502".to_string()
            } else if contains_http_status(&low, "504") {
                "transient_net:http_504".to_string()
            } else if contains_http_status(&low, "429") {
                "transient_net:http_429".to_string()
            } else {
                "transient_net:connection_drop".to_string()
            }
        }
        BlockerCategory::WaitingPermission => "perm_missing".to_string(),
        BlockerCategory::OutOfScope => "scope_expansion_required".to_string(),
        BlockerCategory::Disconnected => "slot_disconnected".to_string(),
        BlockerCategory::WriteConflict => "workspace_write_conflict".to_string(),
        BlockerCategory::ProductPolicy => "product_decision_required".to_string(),
        BlockerCategory::SecurityBug => "security_defect".to_string(),
        BlockerCategory::ToolGapGui => "gui_tool_gap".to_string(),
        BlockerCategory::MissingVerificationEnv => "missing_verification_env".to_string(),
        BlockerCategory::MissingEvidence => {
            if has_401 {
                "missing_evidence:auth_401_only".to_string()
            } else {
                "missing_evidence".to_string()
            }
        }
        BlockerCategory::ToolRuntimeError => "tool_runtime_error".to_string(),
        BlockerCategory::CodeError => {
            let short = excerpt
                .to_lowercase()
                .chars()
                .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':'))
                .take(48)
                .collect::<String>();
            if short.is_empty() {
                "code_error:unspecified".to_string()
            } else {
                format!("code_error:{}", short)
            }
        }
        BlockerCategory::Unknown => {
            if has_404 {
                "http_404_ambiguous".to_string()
            } else {
                "unknown_blocker".to_string()
            }
        }
        BlockerCategory::NoSubstantiveProgress => "no_substantive_progress".to_string(),
        BlockerCategory::Cancelled => "cancelled".to_string(),
        BlockerCategory::None => "none".to_string(),
    };

    let (
        cause_vi,
        impact_vi,
        recommendation_vi,
        required_decision_or_perm_vi,
        resume_condition_vi,
        proposed_diagnostic_check_vi,
        missing_data_vi,
        deterministic_stop,
    ) = match category {
        BlockerCategory::ExternalServiceIncompatible => (
            format!(
                "Máy chủ / dịch vụ ngoài từ chối thao tác được yêu cầu (không tương thích phiên bản hoặc hợp đồng API).{}",
                auth_401_note
            ),
            "Lặp lại lệnh hoặc sửa mã nguồn cục bộ trong khi máy chủ vẫn từ chối thao tác sẽ không giải quyết được lỗi. Các bước phụ thuộc trực tiếp và gián tiếp được giữ chặn; bước độc lập đủ điều kiện vẫn có thể chạy.".to_string(),
            "Đối chiếu phiên bản triển khai hiện tại trên máy chủ với hợp đồng thao tác mà client đang gọi. Không tự chuyển về giao thức cũ, không yêu cầu kích hoạt lại thiết bị và không tự triển khai.".to_string(),
            "Xác nhận hoặc cập nhật phía dịch vụ ngoài / phiên bản triển khai, hoặc quyết định điều chỉnh kế hoạch.".to_string(),
            "Bấm 'Kiểm tra lại điều kiện & Tiếp tục' khi phản hồi từ dịch vụ ngoài đã thay đổi.".to_string(),
            "Gửi yêu cầu kiểm tra chỉ đọc đối chiếu mã lỗi trả về và phiên bản dịch vụ đang phục vụ.".to_string(),
            "Phiên bản build/triển khai thực tế của dịch vụ ngoài và danh sách thao tác được hỗ trợ.".to_string(),
            true,
        ),
        BlockerCategory::TransientConnectionError => (
            "Gặp lỗi kết nối hoặc dịch vụ tạm thời gián đoạn.".to_string(),
            "Tạm dừng lượt hiện tại và cho phép thử lại có giới hạn (tối đa 3 lần) mà không tính vào lỗi mã nguồn.".to_string(),
            "Chờ thử lại có giới hạn; nếu vượt quá 3 lần không tiến triển sẽ dừng hẳn để bạn kiểm tra mạng/dịch vụ.".to_string(),
            "Không cần cấp thêm quyền; nếu vẫn lỗi sau giới hạn thử lại thì cần kiểm tra kết nối bên ngoài.".to_string(),
            "Kết nối / dịch vụ phản hồi ổn định trở lại.".to_string(),
            "Kiểm tra khả năng kết nối tới endpoint đích trước khi tiếp tục.".to_string(),
            String::new(),
            false,
        ),
        BlockerCategory::WaitingPermission => (
            "Bước đang dừng vì thiếu quyền thực thi cần thiết hoặc đang chờ phê duyệt vận hành.".to_string(),
            "Quy trình giữ nguyên hiện trạng và không tự gọi lặp cùng yêu cầu quyền khi điều kiện chưa đổi.".to_string(),
            "Xem yêu cầu quyền ngay trên Flowcard rồi chọn Phê duyệt, Từ chối hoặc Tạm dừng.".to_string(),
            "Quyết định cấp/từ chối quyền của người dùng (DA3).".to_string(),
            "Người dùng cấp quyền hợp lệ hoặc điều chỉnh kế hoạch không cần quyền đó.".to_string(),
            String::new(),
            String::new(),
            true,
        ),
        BlockerCategory::OutOfScope => (
            "Cần thao tác trên tệp nằm ngoài phạm vi đã duyệt của bước.".to_string(),
            "Không ghi ngoài phạm vi để bảo vệ các tệp không liên quan.".to_string(),
            "Xem danh sách tệp đề xuất trên Flowcard và duyệt mở rộng phạm vi nếu hợp lý.".to_string(),
            "Phê duyệt mở rộng phạm vi tệp của người dùng (DA3).".to_string(),
            "Phạm vi tệp được cập nhật và lưu.".to_string(),
            String::new(),
            String::new(),
            true,
        ),
        BlockerCategory::Disconnected => (
            "Đặc vụ phụ trách đang mất kết nối hoặc hết hạn mức.".to_string(),
            "Bước dừng an toàn, không làm hỏng khóa ghi hoặc lịch sử đã hoàn tất.".to_string(),
            "Kết nối lại đặc vụ hoặc chờ hạn mức hồi rồi tiếp tục đúng điểm dừng.".to_string(),
            "Khôi phục kết nối hoặc chọn đặc vụ thay thế.".to_string(),
            "Đặc vụ ở trạng thái Sẵn sàng và đã đối soát phiên.".to_string(),
            String::new(),
            String::new(),
            true,
        ),
        BlockerCategory::ProductPolicy => (
            "Cần quyết định sản phẩm trước khi tiếp tục triển khai.".to_string(),
            "Tạm giữ bước này và các bước phụ thuộc cho đến khi bạn chốt phương án.".to_string(),
            "Chọn một phương án sản phẩm hoặc điều chỉnh kế hoạch.".to_string(),
            "Quyết định sản phẩm của người dùng (DA3).".to_string(),
            "Người dùng chốt phương án rõ ràng.".to_string(),
            String::new(),
            String::new(),
            true,
        ),
        BlockerCategory::MissingEvidence => (
            format!(
                "Chưa có đủ bằng chứng xác minh để kết luận đạt cho lượt hiện tại.{}",
                auth_401_note
            ),
            "Không tự động đánh dấu Đạt hoặc chuyển sang duyệt kỹ thuật khi thiếu bằng chứng kết luận.".to_string(),
            "Thu thập đúng bằng chứng còn thiếu (hoặc đăng nhập/chuẩn bị điều kiện kiểm thử thật) rồi kiểm tra lại.".to_string(),
            "Bổ sung bằng chứng kiểm chứng đúng lượt hiện tại.".to_string(),
            "Có kết quả kiểm chứng hợp lệ kèm dấu hiệu PASS/APPROVE hoặc lỗi cụ thể.".to_string(),
            "Chạy kiểm tra chỉ đọc để thu bằng chứng cụ thể còn thiếu của lượt này.".to_string(),
            "Kết luận kiểm chứng rõ ràng hoặc bằng chứng xác thực thực tế (không chỉ HTTP 401 khi chưa đăng nhập).".to_string(),
            true,
        ),
        BlockerCategory::ToolGapGui => (
            "Thiếu khả năng hoặc quyền thao tác giao diện để thu thập bằng chứng trực tiếp.".to_string(),
            "Không sửa mã nguồn khi mới chỉ thiếu bằng chứng giao diện.".to_string(),
            "Cấp quyền công cụ kiểm chứng phù hợp (nếu được phép) hoặc bổ sung ảnh/log thủ công.".to_string(),
            "Quyền thao tác giao diện có thời hạn hoặc bằng chứng từ người dùng.".to_string(),
            "Có đủ bằng chứng giao diện hợp lệ.".to_string(),
            String::new(),
            "Ảnh chụp/log runtime thực tế của thao tác cần xác minh.".to_string(),
            true,
        ),
        BlockerCategory::Unknown => {
            if has_404 {
                (
                    "Nhận phản hồi HTTP 404 nhưng chưa đủ bằng chứng để kết luận do thiếu triển khai hay sai đường dẫn/ID.".to_string(),
                    "Dừng lặp sửa mã nguồn để tránh đoán mò nguyên nhân; các bước phụ thuộc được giữ chờ.".to_string(),
                    "Thực hiện phép kiểm tra chỉ đọc đối chiếu URL gọi, mã phản hồi đầy đủ và cấu hình route trước khi sửa hoặc triển khai.".to_string(),
                    "Xác minh dữ liệu còn thiếu hoặc quyết định hướng kiểm tra tiếp theo.".to_string(),
                    "Bổ sung bằng chứng chẩn đoán hoặc điều kiện đích thay đổi.".to_string(),
                    "Kiểm tra chỉ đọc URL/route thực tế, nội dung body/header của phản hồi 404 và so khớp định tuyến phía máy chủ.".to_string(),
                    "URL đầy đủ đã gọi, nội dung body/header của phản hồi 404 và mã phiên bản build máy chủ.".to_string(),
                    true,
                )
            } else {
                (
                    "Chưa đủ bằng chứng để xác định nguyên nhân gốc — không suy đoán tùy tiện.".to_string(),
                    "Dừng lặp tự động để tránh tốn token và tránh sửa nhầm mã nguồn.".to_string(),
                    "Thực hiện kiểm tra chỉ đọc thu đúng dữ liệu còn thiếu rồi cập nhật lại kết quả.".to_string(),
                    "Bổ sung log/bằng chứng còn thiếu hoặc xác nhận hướng xử lý.".to_string(),
                    "Có dữ liệu mới làm rõ nguyên nhân hoặc thay đổi điều kiện chặn.".to_string(),
                    "Thu thập log chi tiết, mã lỗi nguyên văn và trạng thái thực tế của thành phần bị lỗi.".to_string(),
                    "Nội dung lỗi đầy đủ và trạng thái môi trường tại thời điểm phát sinh.".to_string(),
                    true,
                )
            }
        }
        BlockerCategory::CodeError => (
            "Phát hiện lỗi mã nguồn hoặc logic trong phạm vi tệp của bước.".to_string(),
            "Chỉ cho phép sửa lặp có giới hạn (tối đa 3 lượt không tiến triển) trong đúng phạm vi tệp đã duyệt.".to_string(),
            "Sửa đúng nguyên nhân lỗi trong mã nguồn rồi tái kiểm chứng độc lập.".to_string(),
            "Không cần cấp thêm quyền nếu lỗi nằm gọn trong phạm vi tệp hiện tại.".to_string(),
            "Tệp nguồn thay đổi tạo mã băm mới và vượt qua kiểm chứng.".to_string(),
            String::new(),
            String::new(),
            false,
        ),
        _ => (
            category.label_vi().to_string(),
            "Tạm dừng tại điểm chặn để bảo toàn lịch sử và các phần đã hoàn tất.".to_string(),
            "Kiểm tra bằng chứng hiện tại và chọn hướng tiếp tục phù hợp.".to_string(),
            "Xác nhận từ người dùng khi cần.".to_string(),
            "Điều kiện gây chặn đã thay đổi.".to_string(),
            String::new(),
            String::new(),
            category.is_deterministic_non_code_halt(),
        ),
    };

    let evidence_vi = if excerpt.is_empty() {
        "Chưa ghi nhận trích đoạn bằng chứng chi tiết.".to_string()
    } else if has_401 && !excerpt.to_lowercase().contains("chỉ chứng minh") {
        format!("{} (HTTP 401 chỉ xác nhận endpoint yêu cầu đăng nhập)", excerpt)
    } else {
        excerpt
    };

    StructuredBlockerDiagnosis {
        category,
        is_hypothesis,
        canonical_error_code,
        cause_vi,
        evidence_vi,
        impact_vi,
        recommendation_vi,
        required_decision_or_perm_vi,
        resume_condition_vi,
        proposed_diagnostic_check_vi,
        missing_data_vi,
        deterministic_stop,
    }
}

/// Computes a canonical condition fingerprint to prevent duplicate retries, permission re-asks,
/// DA2 analyses, and duplicate notifications when nothing substantive has changed.
/// Deliberately excludes timestamps, `operation_id`, `attempt_id`, and reworded prose!
#[allow(clippy::too_many_arguments)]
pub fn compute_blocker_condition_fingerprint(
    task_id: &str,
    op_kind_family: &str,
    category: BlockerCategory,
    canonical_error_code: &str,
    target_digests_json: &str,
    active_grants_digest: &str,
    external_probe_digest: &str,
    plan_version: u32,
) -> String {
    let payload = format!(
        "v1|task={}|fam={}|cat={}|err={}|tree={}|grants={}|probe={}|pv={}",
        task_id.trim(),
        op_kind_family.trim(),
        category.as_key(),
        canonical_error_code.trim(),
        target_digests_json.trim(),
        active_grants_digest.trim(),
        external_probe_digest.trim(),
        plan_version,
    );
    let hex = crate::orchestration::workspace::sha256_bytes(payload.as_bytes());
    hex.chars().take(24).collect()
}

// ---------------------------------------------------------------------------
// Canonical 14-State Flowcard Model (Single Authoritative Source: PC + Mobile)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FlowcardDisplayState {
    NotStarted,
    InProgress,
    Analyzing,
    Completed,
    Failed,
    Blocked,
    WaitingPermission,
    WaitingScopeExpansion,
    WaitingProductDecision,
    MissingEvidence,
    InvalidatedEvidence,
    Cancelled,
    Disconnected,
    WaitingAcceptance,
}

impl FlowcardDisplayState {
    pub fn key(self) -> &'static str {
        match self {
            Self::NotStarted => "not_started",
            Self::InProgress => "in_progress",
            Self::Analyzing => "analyzing",
            Self::Completed => "completed",
            Self::Failed => "failed",
            Self::Blocked => "blocked",
            Self::WaitingPermission => "waiting_permission",
            Self::WaitingScopeExpansion => "waiting_scope_expansion",
            Self::WaitingProductDecision => "waiting_product_decision",
            Self::MissingEvidence => "missing_evidence",
            Self::InvalidatedEvidence => "invalidated_evidence",
            Self::Cancelled => "cancelled",
            Self::Disconnected => "disconnected",
            Self::WaitingAcceptance => "waiting_acceptance",
        }
    }

    pub fn label_vi(self) -> &'static str {
        match self {
            Self::NotStarted => "Chưa bắt đầu",
            Self::InProgress => "Đang thực hiện",
            Self::Analyzing => "Đang phân tích",
            Self::Completed => "Hoàn thành",
            Self::Failed => "Thất bại",
            Self::Blocked => "Bị chặn",
            Self::WaitingPermission => "Chờ cấp quyền",
            Self::WaitingScopeExpansion => "Chờ mở rộng phạm vi",
            Self::WaitingProductDecision => "Chờ quyết định sản phẩm",
            Self::MissingEvidence => "Thiếu bằng chứng",
            Self::InvalidatedEvidence => "Bằng chứng không còn hợp lệ",
            Self::Cancelled => "Đã hủy",
            Self::Disconnected => "Mất kết nối",
            Self::WaitingAcceptance => "Chờ nghiệm thu",
        }
    }

    pub fn tone(self) -> &'static str {
        match self {
            Self::Completed => "green",
            Self::InProgress | Self::Analyzing => "blue",
            Self::Failed | Self::Blocked | Self::Disconnected => "red",
            Self::WaitingPermission
            | Self::WaitingScopeExpansion
            | Self::WaitingProductDecision
            | Self::MissingEvidence
            | Self::InvalidatedEvidence
            | Self::WaitingAcceptance => "amber",
            Self::NotStarted | Self::Cancelled => "gray",
        }
    }

    pub fn primary_action_key(self) -> &'static str {
        match self {
            Self::NotStarted => "view_requirements",
            Self::InProgress => "view_progress",
            Self::Analyzing => "view_analysis_progress",
            Self::Completed => "recheck_quality",
            Self::Failed => "analyze_root_cause",
            Self::Blocked => "view_codex_proposal",
            Self::WaitingPermission => "review_permission",
            Self::WaitingScopeExpansion => "review_scope_files",
            Self::WaitingProductDecision => "choose_product_option",
            Self::MissingEvidence => "add_verification",
            Self::InvalidatedEvidence => "reverify_evidence",
            Self::Cancelled => "view_cancel_reason",
            Self::Disconnected => "recover_or_reconcile",
            Self::WaitingAcceptance => "review_evidence_and_accept",
        }
    }

    pub fn primary_action_label_vi(self) -> &'static str {
        match self {
            Self::NotStarted => "Xem yêu cầu, điều kiện bắt đầu",
            Self::InProgress => "Xem tiến trình",
            Self::Analyzing => "Xem tiến trình phân tích",
            Self::Completed => "Kiểm tra lại",
            Self::Failed => "Phân tích nguyên nhân",
            Self::Blocked => "Xem đề xuất xử lý",
            Self::WaitingPermission => "Xem và phê duyệt quyền",
            Self::WaitingScopeExpansion => "Duyệt danh sách tệp",
            Self::WaitingProductDecision => "Xem và chọn phương án",
            Self::MissingEvidence => "Bổ sung kiểm chứng",
            Self::InvalidatedEvidence => "Kiểm chứng lại",
            Self::Cancelled => "Xem nguyên nhân",
            Self::Disconnected => "Khôi phục hoặc đối soát phiên",
            Self::WaitingAcceptance => "Xem bằng chứng và nghiệm thu",
        }
    }
}

/// Unified plain-Vietnamese Flowcard projection answering the 7 core user questions.
/// Computed strictly by PC backend and projected identically to Windows Slint & Mobile SwiftUI.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FlowcardViewProjection {
    pub workflow_id: String,
    pub stage_id: String,
    pub stage_title: String,
    pub step_id: String,
    pub step_title: String,
    pub turn_count: u32,
    pub state: FlowcardDisplayState,
    pub state_key: String,
    pub state_label: String,
    pub state_tone: String,
    pub primary_action_key: String,
    pub primary_action_label: String,
    // 7 plain-Vietnamese user questions:
    pub doing_summary: String,
    pub achieved_summary: String,
    pub missing_summary: String,
    pub problem_summary: String,
    pub impact_summary: String,
    pub codex_proposal_summary: String,
    pub next_user_action: String,
    // Collapsible technical detail (hidden from primary view)
    pub technical_details: String,
    // Workflow-level commit eligibility (NEVER displayed on arbitrary Flowcards)
    pub workflow_commit_eligible: bool,
}

// ---------------------------------------------------------------------------
// Section 6: Proactive Codex Diagnosis, Structured Proposal & Product Decision
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProductDecisionOption {
    pub option_id: String,
    pub title: String,
    pub description: String,
    pub impact: String,
    pub recommended: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodexProposalRecord {
    pub proposal_id: String,
    pub workflow_id: String,
    pub stage_id: String,
    pub step_id: String,
    pub category: BlockerCategory,
    pub is_hypothesis: bool,
    pub root_cause_or_hypothesis: String,
    pub recommended_option: String,
    pub rationale: String,
    pub recommended_agent: String,
    pub required_permissions: Vec<String>,
    pub proposed_files: Vec<String>,
    pub impact: String,
    pub expected_outcome: String,
    pub resume_condition: String,
    pub product_options: Vec<ProductDecisionOption>,
    pub selected_option_id: String,
    pub status: String, // "pending" | "accepted" | "decided" | "dismissed" | "needs_survey"
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

// ---------------------------------------------------------------------------
// Section 10: Real Read-Only Quality & Security Verification System
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QualityCheckCategory {
    CodeLogic,
    Security,
    Performance,
    Functional,
    Regression,
    Architecture,
    Maintainability,
    CrossModuleIntegration,
    PcMobileSync,
}

impl QualityCheckCategory {
    pub const ALL: [Self; 9] = [
        Self::CodeLogic,
        Self::Security,
        Self::Performance,
        Self::Functional,
        Self::Regression,
        Self::Architecture,
        Self::Maintainability,
        Self::CrossModuleIntegration,
        Self::PcMobileSync,
    ];

    pub fn as_key(self) -> &'static str {
        match self {
            Self::CodeLogic => "code_logic",
            Self::Security => "security",
            Self::Performance => "performance",
            Self::Functional => "functional",
            Self::Regression => "regression",
            Self::Architecture => "architecture",
            Self::Maintainability => "maintainability",
            Self::CrossModuleIntegration => "cross_module_integration",
            Self::PcMobileSync => "pc_mobile_sync",
        }
    }

    pub fn label_vi(self) -> &'static str {
        match self {
            Self::CodeLogic => "Code và logic",
            Self::Security => "Bảo mật",
            Self::Performance => "Hiệu năng",
            Self::Functional => "Chức năng",
            Self::Regression => "Hồi quy",
            Self::Architecture => "Kiến trúc",
            Self::Maintainability => "Khả năng bảo trì",
            Self::CrossModuleIntegration => "Tích hợp giữa các module",
            Self::PcMobileSync => "Đồng bộ PC và Mobile",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "code_logic" | "code" | "logic" => Some(Self::CodeLogic),
            "security" | "bảo mật" => Some(Self::Security),
            "performance" | "hiệu năng" => Some(Self::Performance),
            "functional" | "chức năng" => Some(Self::Functional),
            "regression" | "hồi quy" => Some(Self::Regression),
            "architecture" | "kiến trúc" => Some(Self::Architecture),
            "maintainability" | "bảo trì" => Some(Self::Maintainability),
            "cross_module_integration" | "integration" | "tích hợp" => {
                Some(Self::CrossModuleIntegration)
            }
            "pc_mobile_sync" | "sync" | "đồng bộ" => Some(Self::PcMobileSync),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QualityCheckScope {
    Step,
    Stage,
    Workflow,
    ModuleFeature,
    EntireProject,
}

impl QualityCheckScope {
    pub fn as_key(self) -> &'static str {
        match self {
            Self::Step => "step",
            Self::Stage => "stage",
            Self::Workflow => "workflow",
            Self::ModuleFeature => "module_feature",
            Self::EntireProject => "entire_project",
        }
    }

    pub fn label_vi(self) -> &'static str {
        match self {
            Self::Step => "Bước",
            Self::Stage => "Giai đoạn",
            Self::Workflow => "Quy trình",
            Self::ModuleFeature => "Module / Tính năng",
            Self::EntireProject => "Toàn dự án",
        }
    }

    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "stage" | "giai đoạn" => Self::Stage,
            "workflow" | "quy trình" => Self::Workflow,
            "module_feature" | "module" | "tính năng" => Self::ModuleFeature,
            "entire_project" | "project" | "toàn dự án" => Self::EntireProject,
            _ => Self::Step,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QualityCheckVerdict {
    Passed,
    ConfirmedIssues,
    SuspectedNeedsVerify,
    InsufficientEvidence,
    NotChecked,
    NotCheckableInEnv,
}

impl QualityCheckVerdict {
    pub fn as_key(self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::ConfirmedIssues => "confirmed_issues",
            Self::SuspectedNeedsVerify => "suspected_needs_verify",
            Self::InsufficientEvidence => "insufficient_evidence",
            Self::NotChecked => "not_checked",
            Self::NotCheckableInEnv => "not_checkable_in_env",
        }
    }

    pub fn label_vi(self) -> &'static str {
        match self {
            Self::Passed => "Đạt",
            Self::ConfirmedIssues => "Có vấn đề xác nhận được",
            Self::SuspectedNeedsVerify => "Có nghi vấn cần kiểm chứng",
            Self::InsufficientEvidence => "Chưa đủ bằng chứng",
            Self::NotChecked => "Chưa kiểm tra",
            Self::NotCheckableInEnv => "Không thể kiểm tra trong môi trường hiện tại",
        }
    }

    pub fn tone(self) -> &'static str {
        match self {
            Self::Passed => "green",
            Self::ConfirmedIssues => "red",
            Self::SuspectedNeedsVerify | Self::InsufficientEvidence | Self::NotCheckableInEnv => {
                "amber"
            }
            Self::NotChecked => "gray",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QualityFinding {
    pub finding_id: String,
    pub category: QualityCheckCategory,
    pub severity: String, // "Nghiêm trọng" | "Cao" | "Trung bình" | "Thấp"
    pub title: String,
    pub evidence: String,
    pub file_path: String,
    pub impact: String,
    pub proposed_fix: String,
    pub confirmed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct QualityReportRecord {
    pub report_id: String,
    pub workflow_id: String,
    pub stage_id: String,
    pub step_id: String,
    pub scope: QualityCheckScope,
    pub scope_target: String,
    pub categories: Vec<QualityCheckCategory>,
    pub verdict: QualityCheckVerdict,
    pub summary: String,
    pub findings: Vec<QualityFinding>,
    pub source_digests: BTreeMap<String, String>,
    pub needs_reverify: bool,
    pub proposed_plan_summary: String,
    pub created_at_ms: i64,
}

/// Automatically marks a persisted quality report as needing re-verification when any checked
/// source file digest has changed on disk.
pub fn evaluate_quality_report_validity(
    report: &QualityReportRecord,
    live_digests: &BTreeMap<String, String>,
) -> bool {
    if report.source_digests.is_empty() {
        return false;
    }
    for (path, recorded) in &report.source_digests {
        match live_digests.get(path) {
            Some(cur) if cur == recorded => {}
            _ => return false,
        }
    }
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AutoModeOutcome {
    pub action: String,
    pub reason: BlockerCategory,
}

pub fn classify_auto_mode_step(
    workflow_cancelled: bool,
    pc_online: bool,
    recovery_connected: bool,
    consecutive_no_progress: u32,
    has_write_conflict: bool,
    pending_request_kind: Option<&str>,
    step_status: &str,
    has_open_defects: bool,
) -> AutoModeOutcome {
    if workflow_cancelled || step_status == "cancelled" {
        return AutoModeOutcome {
            action: "stopped_cancelled".to_string(),
            reason: BlockerCategory::Cancelled,
        };
    }
    if !pc_online || !recovery_connected {
        return AutoModeOutcome {
            action: "halted_gate".to_string(),
            reason: BlockerCategory::Disconnected,
        };
    }
    if consecutive_no_progress >= MAX_NO_PROGRESS_ATTEMPTS {
        return AutoModeOutcome {
            action: "halted_gate".to_string(),
            reason: BlockerCategory::NoSubstantiveProgress,
        };
    }
    if has_write_conflict {
        return AutoModeOutcome {
            action: "halted_gate".to_string(),
            reason: BlockerCategory::WriteConflict,
        };
    }
    if let Some(kind) = pending_request_kind {
        let reason = match kind {
            "gui_grant" => BlockerCategory::ToolGapGui,
            "scope_expansion" => BlockerCategory::OutOfScope,
            "product_policy" => BlockerCategory::ProductPolicy,
            _ => BlockerCategory::WaitingPermission,
        };
        return AutoModeOutcome {
            action: "halted_gate".to_string(),
            reason,
        };
    }
    match step_status {
        "running" => AutoModeOutcome {
            action: "wait_running".to_string(),
            reason: BlockerCategory::None,
        },
        "completed" => AutoModeOutcome {
            action: "inherit_valid".to_string(),
            reason: BlockerCategory::None,
        },
        "needs_reverify" => AutoModeOutcome {
            action: "reverify".to_string(),
            reason: if has_open_defects {
                BlockerCategory::CodeError
            } else {
                BlockerCategory::MissingEvidence
            },
        },
        "failed" => AutoModeOutcome {
            action: "halted_gate".to_string(),
            reason: BlockerCategory::CodeError,
        },
        _ => AutoModeOutcome {
            action: "dispatch".to_string(),
            reason: BlockerCategory::None,
        },
    }
}

// ---------------------------------------------------------------------------
// P0-08: Authoritative PC SyncHub (command_id, domain_revisions, device views)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncCommandResult {
    pub ok: bool,
    pub command_id: String,
    pub status: String,
    pub error: Option<String>,
    pub deduplicated: bool,
    pub server_seq: u64,
    pub domain_revision: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DeviceViewState {
    pub viewed_workflow_id: String,
    pub active_tab: String,
    pub chat_mode: GeneralChatMode,
    pub last_applied_seq: u64,
    pub domain_revisions: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncHubState {
    pub server_seq: u64,
    pub domain_revisions: BTreeMap<String, u64>,
    pub command_journal: HashMap<String, SyncCommandResult>,
    pub device_views: HashMap<String, DeviceViewState>,
}

impl Default for SyncHubState {
    fn default() -> Self {
        let mut revs = BTreeMap::new();
        for d in ["workflow", "chat", "grants", "artifacts", "commit"] {
            revs.insert(d.to_string(), 1);
        }
        Self {
            server_seq: 1,
            domain_revisions: revs,
            command_journal: HashMap::new(),
            device_views: HashMap::new(),
        }
    }
}

impl SyncHubState {
    pub fn current_revision(&self, domain: &str) -> u64 {
        *self.domain_revisions.get(domain).unwrap_or(&0)
    }

    #[cfg(test)]
    pub fn bump_domain(&mut self, domain: &str) -> (u64, u64) {
        self.server_seq += 1;
        let rev = self.domain_revisions.entry(domain.to_string()).or_insert(0);
        *rev += 1;
        (self.server_seq, *rev)
    }

    pub fn check_or_replay_command(
        &self,
        command_id: &str,
        domain: &str,
        expected_revision: Option<u64>,
    ) -> Result<Option<SyncCommandResult>, SyncCommandResult> {
        if let Some(prev) = self.command_journal.get(command_id) {
            let mut replay = prev.clone();
            replay.deduplicated = true;
            return Ok(Some(replay));
        }
        let cur_rev = self.current_revision(domain);
        if let Some(exp) = expected_revision {
            if exp != cur_rev {
                return Err(SyncCommandResult {
                    ok: false,
                    command_id: command_id.to_string(),
                    status: "conflict_rejected".to_string(),
                    error: Some("REVISION_CONFLICT".to_string()),
                    deduplicated: false,
                    server_seq: self.server_seq,
                    domain_revision: cur_rev,
                });
            }
        }
        Ok(None)
    }

    pub fn record_command_result(&mut self, res: SyncCommandResult) {
        self.command_journal.insert(res.command_id.clone(), res);
    }

    /// Updates strictly local UI view state for one device without bumping domain revision or affecting other devices.
    pub fn set_device_view(&mut self, device_id: &str, viewed_workflow_id: &str) {
        let entry = self
            .device_views
            .entry(device_id.to_string())
            .or_default();
        entry.viewed_workflow_id = viewed_workflow_id.to_string();
    }

    pub fn apply_event_to_device(
        &mut self,
        device_id: &str,
        event_seq: u64,
        domain: &str,
        domain_revision: u64,
    ) -> bool {
        let entry = self
            .device_views
            .entry(device_id.to_string())
            .or_default();
        if event_seq <= entry.last_applied_seq {
            return false; // STALE_OUT_OF_ORDER_EVENT dropped
        }
        entry.last_applied_seq = event_seq;
        entry
            .domain_revisions
            .insert(domain.to_string(), domain_revision);
        true
    }
}

/// Durable entry in the Project Shared Context Ledger for bounded, bidirectional
/// delta synchronization across Exchange (Codex), Survey (Hydrogen/Helium),
/// Plan (Codex), Plan Adjustment, and Workflow Analysis/Acceptance/Milestones.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ProjectContextEntry {
    pub seq: u64,
    pub project_key: String,
    pub epoch: u64,
    pub source_mode: String,
    pub source_slot_id: String,
    pub source_session_id: String,
    pub actor_label: String,
    pub user_prompt: String,
    pub summary_body: String,
    pub git_head: String,
    pub workflow_id: String,
    pub settled: bool,
    pub created_at_ms: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v31_chat_defaults_and_read_only_channels() {
        assert_eq!(GeneralChatMode::default(), GeneralChatMode::Exchange);
        assert!(is_writable_chat_channel("general"));
        for ro in [
            "neon",
            "carbon",
            "hydrogen",
            "neon_orch",
            "carbon_orch",
            "codex_reviewer",
            "luna",
        ] {
            assert!(!is_writable_chat_channel(ro));
        }
        assert_eq!(
            suggested_mode_switch_for_text(
                GeneralChatMode::Exchange,
                "Hãy lập kế hoạch bộ lọc âm thanh"
            ),
            Some(GeneralChatMode::Plan)
        );
        assert_eq!(
            suggested_mode_switch_for_text(GeneralChatMode::Plan, "lập kế hoạch"),
            None
        );
    }

    #[test]
    fn v31_p0_01_authorize_transition_blocks_bypass_and_stale_requests() {
        let req = PendingRequestRef {
            request_id: "REQ-1".into(),
            request_version: 2,
            kind: "gui_grant".into(),
            recovery_session_id: "REC-1".into(),
            attempt_no: 1,
            is_pending: true,
        };
        let err = authorize_transition(TransitionAuthContext {
            pc_online: true,
            workflow_cancelled: false,
            require_not_cancelled: true,
            expected_stage_id: Some("stg-2"),
            actual_stage_id: "stg-2",
            incomplete_dependencies: &[],
            expected_request_kind: Some("command_grant"),
            active_request: Some(&req),
            caller_request_id: Some("REQ-1"),
            caller_request_version: Some(2),
            caller_recovery_session_id: Some("REC-1"),
            caller_attempt_no: Some(1),
            required_grant: None,
            now_ms: 1_000,
        });
        assert_eq!(err, Err("PRECONDITION_FAILED"));

        let stale = authorize_transition(TransitionAuthContext {
            pc_online: true,
            workflow_cancelled: false,
            require_not_cancelled: true,
            expected_stage_id: Some("stg-2"),
            actual_stage_id: "stg-2",
            incomplete_dependencies: &[],
            expected_request_kind: Some("gui_grant"),
            active_request: Some(&req),
            caller_request_id: Some("REQ-1"),
            caller_request_version: Some(1),
            caller_recovery_session_id: Some("REC-1"),
            caller_attempt_no: Some(1),
            required_grant: None,
            now_ms: 1_000,
        });
        assert_eq!(stale, Err("STALE_REQUEST_VERSION"));

        let deps = vec!["step-1".to_string()];
        let dep_err = authorize_transition(TransitionAuthContext {
            pc_online: true,
            workflow_cancelled: false,
            require_not_cancelled: true,
            expected_stage_id: None,
            actual_stage_id: "stg-2",
            incomplete_dependencies: &deps,
            expected_request_kind: None,
            active_request: None,
            caller_request_id: None,
            caller_request_version: None,
            caller_recovery_session_id: None,
            caller_attempt_no: None,
            required_grant: None,
            now_ms: 1_000,
        });
        assert_eq!(dep_err, Err("DEPS_NOT_COMPLETED"));
    }

    #[test]
    fn v31_p0_02_nine_dim_grant_ttl_and_isolation() {
        let mut g = GrantRecord {
            grant_id: "GR-1".into(),
            host_id: "HOST-A".into(),
            workspace_root: "C:/ws".into(),
            workflow_id: "WF-204".into(),
            stage_id: "stg-2".into(),
            step_id: "step-22".into(),
            recovery_session_id: "REC-1".into(),
            grantee_agent: "Carbon Orchestrator".into(),
            grant_kind: GrantKind::OrchestratorTempRescue,
            file_scope: vec!["a.ts".into()],
            allowed_operations: vec!["gui_control".into()],
            command_spec: None,
            expires_at_ms: 10_000,
            status: GrantStatus::Active,
            audit_history: vec![],
        };
        assert!(g.is_isolated_temp_rescue());

        // Cross-step blocked
        let wrong_step = check_grant_usable(
            &mut g,
            5_000,
            &GrantCheckContext {
                host_id: "HOST-A",
                workspace_root: "C:/ws",
                workflow_id: "WF-204",
                stage_id: "stg-2",
                step_id: "step-99",
                recovery_session_id: "REC-1",
                agent: "Carbon Orchestrator",
                operation: "gui_control",
                paths: &[],
            },
        );
        assert_eq!(wrong_step, Err("STEP_MISMATCH"));

        // Expired after clock advances
        let expired = check_grant_usable(
            &mut g,
            10_001,
            &GrantCheckContext {
                host_id: "HOST-A",
                workspace_root: "C:/ws",
                workflow_id: "WF-204",
                stage_id: "stg-2",
                step_id: "step-22",
                recovery_session_id: "REC-1",
                agent: "Carbon Orchestrator",
                operation: "gui_control",
                paths: &[],
            },
        );
        assert_eq!(expired, Err("GRANT_EXPIRED"));
        assert_eq!(g.status, GrantStatus::Expired);
    }

    #[test]
    fn v31_p0_03_persistent_defects_and_selective_invalidation() {
        let mut d1 = BTreeMap::new();
        d1.insert("ass.ts".to_string(), "sha-old".to_string());
        let ev1 = EvidenceLedgerRecord {
            evidence_id: "EV-1".into(),
            workflow_id: "WF-209".into(),
            stage_id: "s2".into(),
            step_id: "2.1".into(),
            attempt_no: 1,
            operation_id: "OP-1".into(),
            agent: "Carbon".into(),
            plan_version: 1,
            kind: "log".into(),
            title: "t.log".into(),
            source_digests: d1.clone(),
            content_ref: "ok".into(),
            created_at_ms: 1,
        };
        let mut live = BTreeMap::new();
        live.insert("ass.ts".to_string(), "sha-new".to_string());
        assert_eq!(
            evaluate_evidence_validity(&ev1, &live, &BTreeSet::new()),
            EvidenceValidity::Invalidated
        );

        let defects = vec![OpenDefectRecord {
            defect_code: "ASS_TIMECODE_99H".into(),
            path: "ass.ts".into(),
            detected_at_sha: "sha-new".into(),
            message: "overflow > 99h".into(),
            detected_at_ms: 2,
        }];
        assert_eq!(
            evaluate_step_recheck(&defects, &[ev1.clone()], &d1, &BTreeSet::new()),
            "defect_persists"
        );
    }

    #[test]
    fn v31_p0_04_plan_patch_origin_guard() {
        let patch = PlanPatchRequest {
            patch_id: "P1".into(),
            source_channel: "general".into(),
            source_mode: GeneralChatMode::AdjustPlan,
            workflow_id: "WF-209".into(),
            base_plan_version: 1,
            summary: "add emoji test".into(),
            affected_paths: vec!["ass.ts".into()],
        };
        assert_eq!(
            validate_plan_patch_origin("neon", GeneralChatMode::AdjustPlan, &patch, 1),
            Err("ADJUST_OUTSIDE_GENERAL_CHAT")
        );
        assert_eq!(
            validate_plan_patch_origin("general", GeneralChatMode::Exchange, &patch, 1),
            Err("ADJUST_WRONG_CHAT_MODE")
        );
        assert_eq!(
            validate_plan_patch_origin("general", GeneralChatMode::AdjustPlan, &patch, 2),
            Err("STALE_PLAN_VERSION")
        );
        assert!(validate_plan_patch_origin("general", GeneralChatMode::AdjustPlan, &patch, 1).is_ok());
    }

    #[test]
    fn v31_p0_05_workspace_lock_and_carbon_sod() {
        let mut table = WorkspaceLockTable::default();
        assert_eq!(
            table.acquire(WorkspaceLockRecord {
                workspace_root: "C:/ws".into(),
                workflow_id: "WF-204".into(),
                step_id: "1.2".into(),
                agent: "Neon".into(),
                operation_id: "OP-1".into(),
                lock_kind: "source_write".into(),
                paths: vec!["a.ts".into()],
                acquired_at_ms: 1,
                status: WorkspaceLockStatus::Active,
            }),
            Ok(false)
        );
        assert_eq!(
            table.acquire(WorkspaceLockRecord {
                workspace_root: "C:/ws".into(),
                workflow_id: "WF-209".into(),
                step_id: "1.2".into(),
                agent: "Carbon".into(),
                operation_id: "OP-2".into(),
                lock_kind: "source_write".into(),
                paths: vec!["b.ts".into()],
                acquired_at_ms: 2,
                status: WorkspaceLockStatus::Active,
            }),
            Err("WORKSPACE_LOCKED")
        );
        table.mark_interrupted("C:/ws");
        assert_eq!(
            table.reconcile_interrupted("C:/ws", false),
            Err("STOP_NOT_CONFIRMED")
        );
        assert!(table.reconcile_interrupted("C:/ws", true).is_ok());

        let mut authors = BTreeSet::new();
        assert_eq!(
            check_agent_write_sod("Carbon", WriteFileCategory::Artifact, false, &mut authors),
            Ok(false)
        );
        assert_eq!(
            check_agent_write_sod(
                "Carbon",
                WriteFileCategory::ProductSource,
                false,
                &mut authors
            ),
            Err("READ_ONLY_AGENT_UPGRADE_REQUIRED")
        );
        assert_eq!(
            check_agent_write_sod(
                "Carbon",
                WriteFileCategory::ProductSource,
                true,
                &mut authors
            ),
            Ok(true)
        );
        assert_eq!(
            verify_independent_verifier("Carbon", &authors),
            Err("SOD_SELF_VERIFY_BLOCKED")
        );
        assert_eq!(
            verify_independent_verifier("Carbon Orchestrator", &authors),
            Err("SOD_SELF_VERIFY_BLOCKED")
        );
    }

    #[test]
    fn v31_p0_06_auto_mode_and_fixed_threshold() {
        assert_eq!(MAX_NO_PROGRESS_ATTEMPTS, 3);
        assert!(!BlockerCategory::WaitingPermission.counts_as_failed_attempt());
        assert!(!BlockerCategory::Disconnected.counts_as_failed_attempt());
        assert!(!BlockerCategory::WriteConflict.counts_as_failed_attempt());
        assert!(BlockerCategory::CodeError.counts_as_failed_attempt());

        let prev = AttemptMetrics {
            tests_passed: 1,
            tests_failed: 2,
            tree_sha: "aaa".into(),
            error_code: "E1".into(),
        };
        let same = AttemptMetrics {
            tests_passed: 1,
            tests_failed: 2,
            tree_sha: "aaa".into(),
            error_code: "E1".into(),
        };
        assert!(!evaluate_substantive_progress(Some(&prev), &same, &[]));
        let better = AttemptMetrics {
            tests_passed: 2,
            tests_failed: 1,
            tree_sha: "bbb".into(),
            error_code: "E1".into(),
        };
        assert!(evaluate_substantive_progress(Some(&prev), &better, &[]));

        let cancelled = classify_auto_mode_step(true, true, true, 0, false, None, "not_started", false);
        assert_eq!(cancelled.action, "stopped_cancelled");
        let halted = classify_auto_mode_step(false, true, true, 3, false, None, "failed", true);
        assert_eq!(halted.reason, BlockerCategory::NoSubstantiveProgress);
    }

    #[test]
    fn v31_p0_08_synchub_conflict_dedupe_and_device_isolation() {
        let mut hub = SyncHubState::default();
        assert_eq!(hub.check_or_replay_command("C1", "workflow", Some(1)), Ok(None));
        let (seq, rev) = hub.bump_domain("workflow");
        hub.record_command_result(SyncCommandResult {
            ok: true,
            command_id: "C1".into(),
            status: "completed".into(),
            error: None,
            deduplicated: false,
            server_seq: seq,
            domain_revision: rev,
        });
        let replay = hub
            .check_or_replay_command("C1", "workflow", Some(1))
            .unwrap()
            .unwrap();
        assert!(replay.deduplicated);
        let conflict = hub
            .check_or_replay_command("C2", "workflow", Some(1))
            .unwrap_err();
        assert_eq!(conflict.error.as_deref(), Some("REVISION_CONFLICT"));

        hub.set_device_view("pc", "WF-204");
        hub.set_device_view("mobile", "WF-198");
        assert_eq!(hub.device_views["pc"].viewed_workflow_id, "WF-204");
        assert_eq!(hub.device_views["mobile"].viewed_workflow_id, "WF-198");
        assert!(hub.apply_event_to_device("pc", 2, "workflow", 2));
        assert!(!hub.apply_event_to_device("pc", 1, "workflow", 1));
    }
}
