pub mod bridge_docs;
pub mod chat_images;
pub mod commit_luna;
pub mod streamlined_wf;
pub mod translator;
pub mod v31_ops;
pub mod v4_router;

#[cfg(not(test))]
use crate::adapters::agy::read_agy_usage_quota;
use crate::adapters::agy::{
    check_hard_da4_prohibition, compute_referenced_workspace_file_sha256, detect_agy_runtime,
    is_protected_da4_path, list_agy_sessions, normalize_command_fingerprint, probe_agy_environment,
    AgyConnection, ApprovedCommandGrant, BlockedToolRequestRecord, DynamicTurnGrants,
    LiveEscalationResolution, LivePermissionEscalationCandidate, LivePermissionEscalationMsg,
    NativeTurnPermissionPolicy,
};
#[cfg(not(test))]
use crate::adapters::codex::probe_codex_quota_only;
use crate::adapters::codex::{
    detect_codex_runtime, list_codex_threads, probe_codex_environment, CodexConnection,
};
use crate::adapters::{
    is_prohibited_agy_orchestrator_model, ConnectError, HistoryMessage, ModelOption, ProviderKind,
    QuotaSnapshot, RuntimeAvailability, SessionAvailability, SessionSummary, SlotConnectionState,
    SlotOperationState, TurnEndKind, TurnEvent, TurnOutcome,
};
use std::time::Duration;
use crate::governance::{
    AgentRole, ApprovalActor, ApprovalCondition, ApprovalRecord, ApprovalScope, ApprovalStatus,
    AuthorityTier, AutonomyDecisionClass, EnforcementBoundary, EvaluationRequest, GovernanceAction,
    GovernanceDecisionRecord, GovernanceEngine, GovernanceSnapshot, OwnershipMode, OwnershipState,
    PermissionEvaluation, PermissionOutcome, VcpCandidateEvidence, VcpEligibilityResult,
    VerificationReferenceRecord, WorkspaceOwnershipRecord,
};
use crate::orchestration::plan::{
    default_direct_chat_agy_effort, extract_legacy_scope_expansion_proposal,
    extract_partial_test_score, extract_structured_scope_expansion_request,
    resolve_agy_effort_capability, resolve_agy_model_capability, response_requests_revision,
    split_scope_path_and_line, ScopeEvidenceRef, ScopeExpansionMetadata, WorkflowPlanProposal,
};
use crate::orchestration::workspace::{
    capture_workspace_snapshot, compare_workspace_snapshots, compute_target_files_digest_manifest,
    format_digest_manifest_summary, sha256_bytes, WorkspaceObservationSnapshot,
};
use crate::orchestration::{
    BudgetReservation, BudgetReservationState, ExecutionAttempt, ExecutionMode,
    FlexibleSlotContextState, HandoverEvaluation, OperationKind, OperationState, OrchestratedTask,
    OrchestrationControlState, OrchestrationEngine, OrchestrationSnapshot, QueuedRepairReuseStatus,
    RuntimeOperation, TaskAssignment, TaskState, WaitingReason,
};
use crate::storage::{
    clamp_evidence_handover_bytes, clamp_max_journal_rows, clamp_shared_budget_limit,
    default_shared_budget_limit, AppSettingsRecord, ArtifactRegistryRecord, FavoriteSessionRecord,
    MessageTranslationRecord, PersistedBudgetRecord, PersistedMessageRecord, PersistedSlotRecord,
    RegisteredProjectRecord, SessionLabelRecord, StateStore, DEFAULT_EVIDENCE_HANDOVER_MAX_BYTES,
};
use chrono::{DateTime, Local, TimeZone, Utc};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
#[cfg(not(test))]
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, oneshot, Mutex as AsyncMutex};
use translator::{translation_source_hash, SidecarTranslator};
use uuid::Uuid;

/// Approved persistent Agent Slots (`PAS01-PAS05` workflow slots + `Agent 6` ad-hoc +
/// `Neon Orchestrator` / `Carbon Orchestrator` V3.1 recovery executors).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum SlotId {
    Codex,
    Hydrogen,
    Neon,
    Carbon,
    Flexible,
    Agent6,
    NeonOrchestrator,
    CarbonOrchestrator,
}

impl SlotId {
    pub const ALL: [SlotId; 8] = [
        SlotId::Codex,
        SlotId::Hydrogen,
        SlotId::Neon,
        SlotId::Carbon,
        SlotId::Flexible,
        SlotId::Agent6,
        SlotId::NeonOrchestrator,
        SlotId::CarbonOrchestrator,
    ];

    #[allow(dead_code)]
    pub const WORKFLOW_SLOTS: [SlotId; 5] = [
        SlotId::Codex,
        SlotId::Hydrogen,
        SlotId::Neon,
        SlotId::Carbon,
        SlotId::Flexible,
    ];

    pub fn is_orchestrator_slot(self) -> bool {
        matches!(self, SlotId::NeonOrchestrator | SlotId::CarbonOrchestrator)
    }

    pub fn is_read_only_channel(self) -> bool {
        // V3.1 Decision 2.1 / Section 11: ONLY `Kênh chung — Codex` allows user chat input;
        // every individual agent channel (01 Codex .. 08 Carbon Orchestrator) is read-only history!
        true
    }

    pub fn is_workflow_slot(self) -> bool {
        !matches!(self, SlotId::Agent6)
    }

    pub fn from_index(idx: i32) -> Self {
        match idx {
            1 => SlotId::Hydrogen,
            2 => SlotId::Neon,
            3 => SlotId::Carbon,
            4 => SlotId::Flexible,
            5 => SlotId::Agent6,
            6 => SlotId::NeonOrchestrator,
            7 => SlotId::CarbonOrchestrator,
            _ => SlotId::Codex,
        }
    }

    #[allow(dead_code)]
    pub fn from_id_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "codex" | "sol" | "gpt-6.2-sol" => Some(SlotId::Codex),
            "hydrogen" | "hydragon" => Some(SlotId::Hydrogen),
            "neon" => Some(SlotId::Neon),
            "carbon" => Some(SlotId::Carbon),
            "flexible" => Some(SlotId::Flexible),
            "agent6" | "agent_6" | "agent-6" | "helium" => Some(SlotId::Agent6),
            "neon_orchestrator" | "neon-orchestrator" | "neon_orch" | "neon orchestrator" => {
                Some(SlotId::NeonOrchestrator)
            }
            "carbon_orchestrator"
            | "carbon-orchestrator"
            | "carbon_orch"
            | "carbon orchestrator" => Some(SlotId::CarbonOrchestrator),
            _ => None,
        }
    }

    pub fn as_index(self) -> usize {
        match self {
            SlotId::Codex => 0,
            SlotId::Hydrogen => 1,
            SlotId::Neon => 2,
            SlotId::Carbon => 3,
            SlotId::Flexible => 4,
            SlotId::Agent6 => 5,
            SlotId::NeonOrchestrator => 6,
            SlotId::CarbonOrchestrator => 7,
        }
    }

    pub fn id_str(self) -> &'static str {
        match self {
            SlotId::Codex => "codex",
            SlotId::Hydrogen => "hydrogen",
            SlotId::Neon => "neon",
            SlotId::Carbon => "carbon",
            SlotId::Flexible => "flexible",
            SlotId::Agent6 => "agent6",
            SlotId::NeonOrchestrator => "neon_orchestrator",
            SlotId::CarbonOrchestrator => "carbon_orchestrator",
        }
    }

    #[allow(dead_code)]
    pub fn slot_number(self) -> &'static str {
        match self {
            SlotId::Codex => "01",
            SlotId::Hydrogen => "02",
            SlotId::Neon => "03",
            SlotId::Carbon => "04",
            SlotId::Flexible => "05",
            SlotId::Agent6 => "06",
            SlotId::NeonOrchestrator => "07",
            SlotId::CarbonOrchestrator => "08",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            SlotId::Codex => "Codex",
            SlotId::Hydrogen => "Hydrogen",
            SlotId::Neon => "Neon",
            SlotId::Carbon => "Carbon",
            SlotId::Flexible => "Flexible",
            SlotId::Agent6 => "Helium",
            SlotId::NeonOrchestrator => "Neon Orchestrator",
            SlotId::CarbonOrchestrator => "Carbon Orchestrator",
        }
    }

    pub fn badge_label(self) -> String {
        format!("Slot {} · {}", self.as_index() + 1, self.display_name())
    }

    pub fn default_provider(self) -> ProviderKind {
        match self {
            SlotId::Codex => ProviderKind::Codex,
            SlotId::Hydrogen
            | SlotId::Neon
            | SlotId::Carbon
            | SlotId::Flexible
            | SlotId::Agent6
            | SlotId::NeonOrchestrator
            | SlotId::CarbonOrchestrator => ProviderKind::Agy,
        }
    }

    /// Stage 1 (`PAS01..PAS05`): Slot 1 (`Codex`) is fixed to `ProviderKind::Codex`,
    /// and AGY Slots (`Hydrogen`, `Neon`, `Carbon`, `Flexible`, `Agent6`, Orchestrators) are fixed to `ProviderKind::Agy`.
    pub fn allows_provider_switch(self) -> bool {
        false
    }

    /// Fixed AGY slots enforce their approved model identity against cross-assignment.
    /// Dedicated V3.1 Orchestrator slots (`NeonOrchestrator`, `CarbonOrchestrator`) enforce their
    /// dedicated AGY Orchestrator models exclusively.
    pub fn expected_fixed_model(self) -> Option<&'static str> {
        match self {
            SlotId::Hydrogen => Some("gemini-4-hydrogen"),
            SlotId::Agent6 => Some("gemini-helium"),
            SlotId::Neon => Some("gemini-4-neon"),
            SlotId::Carbon => Some("gemini-4-carbon"),
            SlotId::NeonOrchestrator => Some("gemini-pro-orchestrator-neon"),
            SlotId::CarbonOrchestrator => Some("gemini-pro-orchestrator"),
            SlotId::Codex | SlotId::Flexible => None,
        }
    }

    pub fn allows_model(self, model_id: &str) -> bool {
        let trimmed = model_id.trim();
        if trimmed.is_empty() {
            return true;
        }
        // V4.0 §2 P0: Coordinator (`Codex`) MUST NEVER run `gpt-6-luna` (commit-only model).
        if self == SlotId::Codex
            && trimmed.eq_ignore_ascii_case(crate::orchestration::v4_department::LUNA_COMMIT_MODEL_ID)
        {
            return false;
        }
        if self.is_orchestrator_slot() {
            return self
                .expected_fixed_model()
                .is_some_and(|expected| trimmed.eq_ignore_ascii_case(expected));
        }
        if is_prohibited_agy_orchestrator_model(trimmed) {
            return false;
        }
        match self.expected_fixed_model() {
            Some(expected) => trimmed.eq_ignore_ascii_case(expected),
            None => true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LiveMessage {
    pub id: u64,
    pub message_uid: String,
    pub native_turn_id: String,
    pub native_item_id: String,
    pub slot_id: String,       // "codex" | "hydrogen" | "neon" | "carbon" | "flexible"
    pub sender_kind: String,   // "you" | "agent" | "bridge" | "error"
    pub author: String,
    pub model_badge: String,
    pub meta: String,
    pub body: String,
    pub provenance: String,    // "native" | "bridge_local" | "live"
    pub status: String,        // "completed" | "streaming" | "interrupted" | "cancelled" | "failed" | "unknown"
    pub status_text: String,   // Live progress hint inside empty streaming message bubbles (P0-B)
    pub streaming: bool,
    pub seq_order: i64,
    pub created_at_ms: i64,    // Monotonic epoch millis for unified 5-Agent chronological Group Chat (`Stage 3.5`)
}

#[derive(Debug, Clone)]
pub struct RuntimeEventLog {
    pub code: String,
    pub category: String,
    pub message: String,
    pub status: String,
}

#[derive(Debug, Clone, Default)]
pub struct ProviderEnvironmentView {
    pub availability: Option<RuntimeAvailability>,
    pub quota_snapshot: Option<QuotaSnapshot>,
    pub discovered_sessions: Vec<SessionSummary>,
    pub enum_summary: String,
    pub refreshing_sessions: bool,
    pub sessions_error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AgentSlotRuntimeView {
    pub slot_id: SlotId,
    pub provider: ProviderKind,
    pub connection_state: SlotConnectionState,
    pub operation_state: SlotOperationState,
    pub selected_session_id: String,
    pub selected_session_title: String,
    pub active_session_id: String,
    pub requested_model: String,
    pub requested_effort: String,
    pub observed_model: Option<String>,
    pub observed_effort: Option<String>,
    pub available_efforts: Vec<String>,
    pub session_generation: i64,
    pub current_assignment: String,
    pub assigned_role: AgentRole,
    pub last_operation_id: String,
    pub connected_at_unix: i64,
    pub history_loading: bool,
    pub history_loaded: bool,
    pub history_has_more: bool,
    pub history_next_cursor: Option<String>,
    pub history_notice: String,
    pub error: Option<String>,
    pub config_warning: Option<String>,
    pub is_orchestrator: bool,
    pub supports_session_recovery: bool,
    pub runtime_capabilities_label: String,
    pub active_recovery_session_id: String,
    pub active_recovery_workflow_id: String,
    pub active_recovery_step_id: String,
    pub messages: Vec<LiveMessage>,
}

impl AgentSlotRuntimeView {
    fn from_persisted(slot_id: SlotId, rec: Option<&PersistedSlotRecord>) -> Self {
        // PAS01..PAS05: Slot 1 is fixed to Codex; Slots 2..5 (including Flexible) are fixed to AGY.
        let provider = slot_id.default_provider();

        let op_state = rec
            .map(|r| SlotOperationState::from_db_str(&r.operation_state))
            .unwrap_or(SlotOperationState::Idle);
        let conn_state = if op_state == SlotOperationState::Unknown {
            SlotConnectionState::UnknownOperation
        } else {
            SlotConnectionState::Disconnected
        };

        Self {
            slot_id,
            provider,
            connection_state: conn_state,
            operation_state: op_state,
            selected_session_id: rec.map(|r| r.selected_session_id.clone()).unwrap_or_default(),
            selected_session_title: rec
                .map(|r| r.selected_session_title.clone())
                .unwrap_or_default(),
            active_session_id: String::new(), // NEVER restored as live connection!
            requested_model: match slot_id.expected_fixed_model() {
                Some(fixed) => fixed.to_string(),
                None => match slot_id {
                    SlotId::Flexible => rec
                        .map(|r| r.requested_model.trim())
                        .filter(|m| !m.is_empty() && !is_prohibited_agy_orchestrator_model(m))
                        .map(ToString::to_string)
                        .unwrap_or_else(|| "gemini-4-neon".to_string()),
                    SlotId::Codex => rec
                        .map(|r| r.requested_model.trim())
                        .filter(|m| {
                            !m.is_empty()
                                && !m.eq_ignore_ascii_case(
                                    crate::orchestration::v4_department::LUNA_COMMIT_MODEL_ID,
                                )
                        })
                        .map(ToString::to_string)
                        .unwrap_or_else(|| {
                            crate::orchestration::v4_department::SOL_MODEL_ID.to_string()
                        }),
                    _ => String::new(),
                },
            },
            requested_effort: rec
                .map(|r| r.requested_effort.trim().to_string())
                .filter(|e| !e.is_empty())
                .unwrap_or_else(|| match slot_id {
                    SlotId::Hydrogen => "high".into(),
                    SlotId::Neon | SlotId::Agent6 => "medium".into(),
                    SlotId::Carbon => "low".into(),
                    SlotId::Codex => {
                        crate::orchestration::v4_department::SOL_DEFAULT_EFFORT.to_string()
                    }
                    SlotId::Flexible
                    | SlotId::NeonOrchestrator
                    | SlotId::CarbonOrchestrator => String::new(),
                }),
            observed_model: rec
                .map(|r| r.observed_model.clone())
                .filter(|s| !s.is_empty()),
            observed_effort: rec
                .map(|r| r.observed_effort.clone())
                .filter(|s| !s.is_empty()),
            available_efforts: vec![],
            session_generation: rec.map(|r| r.session_generation).unwrap_or(0),
            current_assignment: rec
                .map(|r| r.current_assignment.clone())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "Idle (No assignment)".into()),
            assigned_role: rec
                .map(|r| r.assigned_role.trim())
                .filter(|s| !s.is_empty())
                .map(AgentRole::from_str)
                .filter(|role| role.is_allowed_for_slot(slot_id))
                .unwrap_or_else(|| AgentRole::default_for_slot(slot_id)),
            last_operation_id: rec.map(|r| r.last_operation_id.clone()).unwrap_or_default(),
            connected_at_unix: 0,
            history_loading: false,
            history_loaded: false,
            history_has_more: false,
            history_next_cursor: None,
            history_notice: String::new(),
            error: if op_state == SlotOperationState::Unknown {
                Some(
                    "Previous operation was interrupted before confirmation; inspect actual native state and acknowledge before reusing this slot."
                        .into(),
                )
            } else {
                None
            },
            config_warning: None,
            is_orchestrator: slot_id.is_orchestrator_slot(),
            supports_session_recovery: slot_id.default_provider() == ProviderKind::Agy,
            runtime_capabilities_label: match slot_id {
                SlotId::NeonOrchestrator => {
                    "AGY ACP 1.6 · Orchestrator (Neon) · session/resume · loadSession · Phục hồi môi trường, build & sửa lỗi (cấp quyền TTL)".into()
                }
                SlotId::CarbonOrchestrator => {
                    "AGY ACP 1.6 · Orchestrator (Carbon) · session/resume · loadSession · Kiểm chứng độc lập GUI/WAV & bằng chứng (cấp quyền TTL)".into()
                }
                SlotId::Codex => {
                    "Codex CLI · Điều phối Kênh chung (5 chế độ V3.1) · Không sửa mã trực tiếp".into()
                }
                _ => {
                    "AGY ACP 1.6 · session/resume · loadSession · Kênh lịch sử chỉ đọc".into()
                }
            },
            active_recovery_session_id: String::new(),
            active_recovery_workflow_id: String::new(),
            active_recovery_step_id: String::new(),
            messages: vec![],
        }
    }

    fn to_persisted(&self, workspace: &str) -> PersistedSlotRecord {
        PersistedSlotRecord {
            slot_id: self.slot_id.id_str().to_string(),
            provider: self.provider.as_str().to_string(),
            selected_session_id: self.selected_session_id.clone(),
            selected_session_title: self.selected_session_title.clone(),
            requested_model: self.requested_model.clone(),
            requested_effort: self.requested_effort.clone(),
            observed_model: self.observed_model.clone().unwrap_or_default(),
            observed_effort: self.observed_effort.clone().unwrap_or_default(),
            workspace_path: workspace.to_string(),
            session_generation: self.session_generation,
            current_assignment: self.current_assignment.clone(),
            assigned_role: self.assigned_role.as_str().to_string(),
            operation_state: self.operation_state.as_db_str().to_string(),
            last_operation_id: self.last_operation_id.clone(),
            updated_at: String::new(),
        }
    }
}

struct ResetOnDrop<F: FnOnce()>(Option<F>);

impl<F: FnOnce()> ResetOnDrop<F> {
    fn new(f: F) -> Self {
        Self(Some(f))
    }
}

impl<F: FnOnce()> Drop for ResetOnDrop<F> {
    fn drop(&mut self) {
        if let Some(f) = self.0.take() {
            f();
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct CachedWorkspaceFsInfo {
    pub project_statuses: HashMap<String, String>,
    pub active_is_git_repo: bool,
    pub git_workspaces: HashSet<String>,
    pub gitignore_status: bridge_docs::GitignoreBridgeStatus,
    pub exported_plan_folders_count: usize,
    pub ready_target_task_ids: HashSet<String>,
}

fn compute_workspace_fs_info_unlocked(
    projects: &[RegisteredProjectRecord],
    bridge_docs_folder: &str,
    tasks: &[OrchestratedTask],
) -> CachedWorkspaceFsInfo {
    let mut project_statuses = HashMap::with_capacity(projects.len());
    let mut git_workspaces = HashSet::new();
    for p in projects {
        let st = crate::storage::inspect_project_workspace_status(&p.workspace_path);
        if st == "Git Repo" {
            git_workspaces.insert(crate::governance::normalize_workspace_path(
                &p.workspace_path,
            ));
            git_workspaces.insert(crate::governance::normalize_workspace_path_canonical(
                &p.workspace_path,
            ));
        }
        project_statuses.insert(p.project_id.clone(), st.to_string());
    }

    let active_ws = projects
        .iter()
        .find(|p| p.is_selected)
        .or_else(|| projects.first())
        .map(|p| p.workspace_path.as_str())
        .unwrap_or("");
    let active_is_git_repo = !active_ws.trim().is_empty()
        && Path::new(active_ws.trim()).join(".git").exists();
    if active_is_git_repo {
        git_workspaces.insert(crate::governance::normalize_workspace_path(active_ws));
        git_workspaces.insert(crate::governance::normalize_workspace_path_canonical(
            active_ws,
        ));
    }
    let gitignore_status =
        bridge_docs::inspect_gitignore_bridge_status(active_ws, bridge_docs_folder);
    let exported_plan_folders_count =
        bridge_docs::count_exported_plan_folders(active_ws, bridge_docs_folder);

    let mut ready_target_task_ids = HashSet::new();
    for t in tasks {
        let ws_trim = t.workspace_path.trim();
        if !ws_trim.is_empty() {
            let lex = crate::governance::normalize_workspace_path(ws_trim);
            if !git_workspaces.contains(&lex) && Path::new(ws_trim).join(".git").exists() {
                git_workspaces.insert(lex);
                git_workspaces.insert(crate::governance::normalize_workspace_path_canonical(
                    ws_trim,
                ));
            }
        }
        if t.target_paths.is_empty()
            || verify_all_target_files_exist_non_empty(&t.workspace_path, &t.target_paths).is_ok()
        {
            ready_target_task_ids.insert(t.task_id.clone());
        }
    }

    CachedWorkspaceFsInfo {
        project_statuses,
        active_is_git_repo,
        git_workspaces,
        gitignore_status,
        exported_plan_folders_count,
        ready_target_task_ids,
    }
}

fn refresh_cached_workspace_fs_shared(inner: &Arc<TrackedRuntimeMutex>) {
    let (projects, folder, tasks) = {
        let g = inner.lock().unwrap();
        (
            g.snapshot.registered_projects.clone(),
            g.snapshot.app_settings.bridge_docs_folder.clone(),
            g.orchestration.tasks.clone(),
        )
    };
    let info = compute_workspace_fs_info_unlocked(&projects, &folder, &tasks);
    inner.lock().unwrap().snapshot.cached_fs = info;
}

#[derive(Debug, Clone)]
pub struct RuntimeSnapshot {
    pub snapshot_rev: u64,
    pub non_chat_revision: u64,
    pub codex_env: ProviderEnvironmentView,
    pub agy_env: ProviderEnvironmentView,
    pub slots: [AgentSlotRuntimeView; 8],
    pub favorites: Vec<FavoriteSessionRecord>,
    pub budgets: Vec<PersistedBudgetRecord>,
    pub registered_projects: Vec<RegisteredProjectRecord>,
    pub app_settings: AppSettingsRecord,
    pub plan_task_links: HashMap<String, String>,
    pub artifacts_registry: Vec<ArtifactRegistryRecord>,
    pub translations: HashMap<String, MessageTranslationRecord>,
    pub session_labels: HashMap<(String, String), SessionLabelRecord>,
    pub translating_keys: HashSet<String>,
    pub hidden_translation_keys: HashSet<String>,
    pub translation_errors: HashMap<String, String>,
    pub events: Vec<RuntimeEventLog>,
    pub governance: GovernanceSnapshot,
    pub orchestration: OrchestrationSnapshot,
    pub detecting: bool,
    pub quota_refreshing: bool,
    pub codex_mediating_permission: bool,
    pub codex_mediating_banner_text: String,
    pub blocked_tool_requests: HashMap<String, Vec<BlockedToolRequestRecord>>,
    pub orch_busy_action: String,
    pub approving_plan_uids: HashSet<String>,
    pub settings_busy_action: String,
    pub add_project_browsing: bool,
    pub default_workspace_browsing: bool,
    pub retry_backoff_in_flight: bool,
    pub auto_transition_in_flight: bool,
    pub cached_fs: CachedWorkspaceFsInfo,
    pub v31: v31_ops::V31RuntimeState,
    pub streamlined: streamlined_wf::StreamlinedRuntimeState,
    pub v4_capabilities: crate::orchestration::v4_department::HostCapabilityCatalog,
    pub v4_agent_messages: Vec<crate::orchestration::v4_department::AgentMessageEnvelope>,
    pub v4_delegations: Vec<crate::orchestration::v4_department::TaskDelegationRecord>,
    pub v4_context_packages: Vec<crate::orchestration::v4_department::ContextPackage>,
}

impl RuntimeSnapshot {
    pub fn slot(&self, slot_id: SlotId) -> &AgentSlotRuntimeView {
        &self.slots[slot_id.as_index()]
    }

    pub fn slot_mut(&mut self, slot_id: SlotId) -> &mut AgentSlotRuntimeView {
        &mut self.slots[slot_id.as_index()]
    }

    pub fn is_carbon_coordinator(&self) -> bool {
        self.app_settings
            .coordinator_agent
            .trim()
            .eq_ignore_ascii_case("carbon")
    }

    pub fn active_coordinator_slot(&self) -> SlotId {
        if self.is_carbon_coordinator() {
            SlotId::Carbon
        } else {
            SlotId::Codex
        }
    }

    pub fn active_coordinator_name(&self) -> &'static str {
        if self.is_carbon_coordinator() {
            "Carbon"
        } else {
            "Codex"
        }
    }

    pub fn codex_quota_exhausted(&self) -> bool {
        if self
            .codex_env
            .quota_snapshot
            .as_ref()
            .is_some_and(|q| q.is_quota_exhausted())
        {
            return true;
        }
        let c = self.slot(SlotId::Codex);
        if let Some(err) = c.error.as_deref() {
            let low = err.to_ascii_lowercase();
            if low.contains("quota")
                || low.contains("rate limit")
                || low.contains("usage limit")
                || low.contains("limit reached")
                || low.contains("insufficient_quota")
                || low.contains("429")
            {
                return true;
            }
        }
        if let Some(last_err) = c.messages.iter().rev().find(|m| m.sender_kind == "error") {
            let low = last_err.body.to_ascii_lowercase();
            if low.contains("quota")
                || low.contains("rate limit")
                || low.contains("usage limit")
                || low.contains("limit reached")
                || low.contains("insufficient_quota")
                || low.contains("429")
            {
                return true;
            }
        }
        false
    }

    pub fn has_any_orchestration_busy(&self) -> bool {
        self.active_operations() > 0
            || self.codex_mediating_permission
            || !self.orch_busy_action.is_empty()
            || self.retry_backoff_in_flight
            || self.orchestration.control.active_execution_op_id.is_some()
            || self
                .orchestration
                .operations
                .iter()
                .any(|o| o.state.is_in_flight())
    }

    pub fn active_operations(&self) -> usize {
        let slot_active = self
            .slots
            .iter()
            .filter(|s| {
                matches!(
                    s.operation_state,
                    SlotOperationState::Sending | SlotOperationState::Cancelling
                )
            })
            .count();
        let orch_active = if self.orchestration.control.active_execution_op_id.is_some() {
            1
        } else {
            0
        };
        slot_active.max(orch_active)
    }

    pub fn connected_agy_slots(&self) -> usize {
        self.slots
            .iter()
            .filter(|s| {
                s.provider == ProviderKind::Agy
                    && s.connection_state == SlotConnectionState::Connected
            })
            .count()
    }

    pub fn recovery_label(&self) -> &'static str {
        if self
            .slots
            .iter()
            .any(|s| s.operation_state == SlotOperationState::Unknown)
            || self.governance.ownerships.iter().any(|o| {
                o.state == OwnershipState::UncertainReconciliationRequired
                    || o.state == OwnershipState::Suspended
            })
            || self
                .orchestration
                .operations
                .iter()
                .any(|o| o.state == OperationState::Unknown)
        {
            "Reconciliation Required"
        } else if self.orchestration.control.manual_pause_active
            || self.orchestration.control.control_state == OrchestrationControlState::Paused
        {
            "Paused (Manual)"
        } else if self.active_operations() > 0 {
            "Turn Active"
        } else if self.slots.iter().any(|s| s.error.is_some()) {
            "Attention Needed"
        } else {
            "Clear"
        }
    }

    pub fn assigned_slot_for(&self, provider: ProviderKind, session_id: &str) -> Option<SlotId> {
        if session_id.trim().is_empty() {
            return None;
        }
        self.slots
            .iter()
            .find(|s| {
                s.provider == provider
                    && (s.active_session_id == session_id || s.selected_session_id == session_id)
            })
            .map(|s| s.slot_id)
    }

    pub fn provider_models(&self, provider: ProviderKind) -> &[ModelOption] {
        match provider {
            ProviderKind::Codex => self
                .codex_env
                .availability
                .as_ref()
                .map(|a| a.available_models.as_slice())
                .unwrap_or(&[]),
            ProviderKind::Agy => self
                .agy_env
                .availability
                .as_ref()
                .map(|a| a.available_models.as_slice())
                .unwrap_or(&[]),
        }
    }
}

enum SlotHandle {
    Codex(CodexConnection),
    Agy(AgyConnection),
}

impl SlotHandle {
    async fn shutdown(self) {
        match self {
            SlotHandle::Codex(c) => c.shutdown().await,
            SlotHandle::Agy(a) => a.shutdown().await,
        }
    }
}

pub(crate) struct TrackedRuntimeMutex(Mutex<RuntimeInner>);

struct TrackedRuntimeGuard<'a> {
    guard: std::sync::MutexGuard<'a, RuntimeInner>,
    mutated: bool,
}

impl<'a> std::ops::Deref for TrackedRuntimeGuard<'a> {
    type Target = RuntimeInner;
    fn deref(&self) -> &Self::Target {
        &self.guard
    }
}

impl<'a> std::ops::DerefMut for TrackedRuntimeGuard<'a> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        if !self.mutated {
            self.mutated = true;
            self.guard.cached_snapshot_arc = None;
            self.guard.snapshot.snapshot_rev =
                self.guard.snapshot.snapshot_rev.wrapping_add(1).max(1);
        }
        &mut self.guard
    }
}

impl TrackedRuntimeMutex {
    fn new(inner: RuntimeInner) -> Self {
        Self(Mutex::new(inner))
    }

    fn lock(&self) -> std::sync::LockResult<TrackedRuntimeGuard<'_>> {
        match self.0.lock() {
            Ok(guard) => Ok(TrackedRuntimeGuard {
                guard,
                mutated: false,
            }),
            Err(pe) => Err(std::sync::PoisonError::new(TrackedRuntimeGuard {
                guard: pe.into_inner(),
                mutated: false,
            })),
        }
    }

    /// Returns a zero-copy `Arc<RuntimeSnapshot>`, caching the clone once per mutation revision.
    fn snapshot_arc(&self) -> Arc<RuntimeSnapshot> {
        let mut guard = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(ref arc) = guard.cached_snapshot_arc {
            return Arc::clone(arc);
        }
        let arc = Arc::new(guard.snapshot.clone());
        guard.cached_snapshot_arc = Some(Arc::clone(&arc));
        arc
    }
}

pub(crate) struct RuntimeInner {
    snapshot: RuntimeSnapshot,
    cached_snapshot_arc: Option<Arc<RuntimeSnapshot>>,
    governance: GovernanceEngine,
    orchestration: OrchestrationEngine,
    next_msg_id: u64,
    last_live_msg_ms: i64,
    next_seq_by_session: HashMap<(String, String), i64>,
    cancels: HashMap<SlotId, oneshot::Sender<()>>,
    connect_epoch: HashMap<SlotId, u64>,
    connect_aborts: HashMap<SlotId, tokio::task::AbortHandle>,
    retry_backoff_cancel: Option<oneshot::Sender<()>>,
    codex_da2_active: bool,
    task_dynamic_grants: HashMap<String, Arc<Mutex<DynamicTurnGrants>>>,
    pending_user_escalation_reasons: HashMap<String, String>,
    in_turn_da3_escalated_ops: HashSet<String>,
    auto_da2_postblock_attempts: HashMap<String, u32>,
    delegation_pending_ops: HashSet<String>,
    dispatched_delegation_keys: HashSet<String>,
    v4: v4_router::V4DepartmentState,
}

impl RuntimeInner {
    fn from_store(store: &StateStore) -> Self {
        let persisted_slots = store.load_slots().unwrap_or_default();
        let by_id: HashMap<&str, &PersistedSlotRecord> = persisted_slots
            .iter()
            .map(|r| (r.slot_id.as_str(), r))
            .collect();

        let mut slots = [
            AgentSlotRuntimeView::from_persisted(SlotId::Codex, by_id.get("codex").copied()),
            AgentSlotRuntimeView::from_persisted(SlotId::Hydrogen, by_id.get("hydrogen").copied()),
            AgentSlotRuntimeView::from_persisted(SlotId::Neon, by_id.get("neon").copied()),
            AgentSlotRuntimeView::from_persisted(SlotId::Carbon, by_id.get("carbon").copied()),
            AgentSlotRuntimeView::from_persisted(SlotId::Flexible, by_id.get("flexible").copied()),
            AgentSlotRuntimeView::from_persisted(SlotId::Agent6, by_id.get("agent6").copied()),
            AgentSlotRuntimeView::from_persisted(
                SlotId::NeonOrchestrator,
                by_id.get("neon_orchestrator").copied(),
            ),
            AgentSlotRuntimeView::from_persisted(
                SlotId::CarbonOrchestrator,
                by_id.get("carbon_orchestrator").copied(),
            ),
        ];

        // Restore persisted Bridge-local / cached native messages immediately on startup
        // WITHOUT auto-connecting or sending any AI prompts.
        let mut max_persisted_ms: i64 = 0;
        let mut next_msg_id: u64 = 1;
        let mut next_seq_by_session: HashMap<(String, String), i64> = HashMap::new();
        for slot in &mut slots {
            if !slot.selected_session_id.is_empty() {
                if let Ok(saved) = store.load_conversation_messages(
                    slot.provider.as_str(),
                    &slot.selected_session_id,
                    120,
                ) {
                    if !saved.is_empty() {
                        let model_badge = slot_model_badge(slot);
                        let mut max_seq: i64 = 0;
                        for rec in saved {
                            let id = next_msg_id;
                            next_msg_id += 1;
                            let lm = live_message_from_persisted(
                                id,
                                slot.slot_id,
                                &model_badge,
                                rec,
                            );
                            if lm.created_at_ms > max_persisted_ms {
                                max_persisted_ms = lm.created_at_ms;
                            }
                            if lm.seq_order > max_seq {
                                max_seq = lm.seq_order;
                            }
                            slot.messages.push(lm);
                        }
                        next_seq_by_session.insert(
                            (
                                slot.provider.as_str().to_string(),
                                slot.selected_session_id.clone(),
                            ),
                            max_seq.saturating_add(10),
                        );
                        slot.history_loaded = true;
                    }
                }
            }
        }

        let favorites = store.load_favorites().unwrap_or_default();
        let registered_projects = store.load_registered_projects().unwrap_or_default();
        let app_settings = store.load_app_settings().unwrap_or_default();
        let plan_task_links = store.load_plan_task_links().unwrap_or_default();
        let artifacts_registry = store.load_artifacts_registry().unwrap_or_default();
        let translations = store.load_message_translations().unwrap_or_default();
        let session_labels = store.load_session_labels().unwrap_or_default();
        for slot in &mut slots {
            if !slot.selected_session_id.is_empty() {
                let lbl = session_labels
                    .get(&(slot.provider.as_str().to_string(), slot.selected_session_id.clone()));
                if lbl.is_some() || is_placeholder_session_title(&slot.selected_session_title) {
                    slot.selected_session_title = format_session_title_with_label(
                        Some(slot.selected_session_title.as_str()),
                        &slot.selected_session_id,
                        lbl,
                    );
                }
            }
        }
        let budgets = store.load_budgets().unwrap_or_else(|_| {
            vec![
                PersistedBudgetRecord { key: "planning_revision".into(), label: "Planning Revision".into(), used: 0, limit: 5 },
                PersistedBudgetRecord { key: "implementation_revision".into(), label: "Implementation Revision".into(), used: 0, limit: 5 },
                PersistedBudgetRecord { key: "dynamic_replanning".into(), label: "Dynamic Replanning".into(), used: 0, limit: 3 },
                PersistedBudgetRecord { key: "transport_retry".into(), label: "Transport Retry".into(), used: 0, limit: 3 },
                PersistedBudgetRecord { key: "reassessment".into(), label: "Reassessment".into(), used: 0, limit: 2 },
            ]
        });

        let approvals = store.load_governance_approvals().unwrap_or_default();
        let ownerships = store.load_governance_ownerships().unwrap_or_default();
        let recent_decisions = store.load_recent_governance_decisions(60).unwrap_or_default();
        let verification_refs = store.load_verification_refs().unwrap_or_default();
        let governance = GovernanceEngine::new(
            vec![],
            approvals,
            ownerships,
            recent_decisions,
            verification_refs,
        );
        let governance_snapshot = governance.snapshot();

        let orch_control = store.load_orchestration_control().unwrap_or_default();
        let orch_tasks = store.load_orchestrated_tasks().unwrap_or_default();
        let orch_assignments = store.load_orchestration_assignments().unwrap_or_default();
        let orch_participations = store.load_orchestration_participations().unwrap_or_default();
        let orch_ops = store.load_orchestration_operations().unwrap_or_default();
        let orch_attempts = store.load_orchestration_attempts().unwrap_or_default();
        let orch_budget_res = store
            .load_orchestration_budget_reservations()
            .unwrap_or_default();
        let orchestration = OrchestrationEngine::new(
            orch_control,
            orch_tasks,
            orch_assignments,
            orch_participations,
            orch_ops,
            orch_attempts,
            orch_budget_res,
        );
        let orchestration_snapshot = orchestration.snapshot();
        let initial_cached_fs = compute_workspace_fs_info_unlocked(
            &registered_projects,
            &app_settings.bridge_docs_folder,
            &orchestration_snapshot.tasks,
        );

        let v4_state = v4_router::V4DepartmentState::from_store(store);
        let initial_v4_caps = v4_state.capabilities.clone();
        let initial_v4_msgs = v4_state.agent_messages.clone();
        let initial_v4_dels = v4_state.delegations.clone();
        let initial_v4_pkgs = v4_state.context_packages.clone();

        Self {
            snapshot: RuntimeSnapshot {
                snapshot_rev: 1,
                non_chat_revision: 1,
                codex_env: ProviderEnvironmentView::default(),
                agy_env: ProviderEnvironmentView::default(),
                slots,
                favorites,
                budgets,
                registered_projects,
                app_settings,
                plan_task_links,
                artifacts_registry,
                translations,
                session_labels,
                translating_keys: HashSet::new(),
                hidden_translation_keys: HashSet::new(),
                translation_errors: HashMap::new(),
                events: vec![],
                governance: governance_snapshot,
                orchestration: orchestration_snapshot,
                detecting: false,
                quota_refreshing: false,
                codex_mediating_permission: false,
                codex_mediating_banner_text: String::new(),
                blocked_tool_requests: HashMap::new(),
                orch_busy_action: String::new(),
                approving_plan_uids: HashSet::new(),
                settings_busy_action: String::new(),
                add_project_browsing: false,
                default_workspace_browsing: false,
                retry_backoff_in_flight: false,
                auto_transition_in_flight: false,
                cached_fs: initial_cached_fs,
                v31: v31_ops::V31RuntimeState::from_store(store),
                streamlined: streamlined_wf::StreamlinedRuntimeState::default(),
                v4_capabilities: initial_v4_caps,
                v4_agent_messages: initial_v4_msgs,
                v4_delegations: initial_v4_dels,
                v4_context_packages: initial_v4_pkgs,
            },
            cached_snapshot_arc: None,
            governance,
            orchestration,
            next_msg_id,
            last_live_msg_ms: max_persisted_ms,
            next_seq_by_session,
            cancels: HashMap::new(),
            connect_epoch: HashMap::new(),
            connect_aborts: HashMap::new(),
            retry_backoff_cancel: None,
            codex_da2_active: false,
            task_dynamic_grants: HashMap::new(),
            pending_user_escalation_reasons: HashMap::new(),
            in_turn_da3_escalated_ops: HashSet::new(),
            auto_da2_postblock_attempts: HashMap::new(),
            delegation_pending_ops: HashSet::new(),
            dispatched_delegation_keys: HashSet::new(),
            v4: v4_state,
        }
    }

    fn dynamic_grants_for_task(&mut self, task_id: &str) -> Arc<Mutex<DynamicTurnGrants>> {
        if task_id.trim().is_empty() {
            return Arc::new(Mutex::new(DynamicTurnGrants::default()));
        }
        self.task_dynamic_grants
            .entry(task_id.trim().to_string())
            .or_insert_with(|| Arc::new(Mutex::new(DynamicTurnGrants::default())))
            .clone()
    }

    fn clear_auto_da2_postblock_attempts(&mut self, op_id: &str) {
        self.auto_da2_postblock_attempts.remove(op_id);
        self.auto_da2_postblock_attempts
            .remove(&format!("{}:zero_change", op_id));
    }

    fn record_blocked_tool_request(&mut self, op_id: &str, rec: BlockedToolRequestRecord) {
        if op_id.trim().is_empty() {
            return;
        }
        let list = self
            .snapshot
            .blocked_tool_requests
            .entry(op_id.trim().to_string())
            .or_default();
        if !list.iter().any(|existing| {
            existing.tool_label == rec.tool_label
                && existing.command_line == rec.command_line
                && existing.extracted_paths == rec.extracted_paths
                && existing.reason == rec.reason
        }) {
            list.push(rec);
            if list.len() > 16 {
                list.remove(0);
            }
        }
    }

    fn sync_v4_snapshot(&mut self) {
        self.snapshot.v4_capabilities = self.v4.capabilities.clone();
        self.snapshot.v4_agent_messages = self.v4.agent_messages.iter().take(120).cloned().collect();
        self.snapshot.v4_delegations = self.v4.delegations.iter().take(60).cloned().collect();
        self.snapshot.v4_context_packages = self.v4.context_packages.iter().take(60).cloned().collect();
        self.snapshot.non_chat_revision = self.snapshot.non_chat_revision.wrapping_add(1).max(1);
    }

    fn sync_governance_snapshot(&mut self) {
        self.snapshot.governance = self.governance.snapshot();
        self.snapshot.non_chat_revision = self.snapshot.non_chat_revision.wrapping_add(1).max(1);
    }

    fn sync_orchestration_snapshot(&mut self) {
        self.snapshot.orchestration = self.orchestration.snapshot();
        self.sync_v4_snapshot();
        self.snapshot.non_chat_revision = self.snapshot.non_chat_revision.wrapping_add(1).max(1);
    }

    fn upsert_artifact_in_memory(&mut self, rec: ArtifactRegistryRecord) {
        if let Some(existing) = self
            .snapshot
            .artifacts_registry
            .iter_mut()
            .find(|a| a.artifact_id == rec.artifact_id)
        {
            *existing = rec;
        } else {
            self.snapshot.artifacts_registry.insert(0, rec);
        }
    }

    fn supersede_candidate_artifacts_in_memory(&mut self, task_id: &str, now: &str) {
        for art in &mut self.snapshot.artifacts_registry {
            if art.task_id == task_id
                && matches!(
                    art.artifact_type.as_str(),
                    "implementation" | "verification" | "review"
                )
                && art.validity_status != "Superseded"
            {
                art.validity_status = "Superseded".to_string();
                art.updated_at = now.to_string();
            }
        }
    }

    fn any_slot_turn_active(&self) -> Option<SlotId> {
        SlotId::ALL.into_iter().find(|&sid| {
            matches!(
                self.snapshot.slot(sid).operation_state,
                SlotOperationState::Sending | SlotOperationState::Cancelling
            )
        })
    }

    fn slot_gate_states(&self) -> Vec<(SlotId, SlotOperationState, bool, AgentRole, String, i64)> {
        SlotId::ALL
            .iter()
            .map(|&sid| {
                let s = self.snapshot.slot(sid);
                let session = if !s.active_session_id.is_empty() {
                    s.active_session_id.clone()
                } else {
                    s.selected_session_id.clone()
                };
                (
                    sid,
                    s.operation_state,
                    s.connection_state == SlotConnectionState::Connected,
                    s.assigned_role,
                    session,
                    s.session_generation,
                )
            })
            .collect()
    }

    fn record_eval_decision(
        &mut self,
        slot_id: SlotId,
        role: AgentRole,
        action_kind: &str,
        workspace: &str,
        eval: &PermissionEvaluation,
    ) -> GovernanceDecisionRecord {
        let dec = GovernanceDecisionRecord {
            id: 0,
            slot_id: slot_id.id_str().to_string(),
            role: role.as_str().to_string(),
            action_kind: action_kind.to_string(),
            workspace_path: workspace.to_string(),
            outcome: eval.outcome,
            required_authority: eval.required_authority,
            autonomy_class: eval.autonomy_class,
            enforcement_boundary: eval.enforcement_boundary,
            rule_refs: eval.rule_refs.clone(),
            approval_id: eval.matched_approval_id.clone().unwrap_or_default(),
            explanation: eval.explanation.clone(),
            created_at: eval.evaluated_at.clone(),
        };
        self.governance.record_decision(dec.clone());
        self.sync_governance_snapshot();
        dec
    }

    fn push_event(&mut self, code: &str, category: &str, message: impl Into<String>, status: &str) {
        self.snapshot.events.insert(
            0,
            RuntimeEventLog {
                code: code.to_string(),
                category: category.to_string(),
                message: message.into(),
                status: status.to_string(),
            },
        );
        if self.snapshot.events.len() > 60 {
            self.snapshot.events.truncate(60);
        }
    }

    fn alloc_msg_id(&mut self) -> u64 {
        let id = self.next_msg_id;
        self.next_msg_id += 1;
        id
    }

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

    fn push_message(
        &mut self,
        slot_id: SlotId,
        message_uid: String,
        sender_kind: &str,
        author: &str,
        model_badge: String,
        meta: impl Into<String>,
        body: impl Into<String>,
        provenance: &str,
        status: &str,
        streaming: bool,
        seq_order: i64,
    ) -> (u64, i64) {
        let id = self.alloc_msg_id();
        let created_at_ms = self.alloc_live_msg_ms();
        let slot = self.snapshot.slot_mut(slot_id);
        slot.messages.push(LiveMessage {
            id,
            message_uid,
            native_turn_id: String::new(),
            native_item_id: String::new(),
            slot_id: slot_id.id_str().to_string(),
            sender_kind: sender_kind.to_string(),
            author: author.to_string(),
            model_badge,
            meta: meta.into(),
            body: body.into(),
            provenance: provenance.to_string(),
            status: status.to_string(),
            status_text: String::new(),
            streaming,
            seq_order,
            created_at_ms,
        });
        (id, created_at_ms)
    }

    fn alloc_session_seq(
        &mut self,
        slot_id: SlotId,
        provider: &str,
        session_id: &str,
        count: usize,
        db_fallback: Option<i64>,
    ) -> i64 {
        let key = (provider.to_string(), session_id.to_string());
        let slot_next = self
            .snapshot
            .slot(slot_id)
            .messages
            .iter()
            .map(|m| m.seq_order)
            .max()
            .map(|mx| mx.saturating_add(10))
            .unwrap_or(10);
        let entry = self
            .next_seq_by_session
            .entry(key)
            .or_insert_with(|| db_fallback.unwrap_or(slot_next).max(slot_next));
        if *entry < slot_next {
            *entry = slot_next;
        }
        let base = *entry;
        *entry = base.saturating_add(10 * (count.max(1) as i64));
        base
    }

    fn hydrate_slot_local_messages_from_records(
        &mut self,
        slot_id: SlotId,
        saved: Vec<PersistedMessageRecord>,
    ) {
        let (provider, session_id, model_badge) = {
            let s = self.snapshot.slot(slot_id);
            (
                s.provider.as_str().to_string(),
                s.selected_session_id.clone(),
                slot_model_badge(s),
            )
        };
        if session_id.trim().is_empty() {
            self.snapshot.slot_mut(slot_id).messages.clear();
            return;
        }
        let mut msgs = Vec::with_capacity(saved.len());
        let mut max_seq: i64 = 0;
        for rec in saved {
            let id = self.alloc_msg_id();
            let lm = live_message_from_persisted(id, slot_id, &model_badge, rec);
            if lm.seq_order > max_seq {
                max_seq = lm.seq_order;
            }
            msgs.push(lm);
        }
        if !msgs.is_empty() {
            let key = (provider, session_id);
            let entry = self.next_seq_by_session.entry(key).or_insert(10);
            if max_seq.saturating_add(10) > *entry {
                *entry = max_seq.saturating_add(10);
            }
        }
        let s = self.snapshot.slot_mut(slot_id);
        s.messages = msgs;
        s.history_loaded = !s.messages.is_empty();
    }

    /// Reconciles native historical messages into a slot's message list deterministically
    /// without duplicating identical items or collapsing repeated distinct user turns.
    /// Returns records suitable for durable SQLite caching.
    fn reconcile_slot_native_history(
        &mut self,
        slot_id: SlotId,
        native_items: Vec<HistoryMessage>,
        prepend: bool,
    ) -> Vec<PersistedMessageRecord> {
        let (provider_str, session_id, model_badge) = {
            let s = self.snapshot.slot(slot_id);
            let sid = if !s.active_session_id.is_empty() {
                s.active_session_id.clone()
            } else {
                s.selected_session_id.clone()
            };
            (s.provider.as_str().to_string(), sid, slot_model_badge(s))
        };
        if session_id.is_empty() || native_items.is_empty() {
            return vec![];
        }

        let existing = std::mem::take(&mut self.snapshot.slot_mut(slot_id).messages);
        let mut next_id = self.next_msg_id;
        let (merged, persisted) = reconcile_history_messages(
            slot_id,
            &provider_str,
            &session_id,
            &model_badge,
            existing,
            native_items,
            prepend,
            &mut next_id,
        );
        self.next_msg_id = next_id;
        let s = self.snapshot.slot_mut(slot_id);
        s.messages = merged;
        if let Some(max_seq) = s.messages.iter().map(|m| m.seq_order).max() {
            let entry = self
                .next_seq_by_session
                .entry((provider_str, session_id))
                .or_insert(10);
            if max_seq.saturating_add(10) > *entry {
                *entry = max_seq.saturating_add(10);
            }
        }
        if !s.messages.is_empty() {
            s.history_loaded = true;
        }
        persisted
    }

    fn check_duplicate_session_owner(
        &self,
        requesting_slot: SlotId,
        provider: ProviderKind,
        session_id: &str,
    ) -> Result<(), String> {
        if session_id.trim().is_empty() {
            return Ok(());
        }
        for other in &self.snapshot.slots {
            if other.slot_id == requesting_slot {
                continue;
            }
            if other.provider == provider
                && (other.selected_session_id == session_id
                    || other.active_session_id == session_id)
            {
                return Err(format!(
                    "Session {} is already assigned to {}. Disconnect/unbind that slot first to prevent unsafe shared ownership.",
                    short_id(session_id),
                    other.slot_id.badge_label()
                ));
            }
        }
        Ok(())
    }

    fn try_begin_turn(
        &mut self,
        slot_id: SlotId,
        prompt: &str,
        db_seq_seed: Option<i64>,
    ) -> Result<BeginTurnContext, String> {
        let trimmed = prompt.trim();
        if trimmed.is_empty() {
            return Err("Prompt cannot be empty.".into());
        }

        let (provider, session_id, generation, conn_state, op_state, model_badge) = {
            let s = self.snapshot.slot(slot_id);
            (
                s.provider,
                s.active_session_id.clone(),
                s.session_generation,
                s.connection_state,
                s.operation_state,
                slot_model_badge(s),
            )
        };

        if op_state == SlotOperationState::Unknown {
            return Err(format!(
                "{} has an unresolved unknown operation from a prior failure/restart; reconcile & acknowledge before dispatching.",
                slot_id.display_name()
            ));
        }
        if conn_state != SlotConnectionState::Connected || session_id.is_empty() {
            return Err(format!(
                "{} is not connected ({}). Connect it in Agents before sending.",
                slot_id.display_name(),
                conn_state.as_label()
            ));
        }
        if op_state.blocks_mutation() {
            return Err(format!(
                "{} already has an active turn in flight; wait for completion or cancel first.",
                slot_id.display_name()
            ));
        }

        let op_id = Uuid::new_v4().to_string();
        let (cancel_tx, cancel_rx) = oneshot::channel();
        self.cancels.insert(slot_id, cancel_tx);

        {
            let s = self.snapshot.slot_mut(slot_id);
            s.operation_state = SlotOperationState::Sending;
            s.last_operation_id = op_id.clone();
            s.error = None;
        }

        let base_seq =
            self.alloc_session_seq(slot_id, provider.as_str(), &session_id, 2, db_seq_seed);
        let user_seq = base_seq;
        let asst_seq = base_seq + 10;
        let user_uid = format!("u:{}:{}", op_id, user_seq);
        let asst_uid = format!("a:{}:{}", op_id, asst_seq);
        let user_meta = format!("To {} · {}", slot_id.display_name(), short_id(&session_id));

        let (_, user_ms) = self.push_message(
            slot_id,
            user_uid.clone(),
            "you",
            "You (Product Authority)",
            String::new(),
            user_meta.clone(),
            trimmed,
            "bridge_local",
            "completed",
            false,
            user_seq,
        );

        let (assistant_id, asst_ms) = self.push_message(
            slot_id,
            asst_uid.clone(),
            "agent",
            slot_id.display_name(),
            model_badge.clone(),
            format!("Session {} · Sending...", short_id(&session_id)),
            "",
            "bridge_local",
            "streaming",
            true,
            asst_seq,
        );
        if let Some(m) = self
            .snapshot
            .slot_mut(slot_id)
            .messages
            .iter_mut()
            .find(|m| m.id == assistant_id)
        {
            m.status_text = if provider == ProviderKind::Codex {
                "Dispatching to Codex...".into()
            } else {
                format!("Dispatching to {}...", slot_id.display_name())
            };
        }

        self.push_event(
            "TURN-SENT",
            slot_id.display_name(),
            format!(
                "Dispatched op {} on {}",
                short_id(&op_id),
                short_id(&session_id)
            ),
            "Running",
        );

        let user_record = PersistedMessageRecord {
            provider: provider.as_str().to_string(),
            native_session_id: session_id.clone(),
            slot_id: slot_id.id_str().to_string(),
            message_uid: user_uid,
            native_turn_id: String::new(),
            native_item_id: String::new(),
            operation_id: op_id.clone(),
            role: "you".to_string(),
            author: "You (Product Authority)".to_string(),
            meta: user_meta,
            content_md: trimmed.to_string(),
            seq_order: user_seq,
            status: "completed".to_string(),
            provenance: "bridge_local".to_string(),
            created_at: epoch_ms_to_rfc3339(user_ms),
        };

        Ok(BeginTurnContext {
            assistant_id,
            assistant_created_ms: asst_ms,
            assistant_uid: asst_uid,
            assistant_seq: asst_seq,
            op_id,
            session_id,
            generation,
            prompt_clean: trimmed.to_string(),
            cancel_rx,
            provider,
            user_record,
        })
    }
}

#[derive(Debug)]
struct BeginTurnContext {
    assistant_id: u64,
    assistant_created_ms: i64,
    assistant_uid: String,
    assistant_seq: i64,
    op_id: String,
    session_id: String,
    generation: i64,
    prompt_clean: String,
    cancel_rx: oneshot::Receiver<()>,
    provider: ProviderKind,
    user_record: PersistedMessageRecord,
}

#[derive(Debug, Clone)]
pub struct DispatchedOperationHandle {
    pub operation_id: String,
    #[allow(dead_code)]
    pub task_id: String,
    pub attempt_id: String,
    pub attempt_index: i32,
    pub slot_id: SlotId,
    pub kind: OperationKind,
    #[allow(dead_code)]
    pub ownership_id: Option<String>,
    pub budget_reservation_id: Option<String>,
    pub prompt_text: String,
}

pub type SnapshotCallback = Arc<dyn Fn(RuntimeSnapshot) + Send + Sync>;

#[cfg(test)]
pub type TestLiveTurnFn = Arc<
    dyn Fn(SlotId, &str, &str, mpsc::Sender<TurnEvent>) -> TurnOutcome + Send + Sync,
>;

#[cfg(test)]
pub type TestCodexDa2Fn = Arc<dyn Fn(&str) -> Result<String, String> + Send + Sync>;

#[cfg(test)]
pub type TestConditionProbeFn = Arc<dyn Fn(&str, &str) -> String + Send + Sync>;

/// Lightweight cloneable handle to runtime internals for unified live & deterministic
/// orchestration dispatch, running-state persistence, finalization, and `APM03`/`APM04` progression (`DEF-P5-01`).
#[derive(Clone)]
struct OrchestrationRuntimeCtx {
    tokio_handle: tokio::runtime::Handle,
    store: StateStore,
    inner: Arc<TrackedRuntimeMutex>,
    handles: HashMap<SlotId, Arc<AsyncMutex<Option<SlotHandle>>>>,
    quota_refresh_lock: Arc<AtomicBool>,
    on_update: SnapshotCallback,
    #[cfg(test)]
    test_live_turn_fn: Arc<Mutex<Option<TestLiveTurnFn>>>,
    #[cfg(test)]
    test_enforce_live_zero_change_gate: Arc<AtomicBool>,
    #[cfg(test)]
    test_codex_da2_fn: Arc<Mutex<Option<TestCodexDa2Fn>>>,
    #[cfg(test)]
    #[allow(dead_code)]
    test_condition_probe_fn: Arc<Mutex<Option<TestConditionProbeFn>>>,
}

/// Owns the Tokio runtime, SQLite persistence store, 5 independent lazy Agent Slot handles,
/// and the isolated on-demand AGY Sidecar Translator (`Stage 1 Layer 3`).
pub struct RuntimeManager {
    tokio_rt: tokio::runtime::Runtime,
    store: StateStore,
    inner: Arc<TrackedRuntimeMutex>,
    handles: HashMap<SlotId, Arc<AsyncMutex<Option<SlotHandle>>>>,
    quota_refresh_lock: Arc<AtomicBool>,
    translator: SidecarTranslator,
    on_update: SnapshotCallback,
    #[cfg(test)]
    test_live_turn_fn: Arc<Mutex<Option<TestLiveTurnFn>>>,
    #[cfg(test)]
    test_enforce_live_zero_change_gate: Arc<AtomicBool>,
    #[cfg(test)]
    test_codex_da2_fn: Arc<Mutex<Option<TestCodexDa2Fn>>>,
    #[cfg(test)]
    #[allow(dead_code)]
    test_condition_probe_fn: Arc<Mutex<Option<TestConditionProbeFn>>>,
}

impl RuntimeManager {
    pub fn new(store: StateStore, on_update: SnapshotCallback) -> Result<Self, String> {
        let tokio_rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|e| format!("Failed creating Tokio runtime: {}", e))?;

        let interrupted = store.mark_inflight_operations_unknown_on_startup()?;
        let uncertain_owners = store.reconcile_startup_ownerships()?;
        let recovered_orch_ops = store.reconcile_startup_orchestration()?;
        let mut inner = RuntimeInner::from_store(&store);
        // Auto-heal any existing tasks whose target_paths were poisoned by internal gate/tool labels
        // (e.g. "zero_change_gate", "session/request_permission", "changed_targets=[...").
        let mut healed_tasks: Vec<OrchestratedTask> = Vec::new();
        for task in &mut inner.orchestration.tasks {
            let cleaned =
                crate::orchestration::plan::sanitize_workspace_target_paths(&task.target_paths);
            if cleaned != task.target_paths && !cleaned.is_empty() {
                task.target_paths = cleaned;
                task.updated_at = Utc::now().to_rfc3339();
                healed_tasks.push(task.clone());
            }
        }
        if !healed_tasks.is_empty() {
            for t in &healed_tasks {
                let _ = store.upsert_orchestrated_task(t);
            }
            inner.sync_orchestration_snapshot();
            inner.push_event(
                "SCOPE-HEAL",
                "Orchestration",
                format!(
                    "Sanitized invalid target_paths tokens on {} existing task(s).",
                    healed_tasks.len()
                ),
                "Ready",
            );
        }
        if !interrupted.is_empty() {
            inner.push_event(
                "RECOVERY",
                "Persistence",
                format!(
                    "Reconciled {} slot(s) with interrupted in-flight operations to Unknown (no auto-replay): {}",
                    interrupted.len(),
                    interrupted.join(", ")
                ),
                "Attention",
            );
        }
        if !uncertain_owners.is_empty() {
            inner.push_event(
                "GOV-OWN-REC",
                "Governance",
                format!(
                    "Reconciled {} active workspace write ownership record(s) to UncertainReconciliationRequired on startup (no auto-replay).",
                    uncertain_owners.len()
                ),
                "Attention",
            );
        }
        if !recovered_orch_ops.is_empty() {
            inner.push_event(
                "ORCH-REC",
                "Orchestration",
                format!(
                    "Recovered {} interrupted orchestrated operation(s) to Unknown (ownership retained; zero blind replay): {}",
                    recovered_orch_ops.len(),
                    recovered_orch_ops.join(", ")
                ),
                "Attention",
            );
        }
        if inner.orchestration.control.manual_pause_active {
            inner.push_event(
                "ORCH-PAUSED",
                "Orchestration",
                "Durable manual pause preserved across restart (explicit Resume required).",
                "Paused",
            );
        }

        let initial_translator_timeout = inner.snapshot.app_settings.translator_idle_timeout_secs;
        let mut handles = HashMap::new();
        for slot in SlotId::ALL {
            handles.insert(slot, Arc::new(AsyncMutex::new(None)));
        }

        Ok(Self {
            tokio_rt,
            store,
            inner: Arc::new(TrackedRuntimeMutex::new(inner)),
            handles,
            quota_refresh_lock: Arc::new(AtomicBool::new(false)),
            translator: SidecarTranslator::with_idle_timeout_secs(initial_translator_timeout),
            on_update,
            #[cfg(test)]
            test_live_turn_fn: Arc::new(Mutex::new(None)),
            #[cfg(test)]
            test_enforce_live_zero_change_gate: Arc::new(AtomicBool::new(false)),
            #[cfg(test)]
            test_codex_da2_fn: Arc::new(Mutex::new(None)),
            #[cfg(test)]
            test_condition_probe_fn: Arc::new(Mutex::new(None)),
        })
    }

    #[cfg(test)]
    pub(crate) fn seed_task_for_test(&self, task: OrchestratedTask) {
        let mut g = self.inner.lock().unwrap();
        let tid = task.task_id.clone();
        if let Some(existing) = g.orchestration.tasks.iter_mut().find(|t| t.task_id == tid) {
            *existing = task;
        } else {
            g.orchestration.tasks.push(task);
        }
        g.orchestration.control.active_task_id = tid;
        g.orchestration.control.execution_mode = ExecutionMode::SelectedTaskExecution;
        g.sync_orchestration_snapshot();
    }

    #[cfg(test)]
    pub fn set_test_enforce_live_zero_change_gate(&self, enforce: bool) {
        self.test_enforce_live_zero_change_gate
            .store(enforce, std::sync::atomic::Ordering::SeqCst);
    }

    #[cfg(test)]
    pub fn set_test_translate_fn(&self, f: translator::TestTranslateFn) {
        self.translator.set_test_translate_fn(f);
    }

    #[cfg(test)]
    pub fn set_test_live_turn_fn(&self, f: TestLiveTurnFn) {
        *self.test_live_turn_fn.lock().unwrap() = Some(f);
    }

    #[cfg(test)]
    pub fn set_test_codex_da2_fn(&self, f: TestCodexDa2Fn) {
        *self.test_codex_da2_fn.lock().unwrap() = Some(f);
    }

    #[cfg(test)]
    pub fn set_test_condition_probe_fn(&self, f: TestConditionProbeFn) {
        *self.test_condition_probe_fn.lock().unwrap() = Some(f);
    }

    #[cfg(test)]
    pub fn select_independent_group_task_when_blocked_for_test(&self, tid: &str) -> Option<String> {
        self.inner
            .lock()
            .unwrap()
            .orchestration
            .select_independent_group_task_when_blocked(tid)
    }

    #[cfg(test)]
    pub fn dynamic_grants_for_task_for_test(&self, task_id: &str) -> Arc<Mutex<DynamicTurnGrants>> {
        self.inner.lock().unwrap().dynamic_grants_for_task(task_id)
    }

    #[cfg(test)]
    pub fn record_blocked_tool_request_for_test(
        &self,
        op_id: &str,
        rec: BlockedToolRequestRecord,
    ) {
        let mut g = self.inner.lock().unwrap();
        g.record_blocked_tool_request(op_id, rec);
    }

    #[cfg(test)]
    pub fn mediate_live_permission_with_codex_for_test(
        &self,
        slot_id: SlotId,
        task_id: &str,
        op_id: &str,
        candidate: &LivePermissionEscalationCandidate,
        dyn_grants: &Arc<Mutex<DynamicTurnGrants>>,
    ) -> LiveEscalationResolution {
        let ctx = self.orch_ctx();
        let dyn_arc = Arc::clone(dyn_grants);
        let cand = candidate.clone();
        let tid = task_id.to_string();
        let oid = op_id.to_string();
        self.tokio_rt.block_on(async move {
            ctx.mediate_live_permission_with_codex(slot_id, &tid, &oid, &cand, &dyn_arc)
                .await
        })
    }

    #[cfg(test)]
    pub fn set_slot_connected_for_test(&self, slot_id: SlotId, session_id: &str) {
        let mut g = self.inner.lock().unwrap();
        let s = g.snapshot.slot_mut(slot_id);
        s.connection_state = SlotConnectionState::Connected;
        s.active_session_id = session_id.to_string();
        s.selected_session_id = session_id.to_string();
    }

    fn orch_ctx(&self) -> OrchestrationRuntimeCtx {
        OrchestrationRuntimeCtx {
            tokio_handle: self.tokio_rt.handle().clone(),
            store: self.store.clone(),
            inner: Arc::clone(&self.inner),
            handles: self.handles.clone(),
            quota_refresh_lock: Arc::clone(&self.quota_refresh_lock),
            on_update: Arc::clone(&self.on_update),
            #[cfg(test)]
            test_live_turn_fn: Arc::clone(&self.test_live_turn_fn),
            #[cfg(test)]
            test_enforce_live_zero_change_gate: Arc::clone(&self.test_enforce_live_zero_change_gate),
            #[cfg(test)]
            test_codex_da2_fn: Arc::clone(&self.test_codex_da2_fn),
            #[cfg(test)]
            test_condition_probe_fn: Arc::clone(&self.test_condition_probe_fn),
        }
    }

    /// Returns a shared `Arc<RuntimeSnapshot>` in ~20 ns when unchanged since the last mutation,
    /// eliminating repeated megabyte-scale deep clones across UI callbacks, MobileSync, and coalescing queues.
    pub fn snapshot_arc(&self) -> Arc<RuntimeSnapshot> {
        self.inner.snapshot_arc()
    }

    pub fn snapshot(&self) -> RuntimeSnapshot {
        (*self.inner.snapshot_arc()).clone()
    }

    /// Reads the bound/active session key for `slot_id` under a brief read-only lock with zero snapshot clone.
    pub fn slot_bound_session_key_fast(&self, slot_id: SlotId) -> String {
        let g = self.inner.lock().unwrap();
        let view = g.snapshot.slot(slot_id);
        if !view.active_session_id.is_empty() {
            view.active_session_id.clone()
        } else {
            view.selected_session_id.clone()
        }
    }

    pub fn tokio_handle(&self) -> tokio::runtime::Handle {
        self.tokio_rt.handle().clone()
    }

    /// Recomputes workspace filesystem status (`project_statuses`, `.git`, `.gitignore`, `.bridge/plans` count,
    /// and `ready_target_task_ids`) **outside** `self.inner.lock()` (`Stage 4B AUD-06`).
    pub fn refresh_cached_workspace_fs_info(&self) {
        refresh_cached_workspace_fs_shared(&self.inner);
    }

    /// Lightweight non-blocking UI layout preference persistence (`Stage 4B AUD-07`):
    /// Updates `last_active_page` or `inspector_collapsed` in memory immediately without firing
    /// a redundant second `self.emit()` and writes to SQLite on a background worker thread!
    pub fn save_ui_layout_pref_async(&self, key: &str, value: &str) {
        let clean_key = key.trim().to_string();
        let clean_val = value.trim().to_string();
        {
            let mut g = self.inner.lock().unwrap();
            match clean_key.as_str() {
                "last_active_page" => {
                    if let Ok(idx) = clean_val.parse::<i32>() {
                        g.snapshot.app_settings.last_active_page = idx.clamp(0, 4);
                    }
                }
                "inspector_collapsed" => {
                    g.snapshot.app_settings.inspector_collapsed =
                        clean_val.eq_ignore_ascii_case("true") || clean_val == "1";
                }
                _ => {}
            }
        }
        let store = self.store.clone();
        self.tokio_rt.spawn(async move {
            let _ = tokio::task::spawn_blocking(move || {
                let _ = store.set_app_setting(&clean_key, &clean_val);
            })
            .await;
        });
    }

    #[allow(dead_code)]
    pub fn store(&self) -> &StateStore {
        &self.store
    }

    pub fn register_project(
        &self,
        raw_name: &str,
        raw_workspace_path: &str,
        select_immediately: bool,
    ) -> Result<RegisteredProjectRecord, String> {
        let added = self
            .store
            .register_project(raw_name, raw_workspace_path, select_immediately)?;
        let updated = self.store.load_registered_projects()?;
        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot.registered_projects = updated;
            g.push_event(
                "PROJECT-ADD",
                "Workspace",
                format!("Registered project '{}' at '{}'", added.name, added.workspace_path),
                "Done",
            );
        }
        self.refresh_cached_workspace_fs_info();
        self.emit();
        Ok(added)
    }

    pub fn select_registered_project(&self, project_id: &str) -> Result<RegisteredProjectRecord, String> {
        let prev_workspace = {
            let g = self.inner.lock().unwrap();
            let vi = g
                .snapshot
                .app_settings
                .language
                .trim()
                .eq_ignore_ascii_case("vi");
            // Fix 5 (`X.5 §21 PSI03`) + Stage 4A (`AUD-10`): Reject project switch while any turn, DA2 arbitration, or orchestration busy action is running!
            let has_running = g.snapshot.has_any_orchestration_busy()
                || !g.snapshot.settings_busy_action.is_empty()
                || matches!(
                    g.orchestration.control.control_state,
                    OrchestrationControlState::PauseRequested
                        | OrchestrationControlState::CancelRequested
                );
            if has_running {
                return Err(if vi {
                    "Không thể chuyển dự án khi đang có lượt AI, thẩm định Codex (DA2) hoặc bước quy trình đang chạy (PSI03). Vui lòng chờ hoàn tất hoặc nhấn Tạm dừng / Hủy trước.".into()
                } else {
                    "Cannot switch projects while an AI turn, Codex (DA2) arbitration, or orchestrated step is actively running (PSI03). Wait for completion or Pause/Cancel first.".into()
                });
            }
            g.snapshot
                .registered_projects
                .iter()
                .find(|p| p.is_selected)
                .or_else(|| g.snapshot.registered_projects.first())
                .map(|p| p.workspace_path.clone())
                .unwrap_or_default()
        };

        let selected = self.store.select_registered_project(project_id)?;
        let updated = self.store.load_registered_projects()?;

        let prev_norm = crate::governance::normalize_workspace_path_canonical(&prev_workspace);
        let next_norm =
            crate::governance::normalize_workspace_path_canonical(&selected.workspace_path);
        let workspace_changed = !prev_norm.is_empty() && !next_norm.is_empty() && prev_norm != next_norm;

        let (slots_to_shutdown, persisted_slots, updated_ctrl) = {
            let mut g = self.inner.lock().unwrap();
            g.snapshot.registered_projects = updated;
            // Enforce X.7 §16 & X.5 §21 (UIL-AD06, UIF-R012, PSI02..10):
            // Never mutate `workspace_path` of existing tasks/operations; when switching to a different
            // canonical workspace directory while Idle, cleanly disconnect live native CLI handles that
            // were spawned in the previous project's `cwd` (preserving `selected_session_id`, `favorites`,
            // `budgets`, and project records) and scope `control.active_task_id` to the newly selected project!
            let mut disconnected_slots = Vec::new();
            let mut slot_recs = Vec::new();
            let mut ctrl_changed = false;

            if workspace_changed {
                for sid in SlotId::ALL {
                    let should_disc = matches!(
                        g.snapshot.slot(sid).connection_state,
                        SlotConnectionState::Connected
                            | SlotConnectionState::Connecting
                            | SlotConnectionState::Reconnecting
                    );
                    if should_disc {
                        let next_epoch = g.connect_epoch.get(&sid).copied().unwrap_or(0) + 1;
                        g.connect_epoch.insert(sid, next_epoch);
                        if let Some(ab) = g.connect_aborts.remove(&sid) {
                            ab.abort();
                        }
                        if let Some(cancel) = g.cancels.remove(&sid) {
                            let _ = cancel.send(());
                        }
                        let s = g.snapshot.slot_mut(sid);
                        s.active_session_id.clear();
                        s.connected_at_unix = 0;
                        s.history_loading = false;
                        s.history_has_more = false;
                        s.history_next_cursor = None;
                        if s.operation_state != SlotOperationState::Unknown {
                            s.connection_state = SlotConnectionState::Disconnected;
                            s.error = None;
                        }
                        slot_recs.push(s.to_persisted(&selected.workspace_path));
                        disconnected_slots.push(sid);
                    }
                }

                // Mark Flexible for mandatory context clear if it carried dirty assignment context from Project A
                let flex_dirty = g.orchestration.control.flexible_context_state
                    == FlexibleSlotContextState::DirtyAssigned
                    || (!g.orchestration.control.flexible_last_task_id.is_empty()
                        && g.orchestration.control.flexible_context_state
                            != FlexibleSlotContextState::Clean)
                    || (!g.snapshot.slot(SlotId::Flexible).current_assignment.is_empty()
                        && !g
                            .snapshot
                            .slot(SlotId::Flexible)
                            .current_assignment
                            .starts_with("Idle"));
                if flex_dirty {
                    g.orchestration.control.flexible_context_state =
                        FlexibleSlotContextState::PendingClearAfterCompletion;
                    ctrl_changed = true;
                }

                if !disconnected_slots.is_empty() {
                    g.push_event(
                        "PROJ-ISOLATE",
                        "Workspace",
                        format!(
                            "Switched workspace to '{}' — disconnected {} live slot process(es) from prior workspace cwd (bindings & budgets preserved).",
                            selected.name,
                            disconnected_slots.len()
                        ),
                        "Isolated",
                    );
                }
            }

            // Scope `control.active_task_id` to the newly selected project so Project A's active task
            // is never accidentally dispatched while viewing Project B (`PSI02`, `PSI10`).
            let active_belongs_to_selected = !g.orchestration.control.active_task_id.is_empty()
                && g.orchestration
                    .task(&g.orchestration.control.active_task_id)
                    .is_some_and(|t| {
                        t.project_id.eq_ignore_ascii_case(&selected.name)
                            || crate::governance::normalize_workspace_path_canonical(
                                &t.workspace_path,
                            ) == next_norm
                    });
            if !active_belongs_to_selected {
                let next_proj_task_id = g
                    .orchestration
                    .tasks
                    .iter()
                    .find(|t| {
                        (t.project_id.eq_ignore_ascii_case(&selected.name)
                            || crate::governance::normalize_workspace_path_canonical(
                                &t.workspace_path,
                            ) == next_norm)
                            && !matches!(
                                t.state,
                                TaskState::Completed | TaskState::Cancelled | TaskState::Failed
                            )
                    })
                    .or_else(|| {
                        g.orchestration.tasks.iter().find(|t| {
                            t.project_id.eq_ignore_ascii_case(&selected.name)
                                || crate::governance::normalize_workspace_path_canonical(
                                    &t.workspace_path,
                                ) == next_norm
                        })
                    })
                    .map(|t| t.task_id.clone())
                    .unwrap_or_default();
                if g.orchestration.control.active_task_id != next_proj_task_id {
                    g.orchestration.control.active_task_id = next_proj_task_id;
                    g.orchestration.last_handover_eval = None;
                    ctrl_changed = true;
                }
            }

            let ctrl_opt = if ctrl_changed {
                if !g.orchestration.control.manual_pause_active
                    && g.orchestration.control.control_state == OrchestrationControlState::Cancelled
                {
                    g.orchestration.control.control_state = OrchestrationControlState::Idle;
                }
                g.orchestration.control.updated_at = Utc::now().to_rfc3339();
                g.sync_orchestration_snapshot();
                Some(g.orchestration.control.clone())
            } else {
                None
            };

            (disconnected_slots, slot_recs, ctrl_opt)
        };

        for rec in &persisted_slots {
            let _ = self.store.upsert_slot(rec);
        }
        if let Some(ref ctrl) = updated_ctrl {
            let _ = self.store.save_orchestration_control(ctrl);
        }
        for sid in slots_to_shutdown {
            if let Some(h_arc) = self.handles.get(&sid) {
                let handle_slot = Arc::clone(h_arc);
                self.tokio_rt.spawn(async move {
                    if let Some(h) = handle_slot.lock().await.take() {
                        h.shutdown().await;
                    }
                });
            }
        }

        self.refresh_cached_workspace_fs_info();
        self.emit();
        Ok(selected)
    }

    pub fn remove_registered_project(&self, project_id: &str) -> Result<(), String> {
        self.store.remove_registered_project(project_id)?;
        let updated = self.store.load_registered_projects()?;
        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot.registered_projects = updated;
            g.push_event(
                "PROJECT-REMOVE",
                "Workspace",
                format!("Unregistered project '{}'", project_id),
                "Done",
            );
        }
        self.refresh_cached_workspace_fs_info();
        self.emit();
        Ok(())
    }

    pub fn update_app_setting(&self, key: &str, value: &str) -> Result<AppSettingsRecord, String> {
        let clean_key = key.trim();
        if is_locked_invariant_setting_key(clean_key) {
            let vi = self
                .inner
                .lock()
                .unwrap()
                .snapshot
                .app_settings
                .language
                .trim()
                .eq_ignore_ascii_case("vi");
            return Err(if vi {
                format!(
                    "Hằng số an toàn bắt buộc '{}' đã bị khóa bởi kiến trúc Quản trị Bridge V2 và không thể thay đổi.",
                    clean_key
                )
            } else {
                format!(
                    "Mandatory safety invariant '{}' is locked by Bridge V2 Governance and cannot be modified.",
                    clean_key
                )
            });
        }
        self.store.set_app_setting(clean_key, value)?;
        let updated = self.store.load_app_settings()?;
        self.translator
            .set_idle_timeout_secs(updated.translator_idle_timeout_secs);
        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot.app_settings = updated.clone();
        }
        if matches!(
            clean_key,
            "bridge_docs_folder"
                | "bridge_docs_enabled"
                | "bridge_docs_auto_gitignore"
                | "default_workspace_path"
        ) {
            self.refresh_cached_workspace_fs_info();
        }
        self.emit();
        #[cfg(not(test))]
        if clean_key == "coordinator_agent" {
            let (coord_slot, active_ws) = {
                let g = self.inner.lock().unwrap();
                let ws = g
                    .snapshot
                    .registered_projects
                    .iter()
                    .find(|p| p.is_selected)
                    .map(|p| p.workspace_path.clone())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| g.snapshot.app_settings.default_workspace_path.clone());
                (g.snapshot.active_coordinator_slot(), ws)
            };
            self.ensure_slot_connected_or_created(coord_slot, active_ws);
        }
        Ok(updated)
    }

    pub fn save_app_settings(&self, rec: &AppSettingsRecord) -> Result<AppSettingsRecord, String> {
        self.store.save_app_settings(rec)?;
        let updated = self.store.load_app_settings()?;
        self.translator
            .set_idle_timeout_secs(updated.translator_idle_timeout_secs);
        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot.app_settings = updated.clone();
        }
        self.refresh_cached_workspace_fs_info();
        self.emit();
        Ok(updated)
    }

    /// Configures fixed Web PWA login (`PC ID + Password`) using PBKDF2-HMAC-SHA256.
    /// Never persists plaintext password; enables `mobile_sync_enabled` if currently off.
    pub fn configure_mobile_web_password(
        &self,
        raw_pc_id: &str,
        password: &str,
    ) -> Result<String, String> {
        let derived = crate::mobile_sync::tunnel::derive_web_password_keys(raw_pc_id, password)?;
        let mut next = self.store.load_app_settings()?;
        next.mobile_web_pc_id = derived.pc_id.clone();
        next.mobile_web_pass_topic = derived.pass_topic;
        next.mobile_web_pass_btun_key = derived.pass_btun_key;
        next.mobile_web_pass_proof_sha256 = derived.pass_proof_sha256;
        next.mobile_sync_enabled = true;
        self.store.save_app_settings(&next)?;
        let updated = self.store.load_app_settings()?;
        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot.app_settings = updated;
        }
        self.emit();
        Ok(derived.pc_id)
    }

    /// Disables fixed Web PWA password login while keeping `mobile_web_pc_id` intact.
    pub fn clear_mobile_web_password(&self) -> Result<(), String> {
        let mut next = self.store.load_app_settings()?;
        next.mobile_web_pass_topic.clear();
        next.mobile_web_pass_btun_key.clear();
        next.mobile_web_pass_proof_sha256.clear();
        self.store.save_app_settings(&next)?;
        let updated = self.store.load_app_settings()?;
        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot.app_settings = updated;
        }
        self.emit();
        Ok(())
    }

    pub fn reset_app_settings_to_default(&self) -> Result<AppSettingsRecord, String> {
        let updated = self.store.reset_app_settings_to_default()?;
        let default_budgets = self.store.reset_shared_budget_limits_to_default()?;
        self.translator
            .set_idle_timeout_secs(updated.translator_idle_timeout_secs);
        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot.app_settings = updated.clone();
            g.snapshot.budgets = default_budgets;
            g.push_event(
                "CFG-RESET",
                "Settings",
                "Restored default operational settings (3600B handover, 2-failure reassessment, 5/5/3/3/2 budget caps, 180s translator, 6s toast, 2000 journal rows).",
                "Done",
            );
        }
        self.refresh_cached_workspace_fs_info();
        self.emit();
        Ok(updated)
    }

    /// Updates one of the 5 shared execution budget `max_limit` caps (`1..=50`, never `0` or unlimited; `Stage 3.10 §3.2`).
    pub fn update_shared_budget_limit(
        &self,
        budget_key: &str,
        raw_limit: i32,
    ) -> Result<PersistedBudgetRecord, String> {
        let clean_key = budget_key.trim();
        if default_shared_budget_limit(clean_key).is_none() {
            return Err(format!("Unknown shared budget key '{}'.", clean_key));
        }
        let clamped = clamp_shared_budget_limit(raw_limit);
        self.store.update_budget_limit(clean_key, clamped)?;
        let reloaded = self.store.load_budgets()?;
        let updated_rec = reloaded
            .iter()
            .find(|b| b.key == clean_key)
            .cloned()
            .ok_or_else(|| format!("Budget '{}' missing after update.", clean_key))?;
        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot.budgets = reloaded;
            g.push_event(
                "CFG-BUDGET-LIMIT",
                "Governance",
                format!(
                    "Updated shared budget '{}' max_limit -> {} (used: {})",
                    clean_key, updated_rec.limit, updated_rec.used
                ),
                "Done",
            );
        }
        self.emit();
        Ok(updated_rec)
    }

    /// Resets `used = 0` across all 5 shared execution budgets when `Idle` with zero active operations or `Reserved` reservations (`Stage 3.10 §3.2`).
    pub fn reset_shared_budgets_used(&self) -> Result<(), String> {
        {
            let g = self.inner.lock().unwrap();
            let vi = g
                .snapshot
                .app_settings
                .language
                .trim()
                .eq_ignore_ascii_case("vi");
            let has_reserved = g
                .orchestration
                .budget_reservations
                .iter()
                .any(|r| r.state == BudgetReservationState::Reserved);
            if g.snapshot.active_operations() > 0
                || g.orchestration.control.active_execution_op_id.is_some()
                || g.orchestration
                    .operations
                    .iter()
                    .any(|o| o.state.is_in_flight())
                || has_reserved
            {
                return Err(if vi {
                    "Chỉ có thể đặt lại bộ đếm ngân sách đã dùng khi hệ thống đang Sẵn sàng (Idle) và không có bước đang chạy."
                        .to_string()
                } else {
                    "Shared budget used counters can only be reset when Idle with zero active operations or reservations."
                        .to_string()
                });
            }
        }
        let reloaded = self.store.reset_shared_budgets_used_counters()?;
        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot.budgets = reloaded;
            g.push_event(
                "CFG-BUDGET-RESET",
                "Governance",
                "Reset consumed shared execution budget counters (used -> 0).",
                "Done",
            );
        }
        self.emit();
        Ok(())
    }

    /// Restores the 5 shared execution budget `max_limit` caps to `5 / 5 / 3 / 3 / 2` while preserving `used` (`Stage 3.10 §3.3`).
    pub fn reset_shared_budget_limits(&self) -> Result<Vec<PersistedBudgetRecord>, String> {
        let reloaded = self.store.reset_shared_budget_limits_to_default()?;
        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot.budgets = reloaded.clone();
            g.push_event(
                "CFG-BUDGET-LIMIT",
                "Governance",
                "Restored shared budget max_limit caps to default 5 / 5 / 3 / 3 / 2.",
                "Done",
            );
        }
        self.emit();
        Ok(reloaded)
    }

    pub fn spawn_folder_browser<F>(&self, initial_dir: String, on_picked: F)
    where
        F: FnOnce(Option<String>) + Send + 'static,
    {
        self.spawn_folder_browser_with_guard(initial_dir, false, on_picked);
    }

    pub fn spawn_default_workspace_browser<F>(&self, initial_dir: String, on_picked: F)
    where
        F: FnOnce(Option<String>) + Send + 'static,
    {
        self.spawn_folder_browser_with_guard(initial_dir, true, on_picked);
    }

    fn spawn_folder_browser_with_guard<F>(
        &self,
        initial_dir: String,
        is_default_workspace: bool,
        on_picked: F,
    ) where
        F: FnOnce(Option<String>) + Send + 'static,
    {
        {
            let mut g = self.inner.lock().unwrap();
            if is_default_workspace {
                if g.snapshot.default_workspace_browsing {
                    return;
                }
                g.snapshot.default_workspace_browsing = true;
            } else {
                if g.snapshot.add_project_browsing {
                    return;
                }
                g.snapshot.add_project_browsing = true;
            }
        }
        self.emit();

        let inner = Arc::clone(&self.inner);
        let on_update = Arc::clone(&self.on_update);
        self.tokio_rt.spawn(async move {
            let _guard = ResetOnDrop::new({
                let inner_g = Arc::clone(&inner);
                let upd_g = Arc::clone(&on_update);
                move || {
                    let snap = {
                        let mut g = inner_g.lock().unwrap();
                        if is_default_workspace {
                            g.snapshot.default_workspace_browsing = false;
                        } else {
                            g.snapshot.add_project_browsing = false;
                        }
                        g.snapshot.clone()
                    };
                    (upd_g)(snap);
                }
            });
            let picked = tokio::task::spawn_blocking(move || {
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                    let init_clean = initial_dir.trim().replace('\'', "''");
                    let ps_script = format!(
                        "[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; \
                         Add-Type -AssemblyName System.Windows.Forms; \
                         $dlg = New-Object System.Windows.Forms.FolderBrowserDialog; \
                         $dlg.Description = 'Select Project Workspace Folder for Bridge V2'; \
                         $dlg.ShowNewFolderButton = $false; \
                         if ('{init_clean}' -ne '' -and (Test-Path -LiteralPath '{init_clean}')) {{ $dlg.SelectedPath = '{init_clean}'; }}; \
                         if ($dlg.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {{ [Console]::Out.Write($dlg.SelectedPath) }}"
                    );
                    let out = std::process::Command::new("powershell.exe")
                        .args(["-NoProfile", "-Sta", "-WindowStyle", "Hidden", "-Command", &ps_script])
                        .creation_flags(CREATE_NO_WINDOW)
                        .output()
                        .ok()?;
                    if !out.status.success() {
                        return None;
                    }
                    let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
                    if path.is_empty() {
                        None
                    } else {
                        Some(path)
                    }
                }
                #[cfg(not(windows))]
                {
                    let _ = initial_dir;
                    None
                }
            })
            .await
            .ok()
            .flatten();
            drop(_guard);
            on_picked(picked);
        });
    }

    fn emit(&self) {
        let snap = {
            let mut g = self.inner.lock().unwrap();
            g.sync_v4_snapshot();
            g.snapshot.clone()
        };
        (self.on_update)(snap);
    }

    #[allow(dead_code)]
    fn persist_slot(&self, slot_id: SlotId, workspace: &str) {
        let rec = {
            let g = self.inner.lock().unwrap();
            g.snapshot.slot(slot_id).to_persisted(workspace)
        };
        let _ = self.store.upsert_slot(&rec);
    }

    /// Runs non-destructive availability detection, capability probing, and paginated session enumeration.
    pub fn detect_runtimes(&self, workspace: String) {
        let cwd = resolve_safe_cwd(&workspace);
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.snapshot.detecting {
                return;
            }
            inner.snapshot.detecting = true;
            inner.snapshot.codex_env.refreshing_sessions = true;
            inner.snapshot.agy_env.refreshing_sessions = true;
            inner.push_event(
                "DETECT",
                "Runtime",
                "Detecting Codex & AGY environments, models, quota, and sessions (read-only)",
                "Checking",
            );
        }
        self.emit();

        let inner = Arc::clone(&self.inner);
        let store = self.store.clone();
        let on_update = Arc::clone(&self.on_update);

        self.tokio_rt.spawn(async move {
            let mut detect_guard = Some(ResetOnDrop::new({
                let inner_g = Arc::clone(&inner);
                let upd_g = Arc::clone(&on_update);
                move || {
                    let snap = {
                        let mut g = inner_g.lock().unwrap();
                        g.snapshot.detecting = false;
                        g.snapshot.codex_env.refreshing_sessions = false;
                        g.snapshot.agy_env.refreshing_sessions = false;
                        g.snapshot.clone()
                    };
                    (upd_g)(snap);
                }
            }));
            // Fast Phase A: immediate binary detection (< 0.5s)
            let (codex_fast, agy_fast) =
                tokio::join!(detect_codex_runtime(), detect_agy_runtime());
            {
                let mut g = inner.lock().unwrap();
                let c_ok = codex_fast.available;
                let a_ok = agy_fast.available;
                g.snapshot.codex_env.availability = Some(codex_fast);
                g.snapshot.agy_env.availability = Some(agy_fast);
                for slot in &mut g.snapshot.slots {
                    if slot.connection_state == SlotConnectionState::Disconnected
                        || slot.connection_state == SlotConnectionState::RuntimeUnavailable
                    {
                        let ok = match slot.provider {
                            ProviderKind::Codex => c_ok,
                            ProviderKind::Agy => a_ok,
                        };
                        slot.connection_state = if ok {
                            SlotConnectionState::Disconnected
                        } else {
                            SlotConnectionState::RuntimeUnavailable
                        };
                    }
                }
                let snap = g.snapshot.clone();
                drop(g);
                (on_update)(snap);
            }

            // Phase B: parallel full environment probes (auth, models, quota, all sessions)
            let (codex_probe, agy_probe) = tokio::join!(
                probe_codex_environment(&cwd),
                probe_agy_environment(&cwd)
            );

            let (snap, updated_slots) = {
                let mut g = inner.lock().unwrap();
                g.snapshot.detecting = false;
                g.snapshot.codex_env.refreshing_sessions = false;
                g.snapshot.agy_env.refreshing_sessions = false;

                let c_ok = codex_probe.availability.available;
                let a_ok = agy_probe.availability.available;
                let c_count = codex_probe.threads.len();
                let a_count = agy_probe.sessions.len();
                let stats = codex_probe.enum_stats;
                let c_enum_summary = format!(
                    "{} unique threads ({} active + {} archived; deduplicated from {} raw rollouts)",
                    c_count,
                    stats.unique_nonarch,
                    stats.unique_arch,
                    stats.raw_nonarch + stats.raw_arch
                );

                g.snapshot.codex_env.sessions_error = codex_probe.availability.error.clone();
                g.snapshot.codex_env.availability = Some(codex_probe.availability);
                g.snapshot.codex_env.discovered_sessions = codex_probe.threads;
                g.snapshot.codex_env.enum_summary = c_enum_summary.clone();
                if codex_probe.quota.is_some() {
                    g.snapshot.codex_env.quota_snapshot = codex_probe.quota;
                }

                // Preserve any AGY models already discovered from an open ACP session if probe returned none
                let prev_agy_models = g
                    .snapshot
                    .agy_env
                    .availability
                    .as_ref()
                    .map(|a| a.available_models.clone())
                    .unwrap_or_default();
                let mut agy_avail = agy_probe.availability;
                if agy_avail.available_models.is_empty() && !prev_agy_models.is_empty() {
                    agy_avail.available_models = prev_agy_models;
                }
                g.snapshot.agy_env.sessions_error = agy_avail.error.clone();
                g.snapshot.agy_env.availability = Some(agy_avail);
                g.snapshot.agy_env.discovered_sessions = agy_probe.sessions;
                g.snapshot.agy_env.enum_summary = format!("{} AGY sessions", a_count);
                if agy_probe.quota.is_some() {
                    g.snapshot.agy_env.quota_snapshot = agy_probe.quota;
                }

                // V4.0: Update real HostCapabilityCatalog from live probes (never fakes unavailable models!)
                let codex_model_ids: Vec<String> = g
                    .snapshot
                    .codex_env
                    .availability
                    .as_ref()
                    .map(|a| a.available_models.iter().map(|m| m.id.clone()).collect())
                    .unwrap_or_default();
                let codex_ver = g
                    .snapshot
                    .codex_env
                    .availability
                    .as_ref()
                    .and_then(|a| a.version.clone())
                    .unwrap_or_default();
                let agy_model_ids: Vec<String> = g
                    .snapshot
                    .agy_env
                    .availability
                    .as_ref()
                    .map(|a| a.available_models.iter().map(|m| m.id.clone()).collect())
                    .unwrap_or_default();
                let agy_ver = g
                    .snapshot
                    .agy_env
                    .availability
                    .as_ref()
                    .and_then(|a| a.version.clone())
                    .unwrap_or_default();
                g.v4.update_capabilities_from_probes(
                    c_ok,
                    &codex_ver,
                    &codex_model_ids,
                    a_ok,
                    &agy_ver,
                    &agy_model_ids,
                );
                g.snapshot.v4_capabilities = g.v4.capabilities.clone();
                // Upgrade empty Codex slot model to verified `gpt-6.2-sol` / `low` ONLY when live probe confirms it.
                if g.v4.capabilities.codex_sol_available {
                    let codex_slot = g.snapshot.slot_mut(SlotId::Codex);
                    if codex_slot.requested_model.trim().is_empty() {
                        codex_slot.requested_model =
                            crate::orchestration::v4_department::SOL_MODEL_ID.to_string();
                        if codex_slot.requested_effort.trim().is_empty() {
                            codex_slot.requested_effort =
                                crate::orchestration::v4_department::SOL_DEFAULT_EFFORT.to_string();
                        }
                    }
                }

                let mut updated_slots = Vec::new();
                let codex_list = g.snapshot.codex_env.discovered_sessions.clone();
                let agy_list = g.snapshot.agy_env.discovered_sessions.clone();
                let labels_map = g.snapshot.session_labels.clone();
                for slot in &mut g.snapshot.slots {
                    if slot.connection_state == SlotConnectionState::Disconnected
                        || slot.connection_state == SlotConnectionState::RuntimeUnavailable
                    {
                        let ok = match slot.provider {
                            ProviderKind::Codex => c_ok,
                            ProviderKind::Agy => a_ok,
                        };
                        slot.connection_state = if ok {
                            SlotConnectionState::Disconnected
                        } else {
                            SlotConnectionState::RuntimeUnavailable
                        };
                    }
                    // Sync native title if slot currently holds a placeholder or initial `[Slot · Model]` label
                    if !slot.selected_session_id.is_empty() {
                        let lbl = labels_map.get(&(
                            slot.provider.as_str().to_string(),
                            slot.selected_session_id.clone(),
                        ));
                        if should_upgrade_slot_session_title(&slot.selected_session_title, lbl) {
                            let list = match slot.provider {
                                ProviderKind::Codex => &codex_list,
                                ProviderKind::Agy => &agy_list,
                            };
                            let found_native = list
                                .iter()
                                .find(|s| s.id == slot.selected_session_id)
                                .and_then(|s| s.name.as_deref());
                            let formatted = format_session_title_with_label(
                                found_native,
                                &slot.selected_session_id,
                                lbl,
                            );
                            if !is_placeholder_session_title(&formatted)
                                && formatted != slot.selected_session_title
                            {
                                slot.selected_session_title = formatted;
                                updated_slots.push(slot.to_persisted(&cwd));
                            }
                        }
                    }
                }

                g.push_event(
                    "DETECT-DONE",
                    "Runtime",
                    format!(
                        "Codex avail={} ({}), AGY avail={} ({} sessions)",
                        c_ok, c_enum_summary, a_ok, a_count
                    ),
                    "Done",
                );
                (g.snapshot.clone(), updated_slots)
            };
            for rec in updated_slots {
                let _ = store.upsert_slot(&rec);
            }
            if let Some(mut dg) = detect_guard.take() {
                let _ = dg.0.take();
            }
            (on_update)(snap);
        });
    }

    /// Refreshes both `Codex Pro` and `Google AI Ultra / AGY` `5-hour` + `Weekly` quota snapshots
    /// concurrently in the background (`Stage 3.2 §3.2`, guarded against concurrent duplicate polls,
    /// zero AI tokens consumed).
    pub fn refresh_all_quotas(&self, workspace: String) {
        #[cfg(test)]
        {
            let _ = workspace;
            return;
        }
        #[cfg(not(test))]
        {
            if self
                .quota_refresh_lock
                .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                .is_err()
            {
                return;
            }
            let cwd = resolve_safe_cwd(&workspace);
            {
                let mut g = self.inner.lock().unwrap();
                g.snapshot.quota_refreshing = true;
            }
            self.emit();

            let inner = Arc::clone(&self.inner);
            let on_update = Arc::clone(&self.on_update);
            let lock_flag = Arc::clone(&self.quota_refresh_lock);

            self.tokio_rt.spawn(async move {
                let mut quota_guard = Some(ResetOnDrop::new({
                    let inner_g = Arc::clone(&inner);
                    let upd_g = Arc::clone(&on_update);
                    let lf_g = Arc::clone(&lock_flag);
                    move || {
                        lf_g.store(false, Ordering::SeqCst);
                        let snap = {
                            let mut g = inner_g.lock().unwrap();
                            g.snapshot.quota_refreshing = false;
                            g.snapshot.clone()
                        };
                        (upd_g)(snap);
                    }
                }));
                let (codex_q, agy_q) =
                    tokio::join!(probe_codex_quota_only(&cwd), read_agy_usage_quota());
                lock_flag.store(false, Ordering::SeqCst);
                let snap = {
                    let mut g = inner.lock().unwrap();
                    g.snapshot.quota_refreshing = false;
                    if codex_q.is_some() {
                        g.snapshot.codex_env.quota_snapshot = codex_q;
                    }
                    if agy_q.is_some() {
                        g.snapshot.agy_env.quota_snapshot = agy_q;
                    }
                    g.snapshot.clone()
                };
                if let Some(mut qg) = quota_guard.take() {
                    let _ = qg.0.take();
                }
                (on_update)(snap);
            });
        }
    }

    /// Synchronizes multi-plan `.bridge/plans/<YYYY-MM-DD>_<TASK-ID>_<slug>/` Markdown files & `INDEX.md`
    /// for a single `task_id` (`Stage 3.2 Req A`), updating `artifacts_registry.location_ref` to real file paths!
    pub fn sync_task_bridge_docs(&self, task_id: &str) {
        sync_task_bridge_docs_shared(&self.inner, &self.store, task_id, true);
        self.refresh_cached_workspace_fs_info();
    }

    /// Manually ensures `<bridge_docs_folder>/` is ignored in `<active_workspace>\.gitignore` (`Stage 3.2 §1.4`).
    pub fn ensure_active_project_bridge_gitignore(&self) -> Result<bool, String> {
        let (ws, folder) = {
            let g = self.inner.lock().unwrap();
            let ws = g
                .snapshot
                .registered_projects
                .iter()
                .find(|p| p.is_selected)
                .or_else(|| g.snapshot.registered_projects.first())
                .map(|p| p.workspace_path.clone())
                .unwrap_or_default();
            (ws, g.snapshot.app_settings.bridge_docs_folder.clone())
        };
        let added = bridge_docs::ensure_bridge_folder_in_gitignore(&ws, &folder)?;
        self.refresh_cached_workspace_fs_info();
        self.emit();
        Ok(added)
    }

    /// Synchronizes `.bridge/plans/` and rebuilds `.bridge/INDEX.md` once in $O(N)$ (`Stage 4B AUD-07`).
    pub fn sync_all_project_bridge_documents(&self) -> Result<usize, String> {
        let (ws, folder, auto_git, task_ids, all_tasks, vcp_map) = {
            let g = self.inner.lock().unwrap();
            let ws = g
                .snapshot
                .registered_projects
                .iter()
                .find(|p| p.is_selected)
                .or_else(|| g.snapshot.registered_projects.first())
                .map(|p| p.workspace_path.clone())
                .unwrap_or_default();
            let ws_norm = crate::governance::normalize_workspace_path_canonical(&ws);
            let ids: Vec<String> = g
                .orchestration
                .tasks
                .iter()
                .filter(|t| {
                    crate::governance::normalize_workspace_path_canonical(&t.workspace_path)
                        == ws_norm
                })
                .map(|t| t.task_id.clone())
                .collect();
            let mut vmap = HashMap::new();
            for vr in &g.snapshot.governance.verification_refs {
                if vr.summary.contains("VCP Local Commit ") {
                    let tid = vr
                        .candidate_id
                        .strip_prefix("vcp-")
                        .unwrap_or(vr.candidate_id.as_str())
                        .to_string();
                    vmap.insert(tid, vr.summary.clone());
                }
            }
            (
                ws,
                g.snapshot.app_settings.bridge_docs_folder.clone(),
                g.snapshot.app_settings.bridge_docs_auto_gitignore,
                ids,
                g.orchestration.tasks.clone(),
                vmap,
            )
        };
        if auto_git {
            let _ = bridge_docs::ensure_bridge_folder_in_gitignore(&ws, &folder);
        }
        // Stage 4B (`AUD-07`): Write individual task folders with `rebuild_index = false` and write `INDEX.md` ONCE!
        for tid in &task_ids {
            sync_task_bridge_docs_shared(&self.inner, &self.store, tid, false);
        }
        bridge_docs::write_workspace_bridge_index(&ws, &folder, &all_tasks, &vcp_map)?;
        self.refresh_cached_workspace_fs_info();
        self.emit();
        Ok(task_ids.len())
    }

    /// Ensures `<active_workspace>\<bridge_docs_folder>\plans\` & `notes\` exist and returns the root folder path
    /// so the UI can open it cleanly in Windows Explorer (`Stage 3.2 §1.4`).
    pub fn prepare_active_project_bridge_folder(&self) -> Result<PathBuf, String> {
        let (ws, folder, auto_git, all_tasks, vcp_map) = {
            let g = self.inner.lock().unwrap();
            let ws = g
                .snapshot
                .registered_projects
                .iter()
                .find(|p| p.is_selected)
                .or_else(|| g.snapshot.registered_projects.first())
                .map(|p| p.workspace_path.clone())
                .unwrap_or_default();
            let mut vmap = HashMap::new();
            for vr in &g.snapshot.governance.verification_refs {
                if vr.summary.contains("VCP Local Commit ") {
                    let tid = vr
                        .candidate_id
                        .strip_prefix("vcp-")
                        .unwrap_or(vr.candidate_id.as_str())
                        .to_string();
                    vmap.insert(tid, vr.summary.clone());
                }
            }
            (
                ws,
                g.snapshot.app_settings.bridge_docs_folder.clone(),
                g.snapshot.app_settings.bridge_docs_auto_gitignore,
                g.orchestration.tasks.clone(),
                vmap,
            )
        };
        if auto_git {
            let _ = bridge_docs::ensure_bridge_folder_in_gitignore(&ws, &folder);
        }
        let root_dir = bridge_docs::resolve_bridge_docs_root(&ws, &folder);
        if !root_dir.join("INDEX.md").exists() {
            let _ = bridge_docs::write_workspace_bridge_index(&ws, &folder, &all_tasks, &vcp_map);
        } else {
            let _ = std::fs::create_dir_all(root_dir.join("plans"));
            let _ = std::fs::create_dir_all(root_dir.join("notes"));
        }
        Ok(root_dir)
    }

    /// Refreshes native conversation list for one provider asynchronously (used by Session Picker Refresh).
    pub fn refresh_provider_sessions(&self, provider: ProviderKind, workspace: String) {
        let cwd = resolve_safe_cwd(&workspace);
        {
            let mut g = self.inner.lock().unwrap();
            let env = match provider {
                ProviderKind::Codex => &mut g.snapshot.codex_env,
                ProviderKind::Agy => &mut g.snapshot.agy_env,
            };
            if env.refreshing_sessions {
                return;
            }
            env.refreshing_sessions = true;
            env.sessions_error = None;
        }
        self.emit();

        let inner = Arc::clone(&self.inner);
        let store = self.store.clone();
        let on_update = Arc::clone(&self.on_update);

        self.tokio_rt.spawn(async move {
            let mut refresh_guard = Some(ResetOnDrop::new({
                let inner_g = Arc::clone(&inner);
                let upd_g = Arc::clone(&on_update);
                move || {
                    let snap = {
                        let mut g = inner_g.lock().unwrap();
                        match provider {
                            ProviderKind::Codex => g.snapshot.codex_env.refreshing_sessions = false,
                            ProviderKind::Agy => g.snapshot.agy_env.refreshing_sessions = false,
                        }
                        g.snapshot.clone()
                    };
                    (upd_g)(snap);
                }
            }));
            let (snap, updated_slots) = match provider {
                ProviderKind::Codex => {
                    let res = list_codex_threads(&cwd).await;
                    let mut g = inner.lock().unwrap();
                    let mut updated = Vec::new();
                    g.snapshot.codex_env.refreshing_sessions = false;
                    match res {
                        Ok((list, stats)) => {
                            let n = list.len();
                            let summary = format!(
                                "{} unique threads ({} active + {} archived; deduplicated from {} raw rollouts)",
                                n,
                                stats.unique_nonarch,
                                stats.unique_arch,
                                stats.raw_nonarch + stats.raw_arch
                            );
                            let labels_map = g.snapshot.session_labels.clone();
                            for slot in &mut g.snapshot.slots {
                                if slot.provider == ProviderKind::Codex
                                    && !slot.selected_session_id.is_empty()
                                {
                                    let lbl = labels_map.get(&(
                                        "codex".to_string(),
                                        slot.selected_session_id.clone(),
                                    ));
                                    if should_upgrade_slot_session_title(
                                        &slot.selected_session_title,
                                        lbl,
                                    ) {
                                        let found_native = list
                                            .iter()
                                            .find(|s| s.id == slot.selected_session_id)
                                            .and_then(|s| s.name.as_deref());
                                        let formatted = format_session_title_with_label(
                                            found_native,
                                            &slot.selected_session_id,
                                            lbl,
                                        );
                                        if !is_placeholder_session_title(&formatted)
                                            && formatted != slot.selected_session_title
                                        {
                                            slot.selected_session_title = formatted;
                                            updated.push(slot.to_persisted(&cwd));
                                        }
                                    }
                                }
                            }
                            g.snapshot.codex_env.discovered_sessions = list;
                            g.snapshot.codex_env.enum_summary = summary.clone();
                            g.snapshot.codex_env.sessions_error = None;
                            g.push_event("LIST-CODEX", "Codex", format!("Refreshed {}", summary), "Done");
                        }
                        Err(e) => {
                            g.snapshot.codex_env.sessions_error = Some(e.clone());
                            g.push_event("LIST-ERR", "Codex", e, "Error");
                        }
                    }
                    (g.snapshot.clone(), updated)
                }
                ProviderKind::Agy => {
                    let res = list_agy_sessions(&cwd).await;
                    let mut g = inner.lock().unwrap();
                    let mut updated = Vec::new();
                    g.snapshot.agy_env.refreshing_sessions = false;
                    match res {
                        Ok(list) => {
                            let n = list.len();
                            let labels_map = g.snapshot.session_labels.clone();
                            for slot in &mut g.snapshot.slots {
                                if slot.provider == ProviderKind::Agy
                                    && !slot.selected_session_id.is_empty()
                                {
                                    let lbl = labels_map.get(&(
                                        "agy".to_string(),
                                        slot.selected_session_id.clone(),
                                    ));
                                    if should_upgrade_slot_session_title(
                                        &slot.selected_session_title,
                                        lbl,
                                    ) {
                                        let found_native = list
                                            .iter()
                                            .find(|s| s.id == slot.selected_session_id)
                                            .and_then(|s| s.name.as_deref());
                                        let formatted = format_session_title_with_label(
                                            found_native,
                                            &slot.selected_session_id,
                                            lbl,
                                        );
                                        if !is_placeholder_session_title(&formatted)
                                            && formatted != slot.selected_session_title
                                        {
                                            slot.selected_session_title = formatted;
                                            updated.push(slot.to_persisted(&cwd));
                                        }
                                    }
                                }
                            }
                            g.snapshot.agy_env.discovered_sessions = list;
                            g.snapshot.agy_env.enum_summary = format!("{} AGY sessions", n);
                            g.snapshot.agy_env.sessions_error = None;
                            g.push_event(
                                "LIST-AGY",
                                "AGY",
                                format!("Refreshed {} AGY sessions", n),
                                "Done",
                            );
                        }
                        Err(e) => {
                            g.snapshot.agy_env.sessions_error = Some(e.clone());
                            g.push_event("LIST-ERR", "AGY", e, "Error");
                        }
                    }
                    (g.snapshot.clone(), updated)
                }
            };
            for rec in updated_slots {
                let _ = store.upsert_slot(&rec);
            }
            if let Some(mut rg) = refresh_guard.take() {
                let _ = rg.0.take();
            }
            (on_update)(snap);
        });
    }

    /// Toggles persistent favorite metadata WITHOUT connecting, resuming, or sending AI prompts.
    pub fn toggle_favorite(
        &self,
        provider: ProviderKind,
        session_id: &str,
        title: &str,
        cwd: &str,
        last_updated_at: &str,
    ) -> Result<bool, String> {
        let sid = session_id.trim();
        if sid.is_empty() {
            return Err("Cannot star an empty session ID.".into());
        }
        let prov_str = provider.as_str();
        let already = {
            let g = self.inner.lock().unwrap();
            g.snapshot
                .favorites
                .iter()
                .any(|f| f.provider == prov_str && f.session_id == sid)
        };

        if already {
            self.store.remove_favorite(prov_str, sid)?;
        } else {
            self.store
                .set_favorite(prov_str, sid, title, cwd, last_updated_at)?;
        }

        let updated = self.store.load_favorites()?;
        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot.favorites = updated;
        }
        self.emit();
        Ok(!already)
    }

    /// Switches provider for Slot 5 (`Flexible`) when disconnected & idle.
    pub fn toggle_flexible_provider(&self, workspace: &str) -> Result<(), String> {
        let decision_rec = {
            let mut g = self.inner.lock().unwrap();
            let (req, assigned_role) = {
                let slot = g.snapshot.slot(SlotId::Flexible);
                let role = slot.assigned_role;
                (
                    EvaluationRequest {
                        acting_slot: SlotId::Flexible,
                        assigned_role: role,
                        action: GovernanceAction::SwitchSlotProvider,
                        project_id: "bridge-v2".into(),
                        workspace_path: workspace.to_string(),
                        task_id: String::new(),
                        session_id: slot.selected_session_id.clone(),
                        session_generation: slot.session_generation,
                        slot_operation_state: slot.operation_state,
                        is_slot_connected: slot.connection_state == SlotConnectionState::Connected,
                        vcp_evidence: None,
                        has_independent_verification_evidence: false,
                        has_active_orchestrated_assignment: g.orchestration.slot_has_active_assignment(SlotId::Flexible),
                    },
                    role,
                )
            };
            let eval = g.governance.evaluate(&req);
            let dec = g.record_eval_decision(
                SlotId::Flexible,
                assigned_role,
                req.action.action_kind(),
                workspace,
                &eval,
            );
            if eval.outcome != PermissionOutcome::Allowed {
                drop(g);
                let _ = self.store.append_governance_decision(&dec);
                return Err(eval.explanation);
            }
            let slot = g.snapshot.slot_mut(SlotId::Flexible);
            if !slot.slot_id.allows_provider_switch() {
                return Err("Only Flexible slot may switch runtime providers.".into());
            }
            if slot.operation_state.blocks_mutation() {
                return Err("Cannot change Flexible provider while an operation is active or unknown.".into());
            }
            if slot.connection_state == SlotConnectionState::Connected
                || matches!(
                    slot.connection_state,
                    SlotConnectionState::Connecting | SlotConnectionState::Reconnecting
                )
            {
                return Err("Disconnect Flexible slot before changing its provider.".into());
            }
            slot.provider = match slot.provider {
                ProviderKind::Agy => ProviderKind::Codex,
                ProviderKind::Codex => ProviderKind::Agy,
            };
            slot.selected_session_id.clear();
            slot.selected_session_title.clear();
            slot.requested_model.clear();
            slot.requested_effort.clear();
            slot.observed_model = None;
            slot.observed_effort = None;
            slot.available_efforts.clear();
            slot.error = None;
            slot.config_warning = None;
            dec
        };
        let _ = self.store.append_governance_decision(&decision_rec);
        self.persist_slot(SlotId::Flexible, workspace);
        self.emit();
        Ok(())
    }

    /// Sets provider for Slot 5 (`Flexible`) directly from a single-choice dropdown.
    pub fn set_flexible_provider(&self, target: ProviderKind, workspace: &str) -> Result<(), String> {
        let current = {
            let g = self.inner.lock().unwrap();
            g.snapshot.slot(SlotId::Flexible).provider
        };
        if current == target {
            return Ok(());
        }
        self.toggle_flexible_provider(workspace)
    }

    /// Binds an existing native conversation to a slot and connects it immediately.
    pub fn bind_and_connect_existing_session(
        &self,
        slot_id: SlotId,
        workspace: String,
        session_id: String,
        title: String,
    ) -> Result<(), String> {
        let sid = session_id.trim().to_string();
        if sid.is_empty() {
            return Err("Session ID cannot be empty.".into());
        }
        let (decision_rec, hydrate_target) = {
            let mut g = self.inner.lock().unwrap();
            let (provider, op_state, prev_id, assigned_role, session_gen, is_connected, is_connecting) = {
                let s = g.snapshot.slot(slot_id);
                (
                    s.provider,
                    s.operation_state,
                    s.selected_session_id.clone(),
                    s.assigned_role,
                    s.session_generation,
                    s.connection_state == SlotConnectionState::Connected,
                    matches!(
                        s.connection_state,
                        SlotConnectionState::Connecting | SlotConnectionState::Reconnecting
                    ),
                )
            };
            if is_connecting {
                return Err(format!(
                    "{} already has a connection attempt in progress.",
                    slot_id.display_name()
                ));
            }
            let dup_err = g.check_duplicate_session_owner(slot_id, provider, &sid).err();
            let req = EvaluationRequest {
                acting_slot: slot_id,
                assigned_role,
                action: GovernanceAction::BindSession {
                    session_id: sid.clone(),
                    already_owned_by_other_slot: dup_err.is_some(),
                },
                project_id: "bridge-v2".into(),
                workspace_path: workspace.clone(),
                task_id: String::new(),
                session_id: sid.clone(),
                session_generation: session_gen,
                slot_operation_state: op_state,
                is_slot_connected: is_connected,
                vcp_evidence: None,
                has_independent_verification_evidence: false,
                has_active_orchestrated_assignment: g.orchestration.slot_has_active_assignment(slot_id),
            };
            let eval = g.governance.evaluate(&req);
            let dec = g.record_eval_decision(
                slot_id,
                assigned_role,
                req.action.action_kind(),
                &workspace,
                &eval,
            );
            if op_state.blocks_mutation() {
                drop(g);
                let _ = self.store.append_governance_decision(&dec);
                return Err(format!(
                    "Cannot rebind {} while operation state is {}.",
                    slot_id.display_name(),
                    op_state.as_label()
                ));
            }
            if eval.outcome != PermissionOutcome::Allowed {
                drop(g);
                let _ = self.store.append_governance_decision(&dec);
                return Err(dup_err.unwrap_or(eval.explanation));
            }
            if let Some(err) = dup_err {
                drop(g);
                let _ = self.store.append_governance_decision(&dec);
                return Err(err);
            }

            let changed_session = prev_id != sid;
            {
                let s = g.snapshot.slot_mut(slot_id);
                if changed_session {
                    s.session_generation += 1;
                    s.messages.clear();
                    s.history_loaded = false;
                    s.history_loading = false;
                    s.history_has_more = false;
                    s.history_next_cursor = None;
                    s.history_notice.clear();
                }
                s.selected_session_id = sid.clone();
                s.selected_session_title = title;
                s.error = None;
                s.config_warning = None;
            }
            let hydrate_info = if changed_session {
                Some((provider.as_str().to_string(), sid.clone()))
            } else {
                None
            };
            (dec, hydrate_info)
        };
        if let Some((prov_s, hydrate_sid)) = hydrate_target {
            let saved = self
                .store
                .load_conversation_messages(&prov_s, &hydrate_sid, 120)
                .unwrap_or_default();
            if !saved.is_empty() {
                let mut g = self.inner.lock().unwrap();
                if g.snapshot.slot(slot_id).selected_session_id == hydrate_sid {
                    g.hydrate_slot_local_messages_from_records(slot_id, saved);
                }
            }
        }
        let _ = self.store.append_governance_decision(&decision_rec);
        self.persist_slot(slot_id, &workspace);
        self.emit();

        self.spawn_slot_connect(slot_id, workspace, Some(sid), false, None)
    }

    /// Explicitly creates a brand-new native conversation and binds it to the slot.
    pub fn create_new_session_for_slot(
        &self,
        slot_id: SlotId,
        workspace: String,
    ) -> Result<(), String> {
        self.create_new_session_for_slot_with_label(slot_id, workspace, None)
    }

    /// Creates a brand-new native conversation with an optional custom human label (`Stage M1`).
    pub fn create_new_session_for_slot_with_label(
        &self,
        slot_id: SlotId,
        workspace: String,
        custom_label: Option<String>,
    ) -> Result<(), String> {
        let codex_epoch_bump: Option<(String, u64)> = {
            let mut g = self.inner.lock().unwrap();
            let s = g.snapshot.slot_mut(slot_id);
            if matches!(
                s.connection_state,
                SlotConnectionState::Connecting | SlotConnectionState::Reconnecting
            ) {
                return Err(format!(
                    "{} already has a connection attempt in progress.",
                    slot_id.display_name()
                ));
            }
            if s.operation_state.blocks_mutation() {
                return Err(format!(
                    "Cannot create a new session for {} while operation state is {}.",
                    slot_id.display_name(),
                    s.operation_state.as_label()
                ));
            }
            s.session_generation += 1;
            s.selected_session_title.clear();
            s.messages.clear();
            s.history_loaded = false;
            s.history_loading = false;
            s.history_has_more = false;
            s.history_next_cursor = None;
            s.history_notice.clear();
            s.error = None;
            s.config_warning = None;
            if slot_id == SlotId::Codex {
                let pk = crate::runtime::v31_ops::resolve_context_project_key(&g.snapshot, &workspace);
                let next_epoch = g.snapshot.v31.current_context_epoch(&pk).saturating_add(1);
                g.snapshot.v31.context_epochs.insert(pk.clone(), next_epoch);
                Some((pk, next_epoch))
            } else {
                None
            }
        };
        if let Some((pk, next_epoch)) = codex_epoch_bump {
            let _ = self.store.v31_upsert_context_watermark(
                &format!("epoch:{}", pk),
                next_epoch,
                Utc::now().timestamp_millis(),
            );
        }
        self.spawn_slot_connect(slot_id, workspace, None, false, custom_label)
    }

    /// Connects a slot using its already-bound `selected_session_id` (NEVER silently creates a new one!).
    pub fn connect_slot(&self, slot_id: SlotId, workspace: String) -> Result<(), String> {
        let target_id = {
            let g = self.inner.lock().unwrap();
            let s = g.snapshot.slot(slot_id);
            if s.operation_state.blocks_mutation() {
                return Err(format!(
                    "Cannot connect {} while operation state is {}.",
                    slot_id.display_name(),
                    s.operation_state.as_label()
                ));
            }
            if s.selected_session_id.trim().is_empty() {
                return Err(format!(
                    "No session bound to {}. Open Select Session to pick an existing conversation or create a new one.",
                    slot_id.display_name()
                ));
            }
            g.check_duplicate_session_owner(slot_id, s.provider, &s.selected_session_id)?;
            s.selected_session_id.clone()
        };
        self.spawn_slot_connect(slot_id, workspace, Some(target_id), false, None)
    }

    /// Reconnects a slot to its current/bound native session ID cleanly without ever self-deadlocking!
    pub fn reconnect_slot(&self, slot_id: SlotId, workspace: String) -> Result<(), String> {
        let target_id = {
            let g = self.inner.lock().unwrap();
            let s = g.snapshot.slot(slot_id);
            if s.operation_state.blocks_mutation() {
                return Err(format!(
                    "Cannot reconnect {} while operation state is {}.",
                    slot_id.display_name(),
                    s.operation_state.as_label()
                ));
            }
            let id = if !s.active_session_id.is_empty() {
                s.active_session_id.clone()
            } else {
                s.selected_session_id.clone()
            };
            if id.trim().is_empty() {
                return Err(format!(
                    "Chưa có phiên nào gắn với {}. Hãy bấm '+ Tạo phiên mới...' hoặc 'Chọn phiên khác...' để tạo/gắn phiên lần đầu.",
                    slot_id.display_name()
                ));
            }
            g.check_duplicate_session_owner(slot_id, s.provider, &id)?;
            id
        };

        // Atomic transition directly inside `spawn_slot_connect(..., is_reconnect = true)` —
        // eliminates the Phase 2 self-deadlock where `reconnect` pre-set `Reconnecting` and `connect` returned early!
        self.spawn_slot_connect(slot_id, workspace, Some(target_id), true, None)
    }

    /// Surfaces an explicit UI/connect error directly on the slot card so no failure is ever silently swallowed.
    pub fn record_slot_error(&self, slot_id: SlotId, message: String) {
        {
            let mut g = self.inner.lock().unwrap();
            let s = g.snapshot.slot_mut(slot_id);
            s.error = Some(message.clone());
            g.push_event("SLOT-ERR", slot_id.display_name(), message, "Error");
        }
        self.emit();
    }

    /// Ensures a slot is connected (resuming its bound session if valid, or creating a fresh one once
    /// if unbound or stale/unavailable). Safely no-ops if already Connected/Connecting/Reconnecting or busy.
    #[allow(dead_code)]
    pub fn ensure_slot_connected_or_created(&self, slot_id: SlotId, workspace: String) {
        self.ensure_slot_connected_or_created_with_delay(slot_id, workspace, 0);
    }

    fn ensure_slot_connected_or_created_with_delay(
        &self,
        slot_id: SlotId,
        workspace: String,
        start_delay_ms: u64,
    ) {
        let target_opt = {
            let g = self.inner.lock().unwrap();
            let s = g.snapshot.slot(slot_id);
            if matches!(
                s.connection_state,
                SlotConnectionState::Connected
                    | SlotConnectionState::Connecting
                    | SlotConnectionState::Reconnecting
            ) || s.operation_state.blocks_mutation()
            {
                return;
            }
            let raw_id = if !s.selected_session_id.trim().is_empty() {
                s.selected_session_id.trim().to_string()
            } else {
                String::new()
            };
            if !raw_id.is_empty()
                && g.check_duplicate_session_owner(slot_id, s.provider, &raw_id)
                    .is_ok()
            {
                Some(raw_id)
            } else {
                None
            }
        };
        let _ = self.spawn_slot_connect_opts(
            slot_id,
            workspace,
            target_opt,
            false,
            None,
            true,
            start_delay_ms,
        );
    }

    /// Automatically connects the 4 core Bridge agents (`Codex`, `Hydrogen`, `Neon`, `Carbon`)
    /// in the background with a 150ms stagger between AGY slots.
    pub fn auto_connect_core_agents(&self, workspace: String) {
        if workspace.trim().is_empty() {
            return;
        }
        let schedule: [(SlotId, u64); 4] = [
            (SlotId::Codex, 0),
            (SlotId::Hydrogen, 0),
            (SlotId::Neon, 150),
            (SlotId::Carbon, 300),
        ];
        for (slot_id, delay_ms) in schedule {
            self.ensure_slot_connected_or_created_with_delay(slot_id, workspace.clone(), delay_ms);
        }
    }

    /// Single atomic connection launcher guaranteeing every attempt reaches a terminal state.
    fn spawn_slot_connect(
        &self,
        slot_id: SlotId,
        workspace: String,
        target_session_id: Option<String>,
        is_reconnect: bool,
        custom_new_label: Option<String>,
    ) -> Result<(), String> {
        self.spawn_slot_connect_opts(
            slot_id,
            workspace,
            target_session_id,
            is_reconnect,
            custom_new_label,
            false,
            0,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_slot_connect_opts(
        &self,
        slot_id: SlotId,
        workspace: String,
        target_session_id: Option<String>,
        is_reconnect: bool,
        custom_new_label: Option<String>,
        auto_fallback_fresh_on_unavailable: bool,
        start_delay_ms: u64,
    ) -> Result<(), String> {
        let cwd = resolve_safe_cwd(&workspace);
        let (provider, req_model, req_effort, epoch) = {
            let mut g = self.inner.lock().unwrap();
            {
                let s = g.snapshot.slot(slot_id);
                if matches!(
                    s.connection_state,
                    SlotConnectionState::Connecting | SlotConnectionState::Reconnecting
                ) {
                    return Err(format!(
                        "{} already has a connection attempt in progress.",
                        slot_id.display_name()
                    ));
                }
                if s.operation_state.blocks_mutation() {
                    return Err(format!(
                        "{} cannot connect while operation state is {}.",
                        slot_id.display_name(),
                        s.operation_state.as_label()
                    ));
                }
            }

            let next_epoch = g.connect_epoch.get(&slot_id).copied().unwrap_or(0) + 1;
            g.connect_epoch.insert(slot_id, next_epoch);

            let (prov, rm, re) = {
                let s = g.snapshot.slot_mut(slot_id);
                s.connection_state = if is_reconnect {
                    SlotConnectionState::Reconnecting
                } else {
                    SlotConnectionState::Connecting
                };
                s.error = None;
                s.config_warning = None;
                (
                    s.provider,
                    s.requested_model.clone(),
                    s.requested_effort.clone(),
                )
            };

            let msg = match (&target_session_id, is_reconnect) {
                (Some(id), true) => format!(
                    "Reconnecting {} to {} session {}",
                    slot_id.display_name(),
                    prov.display_name(),
                    short_id(id)
                ),
                (Some(id), false) => format!(
                    "Connecting {} to {} session {}",
                    slot_id.display_name(),
                    prov.display_name(),
                    short_id(id)
                ),
                (None, _) => format!(
                    "Creating new {} session for {}",
                    prov.display_name(),
                    slot_id.display_name()
                ),
            };
            g.push_event(
                if is_reconnect { "SLOT-RECONN" } else { "SLOT-CONN" },
                slot_id.display_name(),
                msg,
                if is_reconnect { "Reconnecting" } else { "Connecting" },
            );
            (prov, rm, re, next_epoch)
        };
        self.emit();

        let inner = Arc::clone(&self.inner);
        let handle_slot = Arc::clone(self.handles.get(&slot_id).expect("fixed 5 slots"));
        let store = self.store.clone();
        let on_update = Arc::clone(&self.on_update);

        let jh = self.tokio_rt.spawn(async move {
            let _abort_cleanup = ResetOnDrop::new({
                let inner_c = Arc::clone(&inner);
                move || {
                    let mut g = inner_c.lock().unwrap();
                    if g.connect_epoch.get(&slot_id).copied().unwrap_or(0) == epoch {
                        g.connect_aborts.remove(&slot_id);
                    }
                }
            });
            // Shut down any old Bridge-owned child process for THIS slot only.
            if start_delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(start_delay_ms)).await;
                let still_mine = {
                    let g = inner.lock().unwrap();
                    g.connect_epoch.get(&slot_id).copied().unwrap_or(0) == epoch
                };
                if !still_mine {
                    return;
                }
            }
            if let Some(old) = handle_slot.lock().await.take() {
                old.shutdown().await;
            }

            let target = target_session_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());

            match provider {
                ProviderKind::Codex => {
                    // V4.0 §2 P0: Always enforce coordinator model (`gpt-6.2-sol`, default effort `low`)
                    // on connect/resume — NEVER inherit `config.toml` default (`gpt-6-luna`).
                    let (codex_req_model, codex_req_effort) = {
                        let g = inner.lock().unwrap();
                        let s = g.snapshot.slot(slot_id);
                        let rm = crate::orchestration::v4_department::SOL_MODEL_ID.to_string();
                        let re = if !s.requested_effort.trim().is_empty() {
                            s.requested_effort.trim().to_string()
                        } else {
                            crate::orchestration::v4_department::SOL_DEFAULT_EFFORT.to_string()
                        };
                        (rm, re)
                    };
                    let mut used_target = target;
                    let mut recovered_from_model_mismatch: Option<String> = None;
                    let first_res = match CodexConnection::connect_with_model(
                        &cwd,
                        used_target,
                        Some(&codex_req_model),
                        Some(&codex_req_effort),
                        false,
                    )
                    .await
                    {
                        Ok(c) => Ok(c),
                        Err(err)
                            if auto_fallback_fresh_on_unavailable
                                && used_target.is_some()
                                && is_stale_session_connect_error(&err) =>
                        {
                            used_target = None;
                            CodexConnection::connect_with_model(
                                &cwd,
                                None,
                                Some(&codex_req_model),
                                Some(&codex_req_effort),
                                false,
                            )
                            .await
                        }
                        Err(err) => Err(err),
                    };
                    let codex_conn_res = match first_res {
                        Ok(conn) => {
                            let obs = conn.model_observed().unwrap_or("").trim().to_string();
                            if !obs.eq_ignore_ascii_case(&codex_req_model) {
                                if used_target.is_some() {
                                    // Auto-recover from a mismatched resumed session (e.g. legacy `gpt-6-luna` thread)
                                    // by starting a clean `gpt-6.2-sol` thread while keeping Bridge SQLite history/checkpoints.
                                    let bad_tid = used_target.unwrap_or("").to_string();
                                    let bad_obs = if obs.is_empty() { "<empty>".into() } else { obs };
                                    conn.shutdown().await;
                                    used_target = None;
                                    recovered_from_model_mismatch = Some(format!(
                                        "Phiên cũ {} chạy model '{}' (yêu cầu '{}') — đã tự chuyển sang phiên '{}' mới, giữ nguyên lịch sử & checkpoint.",
                                        short_id(&bad_tid),
                                        bad_obs,
                                        codex_req_model,
                                        codex_req_model
                                    ));
                                    match CodexConnection::connect_with_model(
                                        &cwd,
                                        None,
                                        Some(&codex_req_model),
                                        Some(&codex_req_effort),
                                        false,
                                    )
                                    .await
                                    {
                                        Ok(fresh) => {
                                            let fresh_obs = fresh.model_observed().unwrap_or("").trim().to_string();
                                            if !fresh_obs.eq_ignore_ascii_case(&codex_req_model) {
                                                fresh.shutdown().await;
                                                Err(ConnectError::ConnectionFailed(format!(
                                                    "Coordinator model verification failed after recovery: observed '{}' (expected '{}', zero fallback).",
                                                    fresh_obs, codex_req_model
                                                )))
                                            } else {
                                                Ok(fresh)
                                            }
                                        }
                                        Err(e) => Err(e),
                                    }
                                } else {
                                    conn.shutdown().await;
                                    Err(ConnectError::ConnectionFailed(format!(
                                        "Coordinator model verification failed: observed '{}' (expected '{}', zero fallback).",
                                        obs, codex_req_model
                                    )))
                                }
                            } else {
                                Ok(conn)
                            }
                        }
                        Err(err) => Err(err),
                    };
                    if let Some(ref note) = recovered_from_model_mismatch {
                        let mut g = inner.lock().unwrap();
                        g.push_event(
                            "SLOT-MODEL-RECOVER",
                            slot_id.display_name(),
                            note.clone(),
                            "Recovered",
                        );
                    }
                    match codex_conn_res {
                        Ok(mut conn) => {
                            let tid = conn.thread_id().to_string();
                            let new_label_opt = if used_target.is_none() {
                                let proj_name = {
                                    let g = inner.lock().unwrap();
                                    active_project_short_name(&g.snapshot, &cwd)
                                };
                                let stamp = Local::now().format("%d/%m %H:%M").to_string();
                                let (slot_tag, mut initial_title) =
                                    build_new_session_slot_label(slot_id, &proj_name, &stamp);
                                if let Some(custom) = custom_new_label
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                {
                                    initial_title = format!("{} {}", slot_tag, custom);
                                }
                                conn.try_set_thread_name_best_effort(&initial_title).await;
                                Some(SessionLabelRecord {
                                    provider: "codex".to_string(),
                                    session_id: tid.clone(),
                                    slot_tag,
                                    initial_title,
                                    created_at: Utc::now().to_rfc3339(),
                                })
                            } else {
                                None
                            };
                            let title = conn.thread_title().map(ToString::to_string);
                            let model = conn.model_observed().map(ToString::to_string);
                            let effort = conn.effort_observed().map(ToString::to_string);
                            let history = conn.take_initial_history();
                            let quota = conn.read_rate_limits().await.ok();

                            let still_current = {
                                let g = inner.lock().unwrap();
                                g.connect_epoch.get(&slot_id).copied().unwrap_or(0) == epoch
                            };
                            if !still_current {
                                conn.shutdown().await;
                                return;
                            }

                            *handle_slot.lock().await = Some(SlotHandle::Codex(conn));

                            let should_fetch_turns = used_target.is_some() && history.is_empty();
                            let (snap, persisted, initial_batch) = {
                                let mut g = inner.lock().unwrap();
                                if quota.is_some() {
                                    g.snapshot.codex_env.quota_snapshot = quota;
                                }
                                if let Some(ref lbl) = new_label_opt {
                                    g.snapshot.session_labels.insert(
                                        (lbl.provider.clone(), lbl.session_id.clone()),
                                        lbl.clone(),
                                    );
                                    upsert_newly_created_discovered_session(
                                        &mut g.snapshot.codex_env.discovered_sessions,
                                        &tid,
                                        &lbl.initial_title,
                                        &cwd,
                                    );
                                }
                                let existing_lbl = g
                                    .snapshot
                                    .session_labels
                                    .get(&("codex".to_string(), tid.clone()))
                                    .cloned();
                                let s = g.snapshot.slot_mut(slot_id);
                                s.connection_state = SlotConnectionState::Connected;
                                s.active_session_id = tid.clone();
                                s.selected_session_id = tid.clone();
                                s.connected_at_unix = Utc::now().timestamp();
                                if let Some(ref lbl) = new_label_opt {
                                    s.selected_session_title = lbl.initial_title.clone();
                                } else {
                                    let raw_title = title
                                        .as_deref()
                                        .filter(|t| !t.trim().is_empty())
                                        .or_else(|| {
                                            if s.selected_session_title.is_empty() {
                                                None
                                            } else {
                                                Some(s.selected_session_title.as_str())
                                            }
                                        });
                                    s.selected_session_title = format_session_title_with_label(
                                        raw_title,
                                        &tid,
                                        existing_lbl.as_ref(),
                                    );
                                }
                                s.observed_model = model;
                                s.observed_effort = effort;
                                s.history_loading = should_fetch_turns;
                                s.history_has_more = false;
                                s.history_next_cursor = None;
                                s.error = None;

                                let batch = if !history.is_empty() {
                                    g.reconcile_slot_native_history(slot_id, history, false)
                                } else {
                                    vec![]
                                };
                                let s = g.snapshot.slot_mut(slot_id);
                                s.history_notice = String::new();
                                let rec = s.to_persisted(&cwd);
                                g.push_event(
                                    "SLOT-READY",
                                    slot_id.display_name(),
                                    format!("Connected Codex thread {}", short_id(&tid)),
                                    "Connected",
                                );
                                (g.snapshot.clone(), rec, batch)
                            };
                            if let Some(ref lbl) = new_label_opt {
                                let _ = store.upsert_session_label(lbl);
                            }
                            let _ = store.upsert_slot(&persisted);
                            let _ = store.upsert_conversation_messages_batch(&initial_batch);
                            let _ = store.append_journal(
                                slot_id.id_str(),
                                "CONNECTED",
                                &format!("Codex thread {}", tid),
                            );
                            (on_update)(snap);

                            // Non-blocking incremental Codex history fetch via `thread/turns/list`
                            if should_fetch_turns {
                                let page_res = {
                                    let mut guard = handle_slot.lock().await;
                                    match guard.as_mut() {
                                        Some(SlotHandle::Codex(c)) => c.fetch_turns_page(None, 20).await,
                                        _ => Err("Codex handle closed before history load.".into()),
                                    }
                                };
                                let (hist_snap, hist_batch) = {
                                    let mut g = inner.lock().unwrap();
                                    let current_ok = g.connect_epoch.get(&slot_id).copied().unwrap_or(0)
                                        == epoch
                                        && g.snapshot.slot(slot_id).active_session_id == tid;
                                    if !current_ok {
                                        return;
                                    }
                                    g.snapshot.slot_mut(slot_id).history_loading = false;
                                    match page_res {
                                        Ok(page) => {
                                            let fetched_len = page.messages.len();
                                            let has_more = page.has_more;
                                            let next_cursor = page.next_cursor;
                                            let batch = g.reconcile_slot_native_history(
                                                slot_id,
                                                page.messages,
                                                false,
                                            );
                                            let s = g.snapshot.slot_mut(slot_id);
                                            s.history_has_more = has_more;
                                            s.history_next_cursor = next_cursor;
                                            if fetched_len > 0 {
                                                s.history_loaded = true;
                                                s.history_notice = if has_more {
                                                    "Showing recent native Codex turns — use Load Older Messages for earlier history."
                                                        .into()
                                                } else {
                                                    String::new()
                                                };
                                            } else if s.messages.is_empty() {
                                                s.history_notice =
                                                    "Resumed native Codex thread — no prior messages found in thread history."
                                                        .into();
                                            }
                                            g.push_event(
                                                "HIST-CODEX",
                                                slot_id.display_name(),
                                                format!(
                                                    "Loaded {} native Codex history message(s) (has_more={})",
                                                    fetched_len, has_more
                                                ),
                                                "Done",
                                            );
                                            (g.snapshot.clone(), batch)
                                        }
                                        Err(e) => {
                                            let s = g.snapshot.slot_mut(slot_id);
                                            s.history_notice = format!(
                                                "Native Codex thread connected; historical transcript unavailable ({}).",
                                                e
                                            );
                                            g.push_event("HIST-WARN", slot_id.display_name(), e, "Warning");
                                            (g.snapshot.clone(), vec![])
                                        }
                                    }
                                };
                                let _ = store.upsert_conversation_messages_batch(&hist_batch);
                                (on_update)(hist_snap);
                            }
                        }
                        Err(err) => {
                            let snap = apply_connect_error(&inner, slot_id, epoch, err);
                            if let Some(s) = snap {
                                (on_update)(s);
                            }
                        }
                    }
                }
                ProviderKind::Agy => {
                    let enforced_req_model = match slot_id.expected_fixed_model() {
                        Some(fixed) => Some(fixed.to_string()),
                        None => {
                            let clean = req_model.trim();
                            if clean.is_empty() || is_prohibited_agy_orchestrator_model(clean) {
                                Some("gemini-4-neon".to_string())
                            } else {
                                Some(clean.to_string())
                            }
                        }
                    };
                    let rm_opt = enforced_req_model.as_deref();
                    let re_opt = if req_effort.trim().is_empty() {
                        None
                    } else {
                        Some(req_effort.as_str())
                    };

                    let mut used_target = target;
                    let agy_conn_res =
                        match AgyConnection::connect(&cwd, used_target, rm_opt, re_opt).await {
                            Ok(c) => Ok(c),
                            Err(err)
                                if auto_fallback_fresh_on_unavailable
                                    && used_target.is_some()
                                    && is_stale_session_connect_error(&err) =>
                            {
                                used_target = None;
                                AgyConnection::connect(&cwd, None, rm_opt, re_opt).await
                            }
                            Err(err) => Err(err),
                        };
                    match agy_conn_res {
                        Ok(mut conn) => {
                            // Defense-in-depth: if the resumed/new AGY session reported an Orchestrator model
                            // or drifted off the slot's expected fixed Gemini 4 model, switch it immediately!
                            if let Some(expected) = slot_id.expected_fixed_model() {
                                if !conn
                                    .model_observed()
                                    .is_some_and(|obs| obs.eq_ignore_ascii_case(expected))
                                {
                                    let _ = conn.apply_model(expected).await;
                                }
                            } else if conn
                                .model_observed()
                                .is_some_and(is_prohibited_agy_orchestrator_model)
                            {
                                let _ = conn.apply_model("gemini-4-neon").await;
                            }

                            let sid = conn.session_id().to_string();
                            let new_label_opt = if used_target.is_none() {
                                let proj_name = {
                                    let g = inner.lock().unwrap();
                                    active_project_short_name(&g.snapshot, &cwd)
                                };
                                let stamp = Local::now().format("%d/%m %H:%M").to_string();
                                let (slot_tag, mut initial_title) =
                                    build_new_session_slot_label(slot_id, &proj_name, &stamp);
                                if let Some(custom) = custom_new_label
                                    .as_deref()
                                    .map(str::trim)
                                    .filter(|s| !s.is_empty())
                                {
                                    initial_title = format!("{} {}", slot_tag, custom);
                                }
                                Some(SessionLabelRecord {
                                    provider: "agy".to_string(),
                                    session_id: sid.clone(),
                                    slot_tag,
                                    initial_title,
                                    created_at: Utc::now().to_rfc3339(),
                                })
                            } else {
                                None
                            };
                            let model = conn.model_observed().map(ToString::to_string);
                            let effort = conn.effort_observed().map(ToString::to_string);
                            let avail_models = conn.available_models().to_vec();
                            let avail_efforts = conn.available_efforts().to_vec();
                            let tier = conn.tier_observed().map(ToString::to_string);
                            let mut cfg_warn = conn.config_warning().map(ToString::to_string);
                            let replayed_history = conn.take_initial_history();
                            let used_session_load = conn.history_replayed();

                            // Enforce fixed-slot model integrity diagnostics if runtime still did not switch
                            if let (Some(expected), Some(obs)) =
                                (slot_id.expected_fixed_model(), model.as_deref())
                            {
                                if !obs.eq_ignore_ascii_case(expected) {
                                    let mismatch = format!(
                                        "Slot {} expects model '{}', but native AGY runtime reported '{}'.",
                                        slot_id.display_name(),
                                        expected,
                                        obs
                                    );
                                    cfg_warn = Some(match cfg_warn {
                                        Some(prev) => format!("{} | {}", prev, mismatch),
                                        None => mismatch,
                                    });
                                }
                            }

                            let still_current = {
                                let g = inner.lock().unwrap();
                                g.connect_epoch.get(&slot_id).copied().unwrap_or(0) == epoch
                            };
                            if !still_current {
                                conn.shutdown().await;
                                return;
                            }

                            *handle_slot.lock().await = Some(SlotHandle::Agy(conn));

                            let (snap, persisted, hist_batch) = {
                                let mut g = inner.lock().unwrap();
                                if let Some(av) = g.snapshot.agy_env.availability.as_mut() {
                                    if !avail_models.is_empty() {
                                        av.available_models = avail_models;
                                    }
                                    if let Some(tier_name) = tier {
                                        av.auth_summary =
                                            Some(format!("Native AGY Auth ({})", tier_name));
                                    }
                                }
                                if let Some(ref lbl) = new_label_opt {
                                    g.snapshot.session_labels.insert(
                                        (lbl.provider.clone(), lbl.session_id.clone()),
                                        lbl.clone(),
                                    );
                                    upsert_newly_created_discovered_session(
                                        &mut g.snapshot.agy_env.discovered_sessions,
                                        &sid,
                                        &lbl.initial_title,
                                        &cwd,
                                    );
                                }
                                let discovered_title = g
                                    .snapshot
                                    .agy_env
                                    .discovered_sessions
                                    .iter()
                                    .find(|x| x.id == sid)
                                    .and_then(|x| x.name.clone());
                                let existing_lbl = g
                                    .snapshot
                                    .session_labels
                                    .get(&("agy".to_string(), sid.clone()))
                                    .cloned();

                                {
                                    let s = g.snapshot.slot_mut(slot_id);
                                    s.connection_state = SlotConnectionState::Connected;
                                    s.active_session_id = sid.clone();
                                    s.selected_session_id = sid.clone();
                                    s.connected_at_unix = Utc::now().timestamp();
                                    if let Some(ref lbl) = new_label_opt {
                                        s.selected_session_title = lbl.initial_title.clone();
                                    } else {
                                        let raw_title = discovered_title
                                            .as_deref()
                                            .filter(|t| !t.trim().is_empty())
                                            .or_else(|| {
                                                if s.selected_session_title.is_empty() {
                                                    None
                                                } else {
                                                    Some(s.selected_session_title.as_str())
                                                }
                                            });
                                        s.selected_session_title = format_session_title_with_label(
                                            raw_title,
                                            &sid,
                                            existing_lbl.as_ref(),
                                        );
                                    }
                                    s.observed_model = model;
                                    s.observed_effort = effort;
                                    s.available_efforts = avail_efforts;
                                    s.history_loading = false;
                                    s.history_has_more = false;
                                    s.history_next_cursor = None;
                                    s.error = None;
                                    s.config_warning = cfg_warn;
                                }

                                let replayed_count = replayed_history.len();
                                let batch = if !replayed_history.is_empty() {
                                    g.reconcile_slot_native_history(slot_id, replayed_history, false)
                                } else {
                                    vec![]
                                };

                                let s = g.snapshot.slot_mut(slot_id);
                                s.history_notice = if used_target.is_none() || replayed_count > 0 {
                                    String::new()
                                } else if !used_session_load {
                                    if s.messages.is_empty() {
                                        "Native AGY session resumed (fallback session/resume) — prior transcript was not replayed by runtime."
                                            .into()
                                    } else {
                                        "Showing Bridge-local persisted history; native AGY runtime did not replay earlier messages."
                                            .into()
                                    }
                                } else {
                                    String::new()
                                };

                                let rec = s.to_persisted(&cwd);
                                g.push_event(
                                    "SLOT-READY",
                                    slot_id.display_name(),
                                    format!(
                                        "Connected AGY session {} ({} native messages replayed)",
                                        short_id(&sid),
                                        replayed_count
                                    ),
                                    "Connected",
                                );
                                (g.snapshot.clone(), rec, batch)
                            };
                            if let Some(ref lbl) = new_label_opt {
                                let _ = store.upsert_session_label(lbl);
                            }
                            let _ = store.upsert_slot(&persisted);
                            let _ = store.upsert_conversation_messages_batch(&hist_batch);
                            let _ = store.append_journal(
                                slot_id.id_str(),
                                "CONNECTED",
                                &format!("AGY session {}", sid),
                            );
                            (on_update)(snap);
                        }
                        Err(err) => {
                            let snap = apply_connect_error(&inner, slot_id, epoch, err);
                            if let Some(s) = snap {
                                (on_update)(s);
                            }
                        }
                    }
                }
            }
        });
        {
            let mut g = self.inner.lock().unwrap();
            if g.connect_epoch.get(&slot_id).copied().unwrap_or(0) == epoch
                && matches!(
                    g.snapshot.slot(slot_id).connection_state,
                    SlotConnectionState::Connecting | SlotConnectionState::Reconnecting
                )
            {
                g.connect_aborts.insert(slot_id, jh.abort_handle());
            }
        }

        Ok(())
    }

    /// Incrementally loads an older page of native Codex turns via `thread/turns/list` (zero AI turns).
    pub fn load_older_history(&self, slot_id: SlotId) {
        let (tid, cursor, epoch) = {
            let mut g = self.inner.lock().unwrap();
            let s = g.snapshot.slot_mut(slot_id);
            if s.provider != ProviderKind::Codex
                || s.connection_state != SlotConnectionState::Connected
                || s.operation_state.blocks_mutation()
                || s.history_loading
                || !s.history_has_more
            {
                return;
            }
            let Some(cur) = s.history_next_cursor.clone() else {
                s.history_has_more = false;
                return;
            };
            s.history_loading = true;
            let tid = s.active_session_id.clone();
            let epoch = g.connect_epoch.get(&slot_id).copied().unwrap_or(0);
            (tid, cur, epoch)
        };
        self.emit();

        let inner = Arc::clone(&self.inner);
        let handle_slot = Arc::clone(self.handles.get(&slot_id).expect("fixed 5 slots"));
        let store = self.store.clone();
        let on_update = Arc::clone(&self.on_update);

        self.tokio_rt.spawn(async move {
            let page_res = {
                let mut guard = handle_slot.lock().await;
                match guard.as_mut() {
                    Some(SlotHandle::Codex(c)) => c.fetch_turns_page(Some(&cursor), 20).await,
                    _ => Err("Codex handle is not open.".into()),
                }
            };
            let (snap, batch) = {
                let mut g = inner.lock().unwrap();
                let current_ok = g.connect_epoch.get(&slot_id).copied().unwrap_or(0) == epoch
                    && g.snapshot.slot(slot_id).active_session_id == tid;
                if !current_ok {
                    return;
                }
                g.snapshot.slot_mut(slot_id).history_loading = false;
                match page_res {
                    Ok(page) => {
                        let count = page.messages.len();
                        let has_more = page.has_more;
                        let next_cursor = page.next_cursor;
                        let batch = g.reconcile_slot_native_history(slot_id, page.messages, true);
                        let s = g.snapshot.slot_mut(slot_id);
                        s.history_has_more = has_more;
                        s.history_next_cursor = next_cursor;
                        if !has_more {
                            s.history_notice.clear();
                        }
                        g.push_event(
                            "HIST-OLDER",
                            slot_id.display_name(),
                            format!("Loaded {} older Codex message(s) (has_more={})", count, has_more),
                            "Done",
                        );
                        (g.snapshot.clone(), batch)
                    }
                    Err(e) => {
                        g.push_event("HIST-ERR", slot_id.display_name(), e, "Warning");
                        (g.snapshot.clone(), vec![])
                    }
                }
            };
            let _ = store.upsert_conversation_messages_batch(&batch);
            (on_update)(snap);
        });
    }

    /// Disconnects a slot cleanly without deleting the user's native session or persisted binding.
    pub fn disconnect_slot(&self, slot_id: SlotId, workspace: &str) {
        {
            let mut g = self.inner.lock().unwrap();
            let next_epoch = g.connect_epoch.get(&slot_id).copied().unwrap_or(0) + 1;
            g.connect_epoch.insert(slot_id, next_epoch);

            if let Some(ab) = g.connect_aborts.remove(&slot_id) {
                ab.abort();
            }
            let was_codex_da2 = slot_id == SlotId::Codex && g.codex_da2_active;
            if was_codex_da2 {
                g.codex_da2_active = false;
                g.snapshot.codex_mediating_permission = false;
                g.snapshot.codex_mediating_banner_text.clear();
            }
            if let Some(cancel) = g.cancels.remove(&slot_id) {
                let _ = cancel.send(());
            }
            let s = g.snapshot.slot_mut(slot_id);
            let was_active_op = !was_codex_da2
                && matches!(
                    s.operation_state,
                    SlotOperationState::Sending | SlotOperationState::Cancelling
                );
            s.active_session_id.clear();
            s.connected_at_unix = 0;
            s.history_loading = false;
            s.history_has_more = false;
            s.history_next_cursor = None;
            if was_codex_da2 {
                s.operation_state = SlotOperationState::Idle;
                s.current_assignment = "Idle (Chief Supervisor)".into();
            }
            if was_active_op {
                // Disconnecting transport while an operation was in flight does NOT prove it stopped!
                s.operation_state = SlotOperationState::Unknown;
                s.connection_state = SlotConnectionState::UnknownOperation;
                s.error = Some(
                    "Disconnected while an operation was in flight; outcome is unknown until reconciled."
                        .into(),
                );
            } else if s.operation_state != SlotOperationState::Unknown {
                s.connection_state = SlotConnectionState::Disconnected;
                s.error = None;
            }
            g.push_event(
                "SLOT-DISC",
                slot_id.display_name(),
                format!("Disconnected {}", slot_id.display_name()),
                "Offline",
            );
        }
        self.persist_slot(slot_id, workspace);
        // V3.1 P0-05: Mark any running Orchestrator recovery session for this slot as Interrupted (keep lock until confirmed stopped)
        let interrupted_rs: Vec<String> = {
            let g = self.inner.lock().unwrap();
            let slot_name = slot_id.display_name().to_lowercase();
            g.snapshot
                .v31
                .recovery_sessions
                .iter()
                .filter(|r| {
                    r.status == "running"
                        && r.orchestrator_agent.to_lowercase().contains(&slot_name)
                })
                .map(|r| r.recovery_session_id.clone())
                .collect()
        };
        for rs_id in interrupted_rs {
            self.v31_mark_recovery_interrupted(workspace, &rs_id);
        }
        self.emit();

        let handle_slot = Arc::clone(self.handles.get(&slot_id).expect("fixed 5 slots"));
        self.tokio_rt.spawn(async move {
            if let Some(h) = handle_slot.lock().await.take() {
                h.shutdown().await;
            }
        });
    }

    /// Unbinds a slot's saved native session reference (WITHOUT deleting native history).
    pub fn unbind_slot_session(&self, slot_id: SlotId, workspace: &str) -> Result<(), String> {
        {
            let mut g = self.inner.lock().unwrap();
            let s = g.snapshot.slot_mut(slot_id);
            if s.operation_state.blocks_mutation() {
                return Err(format!(
                    "Cannot unbind {} while operation state is {}.",
                    slot_id.display_name(),
                    s.operation_state.as_label()
                ));
            }
            if s.connection_state == SlotConnectionState::Connected
                || matches!(
                    s.connection_state,
                    SlotConnectionState::Connecting | SlotConnectionState::Reconnecting
                )
            {
                return Err(format!(
                    "Disconnect {} before unbinding its native session.",
                    slot_id.display_name()
                ));
            }
            s.selected_session_id.clear();
            s.selected_session_title.clear();
            s.active_session_id.clear();
            s.messages.clear();
            s.history_loaded = false;
            s.history_notice.clear();
            s.error = None;
            s.connection_state = SlotConnectionState::Disconnected;
            g.push_event(
                "SLOT-UNBIND",
                slot_id.display_name(),
                format!(
                    "Released session binding for {} (native session preserved)",
                    slot_id.display_name()
                ),
                "Unbound",
            );
        }
        self.persist_slot(slot_id, workspace);
        let _ = self.store.append_journal(
            slot_id.id_str(),
            "UNBIND",
            "Session binding released by user; native session preserved.",
        );
        self.emit();
        Ok(())
    }

    /// Approved Flexible Slot (PAS05) context clearing after safely completed assignment.
    /// Preserves shared budgets and journal/evidence references; detaches current working session
    /// and deterministically revokes stale Flexible approvals & workspace ownership (DEC-016).
    pub fn clear_flexible_assignment_context(&self, workspace: &str) -> Result<(), String> {
        let (revoked_approvals, released_ownerships, orch_ctrl) = {
            let mut g = self.inner.lock().unwrap();
            let req = {
                let s = g.snapshot.slot(SlotId::Flexible);
                EvaluationRequest {
                    acting_slot: SlotId::Flexible,
                    assigned_role: AgentRole::default_for_slot(SlotId::Flexible),
                    action: GovernanceAction::ClearFlexibleContext,
                    project_id: "bridge-v2".into(),
                    workspace_path: workspace.to_string(),
                    task_id: String::new(),
                    session_id: s.selected_session_id.clone(),
                    session_generation: s.session_generation,
                    slot_operation_state: s.operation_state,
                    is_slot_connected: s.connection_state == SlotConnectionState::Connected,
                    vcp_evidence: None,
                    has_independent_verification_evidence: false,
                    has_active_orchestrated_assignment: g.orchestration.slot_has_active_assignment(SlotId::Flexible),
                }
            };
            let eval = g.governance.evaluate(&req);
            if eval.outcome != PermissionOutcome::Allowed {
                return Err(eval.explanation);
            }
            if g.orchestration.slot_has_active_assignment(SlotId::Flexible) {
                return Err(
                    "Cannot clear Flexible context while it holds an active orchestrated assignment or operation.".into(),
                );
            }
            if g.governance.has_reconcilable_ownership_for_slot(SlotId::Flexible) {
                return Err(
                    "Cannot clear Flexible context while an Uncertain or Suspended workspace ownership hold requires explicit operator reconciliation.".into(),
                );
            }
            let s = g.snapshot.slot_mut(SlotId::Flexible);
            if s.operation_state.blocks_mutation() {
                return Err(
                    "Cannot clear Flexible context while an operation is active or unknown.".into(),
                );
            }
            let next_epoch = g.connect_epoch.get(&SlotId::Flexible).copied().unwrap_or(0) + 1;
            g.connect_epoch.insert(SlotId::Flexible, next_epoch);
            let s = g.snapshot.slot_mut(SlotId::Flexible);
            s.session_generation += 1;
            s.selected_session_id.clear();
            s.selected_session_title.clear();
            s.active_session_id.clear();
            s.observed_model = None;
            s.observed_effort = None;
            s.assigned_role = AgentRole::ManualChat;
            s.messages.clear();
            s.history_loaded = false;
            s.history_notice = "Flexible working context cleared (budgets & evidence preserved; stale permissions revoked).".into();
            s.current_assignment = "Idle (Cleared — Ready for Next Assignment)".into();
            s.connection_state = SlotConnectionState::Disconnected;
            s.error = None;
            s.config_warning = None;

            let revoked = g.governance.revoke_slot_approvals(
                SlotId::Flexible,
                "Revoked automatically when Flexible assignment context was cleared (DEC-016).",
            );
            let released = g.governance.release_slot_ownerships(SlotId::Flexible);
            g.orchestration.control.flexible_context_state = FlexibleSlotContextState::Clean;
            g.orchestration.control.updated_at = Utc::now().to_rfc3339();
            let orch_ctrl = g.orchestration.control.clone();
            g.sync_governance_snapshot();
            g.sync_orchestration_snapshot();

            g.push_event(
                "FLEX-CLEAR",
                "Flexible",
                format!(
                    "Cleared Flexible slot context ({} approval(s) revoked, {} ownership(s) released); participation history & shared 5/5/3/3/2 budgets preserved.",
                    revoked.len(),
                    released.len()
                ),
                "Cleared",
            );
            (revoked, released, orch_ctrl)
        };
        for ap in &revoked_approvals {
            let _ = self.store.upsert_governance_approval(ap);
        }
        for own in &released_ownerships {
            let _ = self.store.upsert_governance_ownership(own);
        }
        let _ = self.store.save_orchestration_control(&orch_ctrl);
        self.persist_slot(SlotId::Flexible, workspace);
        let _ = self.store.append_journal(
            "flexible",
            "FLEX-CLEAR",
            "Cleared Flexible working context while preserving evidence & budgets.",
        );
        self.emit();

        let handle_slot = Arc::clone(self.handles.get(&SlotId::Flexible).expect("flexible slot"));
        self.tokio_rt.spawn(async move {
            if let Some(h) = handle_slot.lock().await.take() {
                h.shutdown().await;
            }
        });
        Ok(())
    }

    /// Shared deterministic reconciliation helper for `Unknown` operations, stranded active
    /// `TaskAssignment`s, `Reserved` `BudgetReservation`s, parent `OrchestratedTask`s, and
    /// `SlotOperationState::Unknown -> Idle` (`DEF-P5-04`, `KL-P4-06`).
    fn reconcile_slot_unknown_orchestration_locked(
        g: &mut RuntimeInner,
        slot_id: SlotId,
        ws_snap: &WorkspaceObservationSnapshot,
        reason_label: &str,
    ) -> (
        Vec<RuntimeOperation>,
        Vec<TaskAssignment>,
        Vec<BudgetReservation>,
        Vec<OrchestratedTask>,
        Option<crate::orchestration::OrchestrationControlRecord>,
    ) {
        let now = Utc::now().to_rfc3339();
        let ws_summary = ws_snap.summary_line();
        let snap_json = serde_json::to_string(ws_snap).unwrap_or_default();

        // 1. Clear SlotOperationState::Unknown -> Idle when no active turn is running on slot_id
        {
            let s = g.snapshot.slot_mut(slot_id);
            if s.operation_state == SlotOperationState::Unknown {
                s.operation_state = SlotOperationState::Idle;
                if s.connection_state == SlotConnectionState::UnknownOperation {
                    s.connection_state = if s.active_session_id.is_empty() {
                        SlotConnectionState::Disconnected
                    } else {
                        SlotConnectionState::Connected
                    };
                }
                s.error = None;
            }
        }

        // 2. Transition Unknown operations on slot_id -> Interrupted (stop_confirmed = true)
        let mut rec_ops = Vec::new();
        let mut rec_op_ids = Vec::new();
        let mut rec_assign_ids = Vec::new();
        let mut affected_task_ids = Vec::new();
        for op in &mut g.orchestration.operations {
            if op.slot_id == slot_id && op.state == OperationState::Unknown {
                op.state = OperationState::Interrupted;
                op.waiting_reason = None;
                op.stop_confirmed = true;
                op.post_snapshot_json = snap_json.clone();
                op.blocker_reason = format!("{} | {}", reason_label, ws_summary);
                op.updated_at = now.clone();
                rec_op_ids.push(op.operation_id.clone());
                if !op.assignment_id.is_empty() {
                    rec_assign_ids.push(op.assignment_id.clone());
                }
                if !affected_task_ids.contains(&op.task_id) {
                    affected_task_ids.push(op.task_id.clone());
                }
                rec_ops.push(op.clone());
            }
        }

        // 3. Deactivate active TaskAssignments tied to reconciled Unknown->Interrupted ops
        // (and any stranded active assignment on slot_id whose operation no longer locks role)
        // so slot_has_active_assignment(slot_id) clears and set_slot_assigned_role unlocks (`DEF-P5-04`).
        let mut deactivated_assigns = Vec::new();
        let locked_assign_ids: Vec<String> = g
            .orchestration
            .operations
            .iter()
            .filter(|o| o.slot_id == slot_id && o.state.locks_slot_role())
            .map(|o| o.assignment_id.clone())
            .collect();
        for asg in &mut g.orchestration.assignments {
            if asg.active
                && asg.slot_id == slot_id
                && (rec_assign_ids.contains(&asg.assignment_id)
                    || !locked_assign_ids.contains(&asg.assignment_id))
            {
                asg.active = false;
                asg.updated_at = now.clone();
                deactivated_assigns.push(asg.clone());
            }
        }

        // 4. Release any stranded Reserved BudgetReservations tied to reconciled ops
        let mut released_bres = Vec::new();
        let bres_ids: Vec<String> = g
            .orchestration
            .budget_reservations
            .iter()
            .filter(|r| {
                r.state == crate::orchestration::BudgetReservationState::Reserved
                    && rec_op_ids.contains(&r.operation_id)
            })
            .map(|r| r.reservation_id.clone())
            .collect();
        for rid in bres_ids {
            if let Ok(rel) = g.orchestration.release_budget_reservation(&rid) {
                released_bres.push(rel);
            }
        }

        // 5. Mark affected parent OrchestratedTasks as Blocked with honest operator guidance
        let mut updated_tasks = Vec::new();
        for tid in &affected_task_ids {
            if let Some(task) = g.orchestration.task_mut(tid) {
                if !matches!(task.state, TaskState::Completed | TaskState::Cancelled) {
                    task.state = TaskState::Blocked;
                    task.blocker_reason =
                        "Operation interrupted and reconciled by operator — click Re-queue Interrupted or Cancel."
                            .into();
                    task.updated_at = now.clone();
                    updated_tasks.push(task.clone());
                }
            }
        }

        // 6. If CancelRequested has zero remaining unconfirmed ops, return control_state cleanly to Idle
        let mut updated_ctrl = None;
        let still_unconfirmed = g.orchestration.operations.iter().any(|o| {
            o.state == OperationState::Unknown
                || (o.state == OperationState::Interrupting && !o.stop_confirmed)
        });
        if g.orchestration.control.control_state == OrchestrationControlState::CancelRequested
            && !still_unconfirmed
        {
            g.orchestration.control.control_state = OrchestrationControlState::Idle;
            g.orchestration.control.last_feedback =
                "Reconciled interrupted operation — control returned to Idle (no auto-replay)."
                    .into();
            g.orchestration.control.updated_at = now.clone();
            updated_ctrl = Some(g.orchestration.control.clone());
        } else if !rec_ops.is_empty() {
            g.orchestration.control.last_feedback = format!(
                "Reconciled {} interrupted op(s) on {} — click Re-queue Interrupted or Cancel (no auto-replay).",
                rec_ops.len(),
                slot_id.display_name()
            );
            g.orchestration.control.updated_at = now.clone();
            updated_ctrl = Some(g.orchestration.control.clone());
        }

        if !rec_ops.is_empty() || !deactivated_assigns.is_empty() || !released_bres.is_empty() {
            g.sync_orchestration_snapshot();
        }
        (
            rec_ops,
            deactivated_assigns,
            released_bres,
            updated_tasks,
            updated_ctrl,
        )
    }

    /// Operator acknowledgement after reconciling an interrupted/unknown operation.
    /// Also reconciles accompanying `UncertainReconciliationRequired` ownership holds, deactivates
    /// stranded `TaskAssignment`s, releases stranded `Reserved` budget reservations, marks affected
    /// tasks `Blocked`, and attaches a read-only machine-observed workspace snapshot (`KL-P4-06`, `DEF-P5-04`).
    pub fn acknowledge_unknown_operation(&self, slot_id: SlotId, workspace: &str) {
        let ws_snap = capture_workspace_snapshot(workspace, &[]);
        let ws_summary = ws_snap.summary_line();
        let (released, reconciled_ops, deactivated_assigns, released_bres, updated_tasks, updated_ctrl) = {
            let mut g = self.inner.lock().unwrap();
            let op_state_before = g.snapshot.slot(slot_id).operation_state;
            let (rec_ops, dec_asg, rel_bres, utasks, uctrl) =
                Self::reconcile_slot_unknown_orchestration_locked(
                    &mut g,
                    slot_id,
                    &ws_snap,
                    "Reconciled by operator (Acknowledge Unknown)",
                );
            if op_state_before == SlotOperationState::Unknown {
                g.push_event(
                    "RECONCILED",
                    slot_id.display_name(),
                    format!(
                        "Unknown operation reconciled by operator for {} ({})",
                        slot_id.display_name(),
                        ws_summary
                    ),
                    "Clear",
                );
            }
            let mut rel = g.governance.release_slot_ownerships(slot_id);
            if op_state_before == SlotOperationState::Unknown
                || !rec_ops.is_empty()
                || g.governance.has_reconcilable_ownership_for_slot(slot_id)
            {
                let note = format!(
                    "Operator acknowledged unknown operation | Machine workspace snapshot: {}",
                    ws_summary
                );
                if let Ok(rec_rel) = g.governance.reconcile_slot_ownership(
                    slot_id,
                    ApprovalActor::ProductAuthorityUi,
                    &note,
                    SlotOperationState::Idle,
                ) {
                    rel.extend(rec_rel);
                }
            }
            if !rel.is_empty() {
                g.sync_governance_snapshot();
            }
            (rel, rec_ops, dec_asg, rel_bres, utasks, uctrl)
        };
        for own in &released {
            let _ = self.store.upsert_governance_ownership(own);
        }
        for op in &reconciled_ops {
            let _ = self.store.upsert_orchestration_operation(op);
        }
        for asg in &deactivated_assigns {
            let _ = self.store.upsert_orchestration_assignment(asg);
        }
        for r in &released_bres {
            let _ = self.store.upsert_orchestration_budget_reservation(r);
        }
        for t in &updated_tasks {
            let _ = self.store.upsert_orchestrated_task(t);
        }
        if let Some(ctrl) = &updated_ctrl {
            let _ = self.store.save_orchestration_control(ctrl);
        }
        self.persist_slot(slot_id, workspace);
        let _ = self.store.append_journal(
            slot_id.id_str(),
            "RECONCILED",
            &format!("Operator acknowledged unknown operation state ({}).", ws_summary),
        );
        self.emit();
    }

    /// Explicit operator reconciliation of `UncertainReconciliationRequired` or `Suspended`
    /// workspace ownership holds — works independently of whether `slot.operation_state` is `Idle` (`DEF-P4-05`).
    /// Atomically clears `SlotOperationState::Unknown -> Idle`, deactivates stranded `TaskAssignment`s,
    /// releases stranded `Reserved` budget reservations, marks parent tasks `Blocked`, and attaches
    /// a read-only machine-observed workspace snapshot (`KL-P4-06`, `DEF-P5-04`).
    pub fn reconcile_workspace_ownership(
        &self,
        slot_id: SlotId,
        actor: ApprovalActor,
        evidence_note: &str,
        workspace: &str,
    ) -> Result<Vec<WorkspaceOwnershipRecord>, String> {
        let ws_snap = capture_workspace_snapshot(workspace, &[]);
        let ws_summary = ws_snap.summary_line();
        let (released, reconciled_ops, deactivated_assigns, released_bres, updated_tasks, updated_ctrl, dec) = {
            let mut g = self.inner.lock().unwrap();
            let (op_state, assigned_role) = {
                let s = g.snapshot.slot(slot_id);
                (s.operation_state, s.assigned_role)
            };
            let rel = g
                .governance
                .reconcile_slot_ownership(slot_id, actor, evidence_note, op_state)?;
            let reason_label = format!("Reconciled by {} ({})", actor.as_str(), evidence_note.trim());
            let (rec_ops, dec_asg, rel_bres, utasks, uctrl) =
                Self::reconcile_slot_unknown_orchestration_locked(
                    &mut g,
                    slot_id,
                    &ws_snap,
                    &reason_label,
                );
            let now = Utc::now().to_rfc3339();
            let eval = PermissionEvaluation {
                outcome: PermissionOutcome::Allowed,
                required_authority: AuthorityTier::Da3ProductAuthority,
                autonomy_class: AutonomyDecisionClass::ProductAuthorityRequired,
                enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                rule_refs: vec!["GOV-G05".into(), "GOV-G09".into()],
                matched_approval_id: None,
                explanation: format!(
                    "Reconciled {} Uncertain/Suspended workspace ownership hold(s) for '{}' by '{}'. Evidence: {} | Observed workspace: {}",
                    rel.len(),
                    slot_id.display_name(),
                    actor.as_str(),
                    evidence_note.trim(),
                    ws_summary
                ),
                evaluated_at: now,
            };
            let dec = g.record_eval_decision(
                slot_id,
                assigned_role,
                "reconcile_workspace_ownership",
                workspace,
                &eval,
            );
            g.sync_governance_snapshot();
            g.push_event(
                "GOV-RECONCILE",
                slot_id.display_name(),
                format!(
                    "Reconciled {} ownership hold(s) with operator evidence & snapshot ({})",
                    rel.len(),
                    ws_summary
                ),
                "Clear",
            );
            (rel, rec_ops, dec_asg, rel_bres, utasks, uctrl, dec)
        };
        for own in &released {
            self.store.upsert_governance_ownership(own)?;
        }
        for op in &reconciled_ops {
            let _ = self.store.upsert_orchestration_operation(op);
        }
        for asg in &deactivated_assigns {
            let _ = self.store.upsert_orchestration_assignment(asg);
        }
        for r in &released_bres {
            let _ = self.store.upsert_orchestration_budget_reservation(r);
        }
        for t in &updated_tasks {
            let _ = self.store.upsert_orchestrated_task(t);
        }
        if let Some(ctrl) = &updated_ctrl {
            let _ = self.store.save_orchestration_control(ctrl);
        }
        self.persist_slot(slot_id, workspace);
        let _ = self.store.append_governance_decision(&dec);
        let _ = self.store.append_journal(
            slot_id.id_str(),
            "GOV-RECONCILE",
            &format!(
                "Reconciled ownership hold(s): {} | Snapshot: {}",
                evidence_note.trim(),
                ws_summary
            ),
        );
        self.emit();
        Ok(released)
    }

    /// Explicit, operator-initiated recovery (`DEF-P5-04`, zero auto-replay):
    /// Transitions a reconciled `OperationState::Interrupted` (`stop_confirmed == true`) operation
    /// back to `OperationState::Queued` on the **same `operation_id`** so the next dispatch creates
    /// a fresh `ExecutionAttempt`, only when zero unresolved `Unknown` or `Uncertain`/`Suspended`
    /// ownership holds remain.
    pub fn requeue_interrupted_operation(&self, task_id: &str) -> Result<RuntimeOperation, String> {
        let (target_tid, target_op_id, prev_op, prev_task, prev_ctrl, op_rec, task_rec, ctrl_rec) = {
            let mut g = self.inner.lock().unwrap();
            let target_tid = if task_id.trim().is_empty() {
                g.orchestration.control.active_task_id.clone()
            } else {
                task_id.to_string()
            };
            let Some(prev_task) = g.orchestration.task(&target_tid).cloned() else {
                return Err(format!("Task '{}' not found.", target_tid));
            };
            if g.orchestration.operations.iter().any(|o| {
                o.state == OperationState::Unknown
                    || (o.state == OperationState::Interrupting && !o.stop_confirmed)
            }) {
                return Err(
                    "Cannot re-queue while unresolved Unknown or unconfirmed Interrupting operations exist; reconcile first."
                        .into(),
                );
            }
            if SlotId::ALL
                .iter()
                .any(|&s| g.governance.has_reconcilable_ownership_for_slot(s))
            {
                return Err(
                    "Cannot re-queue while Uncertain or Suspended workspace ownership holds remain; reconcile first."
                        .into(),
                );
            }
            let target_op_id = {
                let mut candidates: Vec<&RuntimeOperation> = g
                    .orchestration
                    .operations
                    .iter()
                    .filter(|o| {
                        o.task_id == target_tid
                            && o.state == OperationState::Interrupted
                            && o.stop_confirmed
                    })
                    .collect();
                candidates.sort_by_key(|o| o.sequence_order);
                candidates.first().map(|o| o.operation_id.clone())
            }
            .ok_or_else(|| {
                format!(
                    "Task '{}' has no reconciled Interrupted operation eligible for Re-queue.",
                    target_tid
                )
            })?;
            let prev_op = g.orchestration.operation(&target_op_id).cloned().unwrap();
            let prev_ctrl = g.orchestration.control.clone();

            let now = Utc::now().to_rfc3339();
            let op_rec = {
                let op = g.orchestration.operation_mut(&target_op_id).unwrap();
                op.state = OperationState::Queued;
                op.waiting_reason = None;
                op.blocker_reason.clear();
                op.updated_at = now.clone();
                op.clone()
            };
            let has_completed_prior = g
                .orchestration
                .operations
                .iter()
                .any(|o| o.task_id == target_tid && o.state == OperationState::Completed);
            let task_rec = {
                let task = g.orchestration.task_mut(&target_tid).unwrap();
                task.state = if has_completed_prior {
                    TaskState::InProgress
                } else {
                    TaskState::Ready
                };
                task.blocker_reason.clear();
                task.updated_at = now.clone();
                task.clone()
            };
            if g.orchestration.control.control_state == OrchestrationControlState::Cancelled
                && !g.orchestration.control.manual_pause_active
            {
                g.orchestration.control.control_state = OrchestrationControlState::Idle;
            }
            g.orchestration.control.last_feedback = format!(
                "Re-queued reconciled {} ({}) on same operation_id — click Step Next or Start to dispatch a new attempt.",
                op_rec.operation_id,
                op_rec.kind.short_label()
            );
            g.orchestration.control.updated_at = now.clone();
            let ctrl_rec = g.orchestration.control.clone();
            g.sync_orchestration_snapshot();
            (target_tid, target_op_id, prev_op, prev_task, prev_ctrl, op_rec, task_rec, ctrl_rec)
        };
        if let Err(err) = self
            .store
            .persist_requeue_or_retry_atomic(&op_rec, &task_rec, &ctrl_rec, None)
        {
            let mut g = self.inner.lock().unwrap();
            if let Some(op) = g.orchestration.operation_mut(&target_op_id) {
                *op = prev_op;
            }
            if let Some(t) = g.orchestration.task_mut(&target_tid) {
                *t = prev_task;
            }
            g.orchestration.control = prev_ctrl;
            g.sync_orchestration_snapshot();
            return Err(err);
        }
        {
            let mut g = self.inner.lock().unwrap();
            g.push_event(
                "ORCH-REQUEUE",
                op_rec.slot_id.display_name(),
                format!(
                    "Operator explicitly re-queued reconciled {} ({}) on same operation_id.",
                    op_rec.operation_id,
                    op_rec.kind.short_label()
                ),
                "Queued",
            );
        }
        self.sync_task_bridge_docs(&task_rec.task_id);
        self.emit();
        Ok(op_rec)
    }

    /// Explicit, self-service recovery for a halted operation (`Failed | Interrupted | Blocked | Cancelled`)
    /// on the **same `operation_id`** while preserving 100% of completed predecessor steps (`Stage 3.3 §2.2`):
    /// - Rejects if any slot or orchestrated turn is currently active (`Global Sequential Execution Lock`).
    /// - Rejects if any unresolved `Unknown`, unconfirmed `Interrupting`, or `Uncertain`/`Suspended`
    ///   workspace ownership hold exists (`"Cần đối soát trước khi chạy lại"`).
    /// - Rejects if `task.reassessment_required && !task.reassessment_completed` (never bypasses 2-failure Reassessment Gate).
    /// - Verifies `op.stop_confirmed == true` and all `op.depends_on_ops` are `OperationState::Completed`.
    /// - Checks `implementation_revision` shared budget when `op.kind == OperationKind::ReviseImplementation`
    ///   (never resets consumed `5/5/3/3/2` shared budgets).
    #[cfg(test)]
    pub fn retry_recoverable_operation(
        &self,
        task_id: &str,
        specific_op_id: Option<&str>,
    ) -> Result<RuntimeOperation, String> {
        self.orch_ctx()
            .retry_recoverable_operation(task_id, specific_op_id)
    }

    /// Re-queues a halted operation via `retry_recoverable_operation` and, when not manually paused,
    /// immediately dispatches according to `control.execution_mode` (`Stage 3.3 §2.2`):
    /// - `ReviewOnly` (`APM01`): leaves re-queued in `Queued` without dispatching write ops.
    /// - `SelectedTaskExecution` | `BoundedAutonomousExecution`: calls `start_orchestration(workspace)`.
    /// - `ManualTaskExecution`: calls `step_next_orchestration(workspace)`.
    #[allow(dead_code)]
    pub fn retry_and_dispatch_recoverable_operation(
        &self,
        task_id: &str,
        specific_op_id: Option<&str>,
        workspace: &str,
    ) -> Result<String, String> {
        self.orch_ctx()
            .retry_and_dispatch_recoverable_operation(task_id, specific_op_id, workspace)
    }

    /// Checks whether ALL `task.target_paths` currently exist on disk inside `task.workspace_path`
    /// and are non-empty files (or directories containing at least one hashed non-empty file) (`Stage 3.6 §2.3.3`).
    #[cfg(test)]
    pub fn can_accept_existing_target_files_for_active_task(&self) -> bool {
        let (ws, targets, is_impl_halted) = {
            let g = self.inner.lock().unwrap();
            let tid = g.orchestration.control.active_task_id.clone();
            if tid.is_empty() {
                return false;
            }
            let Some(task) = g.orchestration.task(&tid) else {
                return false;
            };
            if task.reassessment_required && !task.reassessment_completed {
                return false;
            }
            if g.any_slot_turn_active().is_some()
                || g.orchestration.control.active_execution_op_id.is_some()
            {
                return false;
            }
            let mut ops: Vec<&RuntimeOperation> = g
                .orchestration
                .operations
                .iter()
                .filter(|o| o.task_id == tid)
                .collect();
            ops.sort_by_key(|o| o.sequence_order);
            let head_ok = ops.iter().find(|cand| {
                cand.stop_confirmed
                    && matches!(
                        cand.state,
                        OperationState::Blocked
                            | OperationState::Failed
                            | OperationState::Interrupted
                            | OperationState::Cancelled
                    )
                    && cand.depends_on_ops.iter().all(|dep| {
                        g.orchestration
                            .operation(dep)
                            .is_some_and(|p| p.state == OperationState::Completed)
                    })
            });
            let is_impl = head_ok.is_some_and(|op| {
                matches!(
                    op.kind,
                    OperationKind::ImplementChange | OperationKind::ReviseImplementation
                )
            });
            (
                task.workspace_path.clone(),
                task.target_paths.clone(),
                is_impl,
            )
        };
        if !is_impl_halted || targets.is_empty() {
            return false;
        }
        verify_all_target_files_exist_non_empty(&ws, &targets).is_ok()
    }

    fn locate_active_recoverable_head_op(&self) -> Result<(OrchestratedTask, RuntimeOperation, bool), String> {
        self.locate_active_recoverable_head_op_internal(false)
    }

    fn locate_active_recoverable_head_op_internal(
        &self,
        allow_self_orch_busy: bool,
    ) -> Result<(OrchestratedTask, RuntimeOperation, bool), String> {
        let g = self.inner.lock().unwrap();
        let vi = g.snapshot.app_settings.language.trim() != "en";
        if let Some(busy_slot) = g.any_slot_turn_active() {
            return Err(if vi {
                format!(
                    "Không thể xử lý bước bị chặn khi {} đang thực thi lượt hiện tại.",
                    busy_slot.display_name()
                )
            } else {
                format!(
                    "Cannot resolve blocked step while {} has an active turn running.",
                    busy_slot.display_name()
                )
            });
        }
        let orch_busy = if allow_self_orch_busy {
            g.snapshot.active_operations() > 0
                || g.snapshot.codex_mediating_permission
                || g.snapshot.retry_backoff_in_flight
                || g.orchestration.control.active_execution_op_id.is_some()
                || g.orchestration
                    .operations
                    .iter()
                    .any(|o| o.state.is_in_flight())
        } else {
            g.snapshot.has_any_orchestration_busy()
        };
        if orch_busy {
            return Err(if vi {
                "Không thể xử lý bước dừng khi đang có thẩm định Codex (DA2) hoặc tác vụ nền đang chạy.".into()
            } else {
                "Cannot resolve blocked step while Codex (DA2) arbitration or an orchestration action is currently busy.".into()
            });
        }
        if g.orchestration.operations.iter().any(|o| {
            o.state == OperationState::Unknown
                || (o.state == OperationState::Interrupting && !o.stop_confirmed)
        }) || SlotId::ALL
            .iter()
            .any(|&s| g.governance.has_reconcilable_ownership_for_slot(s))
        {
            return Err(if vi {
                "Cần đối soát trạng thái Unknown / khóa ghi trước khi xử lý bước dừng.".into()
            } else {
                "Reconcile Unknown operations / ownership holds before resolving blocked step.".into()
            });
        }
        let tid = g.orchestration.control.active_task_id.clone();
        let Some(task) = g.orchestration.task(&tid).cloned() else {
            return Err(if vi {
                "Chưa có tác vụ quy trình đang chọn.".into()
            } else {
                "No active workflow task selected.".into()
            });
        };
        if task.reassessment_required && !task.reassessment_completed {
            return Err(if vi {
                format!(
                    "Tác vụ '{}' yêu cầu Ghi nhận tái đánh giá (sau 2 lần thất bại liên tiếp) trước khi tiếp tục.",
                    task.task_id
                )
            } else {
                format!(
                    "Task '{}' requires mandatory Reassessment acknowledgement (2-failure gate) first.",
                    task.task_id
                )
            });
        }
        let mut ops: Vec<&RuntimeOperation> = g
            .orchestration
            .operations
            .iter()
            .filter(|o| o.task_id == task.task_id)
            .collect();
        ops.sort_by_key(|o| o.sequence_order);
        let head = ops
            .into_iter()
            .find(|cand| {
                cand.stop_confirmed
                    && matches!(
                        cand.state,
                        OperationState::Blocked
                            | OperationState::Failed
                            | OperationState::Interrupted
                            | OperationState::Cancelled
                    )
                    && cand.depends_on_ops.iter().all(|dep| {
                        g.orchestration
                            .operation(dep)
                            .is_some_and(|p| p.state == OperationState::Completed)
                    })
            })
            .cloned()
            .ok_or_else(|| {
                if vi {
                    format!(
                        "Tác vụ '{}' không có bước dừng/bị chặn nào cần gỡ.",
                        task.task_id
                    )
                } else {
                    format!("Task '{}' has no halted/blocked head step to resolve.", task.task_id)
                }
            })?;
        Ok((task, head, vi))
    }

    /// Non-blocking UI callback path for Flow B Action 1 (`Stage 4A AUD-01`):
    /// **`🤖 Nhờ Codex Đánh giá & Cấp quyền + Chạy lại`** — validates & latches `codex_mediating_permission = true` +
    /// `Slot 1 · Codex` `Sending` in `< 1ms` and runs `arbitrate_post_block_step_with_codex` on `self.tokio_rt`!
    pub fn spawn_resolve_blocked_step_via_codex_and_rerun<F>(
        &self,
        workspace: String,
        on_done: F,
    ) -> Result<String, String>
    where
        F: FnOnce(Result<String, String>) + Send + 'static,
    {
        let (task, head_op, vi) = self.locate_active_recoverable_head_op()?;
        let (coord_slot, banner_msg, mut pre_cancel_rx) = {
            let mut g = self.inner.lock().unwrap();
            let coord_slot = g.snapshot.active_coordinator_slot();
            let coord_name = coord_slot.display_name();
            let c_slot = g.snapshot.slot(coord_slot);
            #[cfg(not(test))]
            let has_mock = false;
            #[cfg(test)]
            let has_mock = self.test_codex_da2_fn.lock().unwrap().is_some();
            if !has_mock
                && (c_slot.connection_state != SlotConnectionState::Connected
                    || c_slot.operation_state != SlotOperationState::Idle)
            {
                return Err(if vi {
                    format!("{} chưa kết nối hoặc đang bận. Vui lòng kết nối {} trước hoặc dùng nút 'Tôi Cấp quyền & Chạy lại Bước'.", coord_name, coord_name)
                } else {
                    format!("{} is not Connected & Idle. Connect {} first or use 'Grant Scope & Retry'.", coord_name, coord_name)
                });
            }
            if !has_mock
                && coord_slot == SlotId::Codex
                && g.snapshot.codex_quota_exhausted()
            {
                return Err(if vi {
                    "Hạn mức Slot 1 · Codex hiện đã chạm trần. Bạn có thể chuyển Đặc vụ Điều phối chính sang Carbon trong Cài đặt.".into()
                } else {
                    "Slot 1 · Codex quota is exhausted. Switch Primary Coordinator to Carbon in Settings.".into()
                });
            }
            g.clear_auto_da2_postblock_attempts(&head_op.operation_id);
            g.in_turn_da3_escalated_ops.remove(&head_op.operation_id);
            let msg = if vi {
                format!(
                    "⏳ {} (DA2) đang đánh giá bước dừng {} ({}) trong phạm vi dự án (không tốn ngân sách Sửa đổi 5/5)...",
                    coord_name,
                    head_op.operation_id,
                    head_op.slot_id.display_name()
                )
            } else {
                format!(
                    "⏳ {} (DA2) evaluating halted step {} ({}) (zero 5/5 Revision budget burn)...",
                    coord_name,
                    head_op.operation_id,
                    head_op.slot_id.display_name()
                )
            };
            let (pre_cancel_tx, pre_cancel_rx) = oneshot::channel::<()>();
            g.cancels.insert(coord_slot, pre_cancel_tx);
            g.snapshot.codex_mediating_permission = true;
            g.snapshot.codex_mediating_banner_text = msg.clone();
            g.codex_da2_active = true;
            let c_mut = g.snapshot.slot_mut(coord_slot);
            c_mut.operation_state = SlotOperationState::Sending;
            c_mut.current_assignment = format!("{} (DA2) Permission Arbitration", coord_name);
            g.orchestration.control.last_feedback = msg.clone();
            g.sync_orchestration_snapshot();
            (coord_slot, msg, pre_cancel_rx)
        };
        self.emit();

        let ctx = self.orch_ctx();
        let inner = Arc::clone(&self.inner);
        let store = self.store.clone();
        let on_update = Arc::clone(&self.on_update);

        self.tokio_rt.spawn(async move {
            let mut da2_guard = Some(ResetOnDrop::new({
                let inner_g = Arc::clone(&inner);
                let upd_g = Arc::clone(&on_update);
                move || {
                    let snap = {
                        let mut g = inner_g.lock().unwrap();
                        g.codex_da2_active = false;
                        g.snapshot.codex_mediating_permission = false;
                        g.snapshot.codex_mediating_banner_text.clear();
                        g.cancels.remove(&coord_slot);
                        let c_mut = g.snapshot.slot_mut(coord_slot);
                        if matches!(
                            c_mut.operation_state,
                            SlotOperationState::Sending | SlotOperationState::Cancelling
                        ) {
                            c_mut.operation_state = SlotOperationState::Idle;
                        }
                        if c_mut.current_assignment.contains("(DA2)") {
                            c_mut.current_assignment = if coord_slot == SlotId::Codex {
                                "Idle (Chief Supervisor)".into()
                            } else {
                                "Idle".into()
                            };
                        }
                        g.snapshot.clone()
                    };
                    (upd_g)(snap);
                }
            }));

            let res = if pre_cancel_rx.try_recv().is_ok() {
                Err("DA2_CANCELLED_BY_USER: Codex (DA2) arbitration cancelled before start.".into())
            } else {
                tokio::select! {
                    Ok(()) = &mut pre_cancel_rx => {
                        Err("DA2_CANCELLED_BY_USER: Codex (DA2) arbitration cancelled.".into())
                    }
                    r = ctx.arbitrate_post_block_step_with_codex(&task, &head_op, &workspace, false) => r,
                }
            };

            let (snap, ctrl_opt) = {
                let mut g = inner.lock().unwrap();
                g.codex_da2_active = false;
                g.snapshot.codex_mediating_permission = false;
                g.snapshot.codex_mediating_banner_text.clear();
                g.cancels.remove(&SlotId::Codex);
                let c_mut = g.snapshot.slot_mut(SlotId::Codex);
                if matches!(
                    c_mut.operation_state,
                    SlotOperationState::Sending | SlotOperationState::Cancelling
                ) {
                    c_mut.operation_state = SlotOperationState::Idle;
                }
                if c_mut.current_assignment.contains("Codex (DA2)") {
                    c_mut.current_assignment = "Idle (Chief Supervisor)".into();
                }
                let ctrl_opt = match &res {
                    Ok(ok_msg) => {
                        g.orchestration.control.last_feedback = ok_msg.clone();
                        g.orchestration.control.updated_at = Utc::now().to_rfc3339();
                        g.sync_orchestration_snapshot();
                        Some(g.orchestration.control.clone())
                    }
                    Err(err_msg) => {
                        if !err_msg.contains("DA2_CANCELLED_BY_USER") {
                            g.orchestration.control.last_feedback = err_msg.clone();
                            g.orchestration.control.updated_at = Utc::now().to_rfc3339();
                            g.sync_orchestration_snapshot();
                            Some(g.orchestration.control.clone())
                        } else {
                            None
                        }
                    }
                };
                (g.snapshot.clone(), ctrl_opt)
            };
            if let Some(ctrl) = ctrl_opt {
                let _ = store.save_orchestration_control(&ctrl);
            }
            if let Some(mut dg) = da2_guard.take() {
                let _ = dg.0.take();
            }
            (on_update)(snap);
            on_done(res);
        });

        Ok(banner_msg)
    }

    fn try_latch_orch_busy(&self, action_code: &str, feedback_vi: &str, feedback_en: &str) -> Result<bool, String> {
        let mut g = self.inner.lock().unwrap();
        let vi = g.snapshot.app_settings.language.trim() != "en";
        if g.snapshot.has_any_orchestration_busy() {
            return Err(if vi {
                "Đang xử lý thao tác quy trình hiện tại — vui lòng chờ hoàn tất hoặc bấm Hủy.".into()
            } else {
                "An orchestration operation is already in progress — wait for completion or click Cancel.".into()
            });
        }
        g.snapshot.orch_busy_action = action_code.to_string();
        g.orchestration.control.last_feedback = if vi {
            feedback_vi.to_string()
        } else {
            feedback_en.to_string()
        };
        g.sync_orchestration_snapshot();
        drop(g);
        self.emit();
        Ok(vi)
    }

    fn spawn_orch_blocking_job<T, W, D>(
        self: &Arc<Self>,
        action_code: &str,
        feedback_vi: &str,
        feedback_en: &str,
        work: W,
        on_done: D,
    ) -> Result<(), String>
    where
        T: Send + 'static,
        W: FnOnce(&RuntimeManager) -> Result<T, String> + Send + 'static,
        D: FnOnce(Result<T, String>) + Send + 'static,
    {
        let _ = self.try_latch_orch_busy(action_code, feedback_vi, feedback_en)?;
        let rt_clone = Arc::clone(self);
        let inner = Arc::clone(&self.inner);
        let on_update = Arc::clone(&self.on_update);
        self.tokio_rt.spawn(async move {
            let _guard = ResetOnDrop::new({
                let inner_g = Arc::clone(&inner);
                let upd_g = Arc::clone(&on_update);
                move || {
                    let snap = {
                        let mut g = inner_g.lock().unwrap();
                        g.snapshot.orch_busy_action.clear();
                        g.snapshot.clone()
                    };
                    (upd_g)(snap);
                }
            });
            let rt_work = Arc::clone(&rt_clone);
            let res = match tokio::task::spawn_blocking(move || work(&rt_work)).await {
                Ok(r) => r,
                Err(e) => Err(format!("Background worker aborted: {}", e)),
            };
            {
                let mut g = inner.lock().unwrap();
                g.snapshot.orch_busy_action.clear();
                if let Err(ref err) = res {
                    g.orchestration.control.last_feedback = err.clone();
                    g.sync_orchestration_snapshot();
                }
            }
            drop(_guard);
            on_done(res);
        });
        Ok(())
    }

    /// Non-blocking UI wrapper for `on_wf_run_primary` (`Stage 4A AUD-02`).
    pub fn spawn_run_primary_orchestration_async<F>(
        self: &Arc<Self>,
        workspace: String,
        on_done: F,
    ) -> Result<(), String>
    where
        F: FnOnce(Result<String, String>) + Send + 'static,
    {
        self.spawn_orch_blocking_job(
            "dispatching",
            "⏳ Đang kiểm tra cổng điều phối & khởi chạy bước tiếp theo...",
            "⏳ Evaluating handover gates & dispatching next step...",
            move |rt| {
                let snap = rt.snapshot();
                let active_tid = snap.orchestration.control.active_task_id.clone();
                let active_is_done = snap
                    .orchestration
                    .tasks
                    .iter()
                    .find(|t| t.task_id == active_tid)
                    .is_some_and(|t| matches!(t.state, TaskState::Completed | TaskState::Accepted));
                let has_recoverable_head = if active_tid.is_empty() || active_is_done {
                    false
                } else {
                    let mut task_ops: Vec<&RuntimeOperation> = snap
                        .orchestration
                        .operations
                        .iter()
                        .filter(|o| o.task_id == active_tid)
                        .collect();
                    task_ops.sort_by_key(|o| o.sequence_order);
                    let needs_reassessment = snap
                        .orchestration
                        .tasks
                        .iter()
                        .find(|t| t.task_id == active_tid)
                        .is_some_and(|t| t.reassessment_required && !t.reassessment_completed);
                    !needs_reassessment
                        && snap.active_operations() == 0
                        && task_ops.iter().any(|cand| {
                            cand.stop_confirmed
                                && matches!(
                                    cand.state,
                                    OperationState::Failed
                                        | OperationState::Interrupted
                                        | OperationState::Blocked
                                        | OperationState::Cancelled
                                )
                                && cand.depends_on_ops.iter().all(|dep| {
                                    task_ops
                                        .iter()
                                        .find(|p| p.operation_id == *dep)
                                        .is_some_and(|p| p.state == OperationState::Completed)
                                })
                        })
                };
                if has_recoverable_head {
                    rt.orch_ctx()
                        .retry_and_dispatch_recoverable_operation_internal(
                            &active_tid,
                            None,
                            &workspace,
                            true,
                        )
                } else {
                    match snap.orchestration.control.execution_mode {
                        ExecutionMode::SelectedTaskExecution
                        | ExecutionMode::BoundedAutonomousExecution => {
                            rt.orch_ctx().start_orchestration_internal(&workspace, true)
                        }
                        _ => rt
                            .orch_ctx()
                            .step_next_orchestration_internal(&workspace, true),
                    }
                }
            },
            on_done,
        )
    }

    /// Non-blocking UI wrapper for `on_wf_banner_retry_failed` & `on_inspector_retry_selected_step` (`Stage 4A AUD-02`).
    pub fn spawn_retry_recoverable_operation_async<F>(
        self: &Arc<Self>,
        task_id: String,
        specific_op_id: Option<String>,
        workspace: String,
        on_done: F,
    ) -> Result<(), String>
    where
        F: FnOnce(Result<String, String>) + Send + 'static,
    {
        self.spawn_orch_blocking_job(
            "dispatching",
            "⏳ Đang khôi phục & khởi chạy lại bước...",
            "⏳ Re-queueing & dispatching recoverable step...",
            move |rt| {
                rt.orch_ctx()
                    .retry_and_dispatch_recoverable_operation_internal(
                        &task_id,
                        specific_op_id.as_deref(),
                        &workspace,
                        true,
                    )
            },
            on_done,
        )
    }

    /// Non-blocking UI wrapper for `on_wf_user_grant_and_rerun` (`Stage 4A AUD-02`).
    pub fn spawn_user_grant_and_rerun_async<F>(
        self: &Arc<Self>,
        workspace: String,
        on_done: F,
    ) -> Result<(), String>
    where
        F: FnOnce(Result<String, String>) + Send + 'static,
    {
        self.spawn_orch_blocking_job(
            "dispatching",
            "⏳ Đang cấp quyền phạm vi (DA3) & chạy lại bước...",
            "⏳ Granting DA3 task scope & re-dispatching step...",
            move |rt| rt.user_grant_scope_and_rerun_internal(&workspace, true),
            on_done,
        )
    }

    /// Creates (or deduplicates) a `Pending` `modify_task_target_scope` request from either
    /// structured data or explicit authorized user (DA3) file selection on the flowcard.
    /// NEVER scrapes free-form prose reports.
    #[allow(clippy::too_many_arguments)]
    pub fn create_scope_expansion_request(
        &self,
        task_id: &str,
        actor: ApprovalActor,
        add_paths: Vec<String>,
        reason: String,
        source: &str,
        proposer_label: Option<&str>,
        summary: Option<&str>,
        evidence_excerpt: Option<&str>,
        score_badge: Option<&str>,
        next_step_note: Option<&str>,
        source_op_id: Option<&str>,
    ) -> Result<ApprovalRecord, String> {
        let src_norm = source.trim().to_ascii_lowercase();
        if src_norm != "structured_block" && !actor.is_product_authority() {
            return Err(
                "Bị chặn: Chỉ người dùng có thẩm quyền (DA3) mới được tạo đề nghị thêm tệp thủ công trên flowcard."
                    .into(),
            );
        }
        let reason_clean = reason.trim().to_string();
        if reason_clean.is_empty() {
            return Err("Bị chặn: Cần nêu rõ lý do mở rộng phạm vi tệp.".into());
        }

        let (prev_task, prev_gov_snap, updated_task, record, was_reused) = {
            let mut g = self.inner.lock().unwrap();
            let prev_gov_snap = g.governance.snapshot();
            let task_snap = g
                .orchestration
                .task(task_id.trim())
                .cloned()
                .ok_or_else(|| format!("Bị chặn: Không tìm thấy task '{}'.", task_id))?;

            let validated_all =
                validate_scope_expansion_paths(&task_snap.workspace_path, &add_paths)?;
            let existing_norm: Vec<String> = normalize_scope_path_list(&task_snap.target_paths);
            let new_only: Vec<String> = validated_all
                .into_iter()
                .filter(|p| !existing_norm.iter().any(|e| e.eq_ignore_ascii_case(p)))
                .collect();
            if new_only.is_empty() {
                return Err(format!(
                    "Tất cả tệp đề nghị đã nằm trong phạm vi hiện tại của '{}'.",
                    task_snap.task_id
                ));
            }
            let mut sorted_new = new_only.clone();
            sorted_new.sort();

            // Deduplicate if an identical Pending scope-expansion approval already exists for this task.
            if let Some(existing_ap) = prev_gov_snap.approvals.iter().find(|a| {
                if a.action_kind != "modify_task_target_scope"
                    || a.status != ApprovalStatus::Pending
                    || a.task_id != task_snap.task_id
                {
                    return false;
                }
                let mut cur_paths: Vec<String> = a
                    .conditions
                    .iter()
                    .flat_map(|c| c.allowed_path_prefixes.iter().cloned())
                    .map(|p| p.trim().replace('\\', "/"))
                    .collect();
                cur_paths.sort();
                cur_paths.dedup();
                cur_paths == sorted_new
            }) {
                return Ok(existing_ap.clone());
            }

            let codex_gen = g.snapshot.slot(SlotId::Codex).session_generation;
            let proposer = proposer_label
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    if src_norm == "manual_flowcard" {
                        "Người dùng (DA3) · chọn trên flowcard"
                    } else {
                        "Carbon · lượt kiểm chứng tương ứng"
                    }
                })
                .to_string();
            let detected_step = if src_norm == "manual_flowcard" {
                "Bổ sung phạm vi từ flowcard (DA3)".to_string()
            } else {
                "Kiểm chứng độc lập (Carbon)".to_string()
            };
            let evidence_refs: Vec<ScopeEvidenceRef> = new_only
                .iter()
                .map(|p| ScopeEvidenceRef::from_path_and_line(p, None))
                .collect();
            let meta = ScopeExpansionMetadata {
                source: if src_norm.is_empty() {
                    "manual_flowcard".to_string()
                } else {
                    src_norm.clone()
                },
                proposer_label: proposer,
                detected_step_label: detected_step,
                source_op_id: source_op_id
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
                summary: summary
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| reason_clean.clone()),
                passed_summary: String::new(),
                failure_reason: reason_clean.clone(),
                evidence_excerpt: evidence_excerpt
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| reason_clean.clone()),
                evidence_refs,
                candidate_paths: new_only.clone(),
                selection_mode: if src_norm == "workspace_picker" {
                    "workspace_picker".to_string()
                } else if new_only.len() > 1 {
                    "choose_candidates".to_string()
                } else {
                    "prefilled".to_string()
                },
                score_badge: score_badge
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
                next_step_note: next_step_note
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| {
                        format!(
                            "Neon sửa trong phạm vi đã mở rộng (+{} tệp) → Carbon kiểm chứng độc lập → Codex duyệt kỹ thuật.",
                            new_only.len()
                        )
                    }),
                base_paths: task_snap.target_paths.clone(),
                saved_paths: Vec::new(),
                repair_dispatched_op_id: None,
                replaced_stale_op_id: None,
                replaced_stale_reason: None,
            };
            let cond = ApprovalCondition {
                condition_id: "scope-expansion".to_string(),
                description: meta.encode_description(),
                allowed_path_prefixes: new_only.clone(),
                requires_independent_verification: true,
                satisfied: false,
            };
            let rec = g.governance.create_approval_request(
                "modify_task_target_scope",
                SlotId::Codex,
                &task_snap.project_id,
                &task_snap.workspace_path,
                &task_snap.task_id,
                codex_gen,
                ApprovalScope::Task,
                &reason_clean,
                vec![cond],
            );

            let prev_task = task_snap.clone();
            let now = Utc::now().to_rfc3339();
            let updated_task = {
                let t = g.orchestration.task_mut(&task_snap.task_id).unwrap();
                t.state = TaskState::Blocked;
                t.blocker_reason = format!(
                    "Chờ duyệt mở rộng phạm vi (+{} tệp): {}",
                    new_only.len(),
                    reason_clean
                );
                t.updated_at = now;
                t.clone()
            };
            g.sync_governance_snapshot();
            g.sync_orchestration_snapshot();
            g.push_event(
                "GOV-SCOPE-REQ",
                "Flowcard",
                format!(
                    "Yêu cầu mở rộng phạm vi {} (+{} tệp, approval '{}')",
                    updated_task.task_id,
                    new_only.len(),
                    rec.approval_id
                ),
                "Pending",
            );
            (prev_task, prev_gov_snap, updated_task, rec, false)
        };

        if !was_reused {
            if let Err(err) = self
                .store
                .persist_scope_expansion_decision_atomic(Some(&updated_task), &record, false)
            {
                let mut g = self.inner.lock().unwrap();
                if let Some(t) = g.orchestration.task_mut(&prev_task.task_id) {
                    *t = prev_task;
                }
                restore_governance_from_snapshot(&mut g.governance, prev_gov_snap);
                g.sync_governance_snapshot();
                g.sync_orchestration_snapshot();
                drop(g);
                self.emit();
                return Err(err);
            }
            self.emit();
        }
        Ok(record)
    }

    /// Lists valid, non-forbidden, workspace-contained files for `task_id` that are NOT already in
    /// `task.target_paths`, filtered case-insensitively by `query` (for the PC & iPhone Workspace File Picker).
    pub fn list_workspace_candidate_files(
        &self,
        task_id: &str,
        query: &str,
        limit: usize,
    ) -> Result<(Vec<String>, usize), String> {
        let (ws_path_str, existing_paths) = {
            let g = self.inner.lock().unwrap();
            let task = g
                .orchestration
                .task(task_id.trim())
                .ok_or_else(|| format!("Không tìm thấy task '{}'.", task_id))?;
            (
                task.workspace_path.clone(),
                normalize_scope_path_list(&task.target_paths),
            )
        };
        let ws_trim = ws_path_str.trim();
        if ws_trim.is_empty() {
            return Err("Workspace của task không xác định.".into());
        }
        let ws_root = PathBuf::from(ws_trim);
        if !ws_root.exists() || !ws_root.is_dir() {
            return Err(format!("Thư mục workspace '{}' không tồn tại.", ws_trim));
        }
        let ws_canon = std::fs::canonicalize(&ws_root).unwrap_or_else(|_| ws_root.clone());
        let query_lower = query.trim().replace('\\', "/").to_ascii_lowercase();
        let max_limit = limit.clamp(1, 200);
        const MAX_SCAN_DIRS: usize = 600;
        const MAX_COLLECTED: usize = 3000;

        let mut stack: Vec<PathBuf> = vec![ws_root.clone()];
        let mut dirs_scanned = 0usize;
        let mut all_matches: Vec<String> = Vec::new();

        while let Some(dir) = stack.pop() {
            if dirs_scanned >= MAX_SCAN_DIRS || all_matches.len() >= MAX_COLLECTED {
                break;
            }
            dirs_scanned += 1;
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let Ok(meta) = std::fs::symlink_metadata(&path) else {
                    continue;
                };
                if meta.file_type().is_symlink() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().to_string();
                let name_lower = name.to_ascii_lowercase();
                if meta.is_dir() {
                    if matches!(
                        name_lower.as_str(),
                        ".git"
                            | "node_modules"
                            | "target"
                            | "dist"
                            | "build"
                            | ".future"
                            | ".bridge"
                            | ".next"
                            | ".cache"
                            | ".venv"
                            | "venv"
                            | "__pycache__"
                    ) {
                        continue;
                    }
                    stack.push(path);
                } else if meta.is_file() {
                    let Ok(rel) = path.strip_prefix(&ws_root) else {
                        continue;
                    };
                    let rel_str = rel.to_string_lossy().replace('\\', "/");
                    if existing_paths.iter().any(|e| e.eq_ignore_ascii_case(&rel_str)) {
                        continue;
                    }
                    if name_lower == ".env"
                        || name_lower.starts_with(".env.")
                        || name_lower.ends_with(".env")
                        || name_lower == "session.enc"
                        || name_lower.starts_with("bridge-v2.sqlite")
                        || is_protected_da4_path(&rel_str)
                    {
                        continue;
                    }
                    if let Ok(canon) = std::fs::canonicalize(&path) {
                        if !canon.starts_with(&ws_canon) {
                            continue;
                        }
                    }
                    if !query_lower.is_empty() && !rel_str.to_ascii_lowercase().contains(&query_lower) {
                        continue;
                    }
                    all_matches.push(rel_str);
                }
            }
        }

        // Prioritize files in the same directory as existing target_paths first, then alphabetical
        let target_dirs: Vec<String> = existing_paths
            .iter()
            .filter_map(|p| p.rfind('/').map(|i| p[..i].to_ascii_lowercase()))
            .collect();
        all_matches.sort_by(|a, b| {
            let a_near = target_dirs
                .iter()
                .any(|d| a.to_ascii_lowercase().starts_with(&format!("{}/", d)));
            let b_near = target_dirs
                .iter()
                .any(|d| b.to_ascii_lowercase().starts_with(&format!("{}/", d)));
            b_near.cmp(&a_near).then_with(|| a.cmp(b))
        });

        let total = all_matches.len();
        all_matches.truncate(max_limit);
        Ok((all_matches, total))
    }

    /// DA3 approval or rejection for a `modify_task_target_scope` flowcard request.
    /// Thin wrapper preserving backward compatibility for callers without multi-candidate selection
    /// or drift re-confirmation.
    pub fn decide_scope_expansion_approval(
        &self,
        approval_id: &str,
        actor: ApprovalActor,
        approve: bool,
        expected_base_paths: Option<&[String]>,
        decision_note: &str,
        fail_after_task_for_test: bool,
    ) -> Result<ScopeExpansionDecisionResult, String> {
        self.decide_scope_expansion_approval_ex(
            approval_id,
            actor,
            approve,
            expected_base_paths,
            None,
            false,
            decision_note,
            fail_after_task_for_test,
        )
    }

    /// Extended DA3 approval/rejection for `modify_task_target_scope`:
    /// - Enforces `ApprovalActor::is_product_authority()` (DA3 only).
    /// - Supports `selected_add_paths` (for multi-candidate or picker selections).
    /// - Enforces stale-scope protection; when scope drifted while the dialog was open, rejects
    ///   with `STALE_SCOPE` until the user views the updated diff and submits with
    ///   `expected_base_paths == current` + `reconfirmed_after_drift == true`.
    /// - On Approve: updates `task.target_paths` AND approval decision in ONE atomic SQLite
    ///   transaction (`persist_scope_expansion_decision_atomic`), rolls back RAM on failure,
    ///   re-reads saved `target_paths` directly from SQLite, and **NEVER auto-runs/resumes/accepts**.
    #[allow(clippy::too_many_arguments)]
    pub fn decide_scope_expansion_approval_ex(
        &self,
        approval_id: &str,
        actor: ApprovalActor,
        approve: bool,
        expected_base_paths: Option<&[String]>,
        selected_add_paths: Option<&[String]>,
        reconfirmed_after_drift: bool,
        decision_note: &str,
        fail_after_task_for_test: bool,
    ) -> Result<ScopeExpansionDecisionResult, String> {
        if !actor.is_product_authority() {
            return Err(
                "Bị chặn (DA3): Chỉ người dùng (Product Authority) mới có quyền duyệt hoặc từ chối mở rộng phạm vi target_paths."
                    .into(),
            );
        }

        let (prev_task, prev_gov_snap, updated_task, decided_approval, task_id): (
            OrchestratedTask,
            GovernanceSnapshot,
            OrchestratedTask,
            ApprovalRecord,
            String,
        ) = {
            let mut g = self.inner.lock().unwrap();
            let prev_gov_snap = g.governance.snapshot();
            let prev_approval = prev_gov_snap
                .approvals
                .iter()
                .find(|a| a.approval_id == approval_id.trim())
                .cloned()
                .ok_or_else(|| format!("Không tìm thấy yêu cầu mở rộng phạm vi '{}'.", approval_id))?;

            if prev_approval.action_kind != "modify_task_target_scope" {
                return Err(format!(
                    "Yêu cầu '{}' không phải loại modify_task_target_scope.",
                    approval_id
                ));
            }
            if prev_approval.status != ApprovalStatus::Pending {
                return Err(format!(
                    "Yêu cầu '{}' không còn ở trạng thái chờ duyệt (hiện tại: {}).",
                    approval_id,
                    prev_approval.status.label()
                ));
            }
            if g.orchestration.control.active_execution_op_id.is_some()
                || g.orchestration.operations.iter().any(|o| o.state.is_in_flight())
                || g.any_slot_turn_active().is_some()
            {
                return Err(format!(
                    "Bị chặn: Đang có bước quy trình hoặc lượt Agent đang chạy; không thể cập nhật phạm vi của '{}'.",
                    prev_approval.task_id
                ));
            }

            let prev_task = g
                .orchestration
                .task(&prev_approval.task_id)
                .cloned()
                .ok_or_else(|| format!("Không tìm thấy task '{}'.", prev_approval.task_id))?;

            let mut meta = prev_approval
                .conditions
                .iter()
                .find_map(|c| ScopeExpansionMetadata::decode_from_description(&c.description))
                .unwrap_or_default();
            let proposed_add_paths: Vec<String> = prev_approval
                .conditions
                .iter()
                .flat_map(|c| c.allowed_path_prefixes.iter().cloned())
                .map(|p| p.trim().replace('\\', "/"))
                .filter(|p| !p.is_empty())
                .collect();

            if approve {
                // Stale-scope guard:
                // 1) Client-provided `expected_base_paths` MUST ALWAYS match current `target_paths`.
                // 2) Recorded `meta.base_paths` MUST also match current `target_paths` UNLESS the user
                //    explicitly reviewed the updated diff in-dialog and re-confirmed (`reconfirmed_after_drift == true`
                //    with matching `expected_base_paths`).
                let current_norm = normalize_scope_path_list(&prev_task.target_paths);
                let mut cur_sorted = current_norm.clone();
                cur_sorted.sort();
                let check_stale = |exp_raw: &[String], label: &str| -> Result<(), String> {
                    let exp = normalize_scope_path_list(exp_raw);
                    let mut exp_sorted = exp.clone();
                    exp_sorted.sort();
                    if exp_sorted != cur_sorted {
                        return Err(format!(
                            "STALE_SCOPE ({}): Phạm vi hiện tại của '{}' đã thay đổi trong lúc hộp duyệt đang mở. Phạm vi cũ: [{}] | Phạm vi mới nhất: [{}]. Phần chênh lệch đã được cập nhật — vui lòng kiểm tra lại và bấm xác nhận.",
                            label,
                            prev_task.task_id,
                            exp.join(", "),
                            current_norm.join(", ")
                        ));
                    }
                    Ok(())
                };
                if let Some(exp_client) = expected_base_paths {
                    check_stale(exp_client, "hộp thoại")?;
                }
                if !meta.base_paths.is_empty() {
                    let drift_acknowledged =
                        reconfirmed_after_drift && expected_base_paths.is_some();
                    if !drift_acknowledged {
                        check_stale(&meta.base_paths, "yêu cầu gốc")?;
                    } else {
                        meta.base_paths = prev_task.target_paths.clone();
                    }
                }

                let effective_add_raw: Vec<String> = match selected_add_paths {
                    Some(sel) if !sel.is_empty() => sel
                        .iter()
                        .map(|p| split_scope_path_and_line(p).0)
                        .filter(|p| !p.is_empty())
                        .collect(),
                    Some(_) => {
                        return Err(
                            "Bị chặn: Hãy chọn ít nhất 1 tệp cần bổ sung trước khi duyệt.".into(),
                        );
                    }
                    None => proposed_add_paths.clone(),
                };

                let validated_add =
                    validate_scope_expansion_paths(&prev_task.workspace_path, &effective_add_raw)?;

                // Mutate target_paths via existing OrchestrationEngine validator (idle + containment + dedup)
                let mut new_task = g.orchestration.modify_task_target_paths(
                    &prev_task.task_id,
                    &validated_add,
                    &[],
                )?;
                let now = Utc::now().to_rfc3339();
                new_task.state = TaskState::Blocked;
                new_task.technical_accepted = false;
                new_task.user_accepted = false;
                new_task.blocker_reason = format!(
                    "Đã lưu phạm vi · {} tệp. Sẵn sàng chạy bước sửa.",
                    new_task.target_paths.len()
                );
                new_task.updated_at = now;
                if let Some(t_mut) = g.orchestration.task_mut(&prev_task.task_id) {
                    *t_mut = new_task.clone();
                }

                meta.saved_paths = new_task.target_paths.clone();
                let updated_cond = ApprovalCondition {
                    condition_id: "scope-expansion".to_string(),
                    description: meta.encode_description(),
                    allowed_path_prefixes: validated_add,
                    requires_independent_verification: true,
                    satisfied: true,
                };
                let note_str = if decision_note.trim().is_empty() {
                    format!(
                        "DA3 duyệt bổ sung phạm vi ({} tệp); chờ người dùng chủ động bấm Chạy bước sửa.",
                        new_task.target_paths.len()
                    )
                } else {
                    decision_note.trim().to_string()
                };
                let decided = match g.governance.decide_approval(
                    &prev_approval.approval_id,
                    actor,
                    ApprovalStatus::Approved,
                    Some(vec![updated_cond]),
                    &note_str,
                ) {
                    Ok(rec) => rec,
                    Err(e) => {
                        if let Some(t_mut) = g.orchestration.task_mut(&prev_task.task_id) {
                            *t_mut = prev_task;
                        }
                        return Err(e);
                    }
                };
                g.sync_governance_snapshot();
                g.sync_orchestration_snapshot();
                let tid = prev_task.task_id.clone();
                (prev_task, prev_gov_snap, new_task, decided, tid)
            } else {
                let note_str = if decision_note.trim().is_empty() {
                    "DA3 từ chối yêu cầu mở rộng phạm vi từ flowcard.".to_string()
                } else {
                    decision_note.trim().to_string()
                };
                let decided = g.governance.decide_approval(
                    &prev_approval.approval_id,
                    actor,
                    ApprovalStatus::Rejected,
                    None,
                    &note_str,
                )?;
                let mut kept_task = prev_task.clone();
                kept_task.state = TaskState::Blocked;
                kept_task.blocker_reason =
                    "Đã từ chối yêu cầu mở rộng phạm vi — bước vẫn đang chờ bạn xử lý.".to_string();
                kept_task.updated_at = Utc::now().to_rfc3339();
                if let Some(t_mut) = g.orchestration.task_mut(&prev_task.task_id) {
                    *t_mut = kept_task.clone();
                }
                g.sync_governance_snapshot();
                g.sync_orchestration_snapshot();
                let tid = prev_task.task_id.clone();
                (prev_task, prev_gov_snap, kept_task, decided, tid)
            }
        };

        // Persist BOTH `orchestrated_tasks` and `governance_approvals` in ONE atomic SQLite tx!
        if let Err(err) = self.store.persist_scope_expansion_decision_atomic(
            Some(&updated_task),
            &decided_approval,
            fail_after_task_for_test,
        ) {
            // Full RAM rollback on transaction failure
            let mut g = self.inner.lock().unwrap();
            if let Some(t_mut) = g.orchestration.task_mut(&prev_task.task_id) {
                *t_mut = prev_task;
            }
            restore_governance_from_snapshot(&mut g.governance, prev_gov_snap);
            g.sync_governance_snapshot();
            g.sync_orchestration_snapshot();
            drop(g);
            self.emit();
            return Err(err);
        }

        // Re-read saved target_paths directly from SQLite as authoritative post-save proof
        let reloaded_paths = self
            .store
            .load_orchestrated_task_by_id(&task_id)?
            .map(|t| t.target_paths)
            .unwrap_or_else(|| updated_task.target_paths.clone());

        {
            let mut g = self.inner.lock().unwrap();
            if let Some(t_mut) = g.orchestration.task_mut(&task_id) {
                t_mut.target_paths = reloaded_paths.clone();
            }
            let feedback_msg = if approve {
                format!(
                    "Đã lưu mở rộng phạm vi {} ({} tệp). Bấm 'Chạy bước sửa' để chủ động chạy 1 lượt sửa.",
                    task_id,
                    reloaded_paths.len()
                )
            } else {
                format!(
                    "Đã từ chối yêu cầu mở rộng phạm vi của {} — bước vẫn giữ phạm vi cũ ({} tệp).",
                    task_id,
                    reloaded_paths.len()
                )
            };
            g.orchestration.control.last_feedback = feedback_msg.clone();
            g.push_event(
                if approve { "GOV-SCOPE-APPROVED" } else { "GOV-SCOPE-REJECTED" },
                "Product Authority (DA3)",
                feedback_msg,
                if approve { "Approved" } else { "Rejected" },
            );
            g.sync_governance_snapshot();
            g.sync_orchestration_snapshot();
        }
        self.emit();

        let summary = if approve {
            format!(
                "Đã duyệt và lưu phạm vi mới cho {} ({} tệp). Chưa tự động chạy bước sửa.",
                task_id,
                reloaded_paths.len()
            )
        } else {
            format!(
                "Đã từ chối yêu cầu mở rộng phạm vi cho {} (giữ nguyên {} tệp).",
                task_id,
                reloaded_paths.len()
            )
        };

        Ok(ScopeExpansionDecisionResult {
            approval: decided_approval,
            task_id,
            approved: approve,
            saved_target_paths: reloaded_paths,
            summary,
        })
    }

    /// Explicitly dispatches strictly ONE `ReviseImplementation` repair turn after a DA3-approved
    /// scope expansion. Enforces runtime mutex & single-consumption lock so concurrent PC + Mobile
    /// clicks can NEVER dispatch duplicate turns.
    /// - Reuses an existing clean `Queued` `ReviseImplementation` op if no stale prompt/snapshot/attempt exists.
    /// - Cancels and replaces an existing `Queued` op ONLY if stale data is proven (recording reason & keeping history).
    /// - Otherwise enqueues 1 fresh bounded revision cycle (`Neon -> Carbon -> Codex`, DA3 acceptance preserved).
    pub fn run_repair_step_after_scope_expansion(
        &self,
        task_id: &str,
        approval_id: Option<&str>,
        workspace: &str,
        require_live_connection: bool,
        spawn_live_turn: bool,
        caller_holds_busy_latch: bool,
    ) -> Result<RepairStepDispatchResult, String> {
        // Re-read authoritative saved target_paths from SQLite before locking
        let db_task = self
            .store
            .load_orchestrated_task_by_id(task_id.trim())?
            .ok_or_else(|| format!("Không tìm thấy task '{}' trong cơ sở dữ liệu.", task_id))?;

        let (
            target_op_id,
            reused_existing,
            replaced_stale_op_id,
            prev_approval,
            prev_approved_records,
            prev_gov_snap,
            consumed_approvals,
            prev_task,
            updated_task,
            cancelled_stale_ops,
            newly_enqueued_ops,
            saved_paths,
        ) = {
            let mut g = self.inner.lock().unwrap();
            if (!caller_holds_busy_latch && g.snapshot.has_any_orchestration_busy())
                || g.orchestration.control.active_execution_op_id.is_some()
                || g.orchestration.operations.iter().any(|o| o.state.is_in_flight())
                || g.any_slot_turn_active().is_some()
            {
                return Err(
                    "Đang có lượt sửa hoặc thao tác quy trình khác đang chạy — đã chặn chạy trùng."
                        .into(),
                );
            }
            if g.orchestration.control.manual_pause_active
                || g.orchestration.control.control_state.blocks_new_dispatch()
            {
                return Err(format!(
                    "Quy trình đang ở trạng thái '{}' — hãy bấm Tiếp tục trước khi chạy bước sửa.",
                    g.orchestration.control.control_state.label()
                ));
            }
            if OrchestrationEngine::has_pending_scope_expansion_approval(&g.governance, task_id.trim())
            {
                return Err(format!(
                    "Task '{}' vẫn còn yêu cầu mở rộng phạm vi đang chờ duyệt DA3.",
                    task_id
                ));
            }

            // Locate the DA3-approved (and NOT yet consumed) scope-expansion record
            let prev_gov_snap = g.governance.snapshot();
            let ap_idx = prev_gov_snap
                .approvals
                .iter()
                .position(|a| {
                    a.action_kind == "modify_task_target_scope"
                        && a.task_id == task_id.trim()
                        && approval_id
                            .map(|id| a.approval_id == id.trim())
                            .unwrap_or(a.status == ApprovalStatus::Approved)
                })
                .ok_or_else(|| {
                    format!(
                        "Không tìm thấy quyết định DA3 đã duyệt cho mở rộng phạm vi của '{}'.",
                        task_id
                    )
                })?;

            let prev_approval = prev_gov_snap.approvals[ap_idx].clone();
            if prev_approval.status == ApprovalStatus::Consumed {
                return Err(format!(
                    "Lượt sửa cho phạm vi đã duyệt '{}' đã được kích hoạt trước đó (chống chạy trùng).",
                    prev_approval.approval_id
                ));
            }
            if prev_approval.status != ApprovalStatus::Approved {
                return Err(format!(
                    "Yêu cầu mở rộng phạm vi '{}' chưa được DA3 duyệt (trạng thái: {}).",
                    prev_approval.approval_id,
                    prev_approval.status.label()
                ));
            }

            // Ensure RAM target_paths matches authoritative SQLite target_paths BEFORE capturing rollback snapshot
            if let Some(t_mut) = g.orchestration.task_mut(task_id.trim()) {
                t_mut.target_paths = db_task.target_paths.clone();
            }
            let prev_task = g
                .orchestration
                .task(task_id.trim())
                .cloned()
                .ok_or_else(|| format!("Không tìm thấy task '{}'.", task_id))?;

            if prev_task.reassessment_required && !prev_task.reassessment_completed {
                return Err(format!(
                    "Task '{}' đang ở ngưỡng bắt buộc Tái đánh giá (Reassessment) sau {} lượt sửa liên tiếp. Hãy bấm 'Ghi nhận tái đánh giá' trước khi chạy bước sửa.",
                    prev_task.task_id,
                    prev_task.consecutive_revision_failures.max(1)
                ));
            }

            let approved_scope_indices: Vec<usize> = prev_gov_snap
                .approvals
                .iter()
                .enumerate()
                .filter(|(_, a)| {
                    a.action_kind == "modify_task_target_scope"
                        && a.task_id == task_id.trim()
                        && a.status == ApprovalStatus::Approved
                })
                .map(|(i, _)| i)
                .collect();
            let prev_approved_records: Vec<ApprovalRecord> = approved_scope_indices
                .iter()
                .map(|&idx| prev_gov_snap.approvals[idx].clone())
                .collect();

            // Latch busy immediately inside the same mutex acquisition!
            if !caller_holds_busy_latch {
                g.snapshot.orch_busy_action = "dispatching_scope_repair".to_string();
            }

            // Decide clean reuse vs stale replacement vs fresh cycle
            let mut reused_existing = false;
            let mut replaced_stale_op_id: Option<String> = None;
            let mut replaced_stale_reason: Option<String> = None;
            let mut cancelled_stale_ops: Vec<RuntimeOperation> = Vec::new();
            let mut newly_enqueued_ops: Vec<RuntimeOperation> = Vec::new();

            let latest_completed_id = g
                .orchestration
                .operations
                .iter()
                .rev()
                .find(|o| o.task_id == task_id.trim() && o.state == OperationState::Completed)
                .map(|o| o.operation_id.clone())
                .unwrap_or_default();

            let target_op_id = match g
                .orchestration
                .inspect_queued_repair_op_for_scope(task_id.trim())
            {
                QueuedRepairReuseStatus::ReuseClean(op_id) => {
                    reused_existing = true;
                    op_id
                }
                QueuedRepairReuseStatus::ReplaceStale { op_id, reason } => {
                    cancelled_stale_ops = g.orchestration.cancel_stale_queued_repair_chain(
                        task_id.trim(),
                        &op_id,
                        &reason,
                    );
                    replaced_stale_op_id = Some(op_id);
                    replaced_stale_reason = Some(reason);
                    let enq = g
                        .orchestration
                        .enqueue_bounded_revision_cycle(task_id.trim(), &latest_completed_id)?;
                    let first_id = enq
                        .iter()
                        .find(|o| {
                            o.kind == OperationKind::ReviseImplementation
                                && o.state == OperationState::Queued
                        })
                        .map(|o| o.operation_id.clone())
                        .ok_or_else(|| "Không tạo được bước sửa mới trong hàng đợi.".to_string())?;
                    newly_enqueued_ops = enq;
                    first_id
                }
                QueuedRepairReuseStatus::NeedsNewCycle => {
                    let enq = g
                        .orchestration
                        .enqueue_bounded_revision_cycle(task_id.trim(), &latest_completed_id)?;
                    let first_id = enq
                        .iter()
                        .find(|o| {
                            o.kind == OperationKind::ReviseImplementation
                                && o.state == OperationState::Queued
                        })
                        .map(|o| o.operation_id.clone())
                        .ok_or_else(|| "Không tạo được bước sửa mới trong hàng đợi.".to_string())?;
                    newly_enqueued_ops = enq;
                    first_id
                }
            };

            // Mark approval as Consumed BEFORE releasing lock so concurrent PC/Mobile click is rejected
            let mut meta = prev_approval
                .conditions
                .iter()
                .find_map(|c| ScopeExpansionMetadata::decode_from_description(&c.description))
                .unwrap_or_default();
            meta.saved_paths = db_task.target_paths.clone();
            meta.repair_dispatched_op_id = Some(target_op_id.clone());
            if replaced_stale_op_id.is_some() {
                meta.replaced_stale_op_id = replaced_stale_op_id.clone();
                meta.replaced_stale_reason = replaced_stale_reason.clone();
            }
            let mut next_gov_snap = prev_gov_snap.clone();
            let mut consumed_approvals: Vec<ApprovalRecord> = Vec::new();
            let primary_ap_mut = &mut next_gov_snap.approvals[ap_idx];
            primary_ap_mut.status = ApprovalStatus::Consumed;
            if let Some(cond) = primary_ap_mut.conditions.first_mut() {
                cond.description = meta.encode_description();
            }
            consumed_approvals.push(primary_ap_mut.clone());
            for idx in approved_scope_indices {
                if idx == ap_idx {
                    continue;
                }
                let ap_other = &mut next_gov_snap.approvals[idx];
                let mut other_meta = ap_other
                    .conditions
                    .iter()
                    .find_map(|c| ScopeExpansionMetadata::decode_from_description(&c.description))
                    .unwrap_or_default();
                other_meta.saved_paths = db_task.target_paths.clone();
                other_meta.repair_dispatched_op_id = Some(target_op_id.clone());
                ap_other.status = ApprovalStatus::Consumed;
                if let Some(cond) = ap_other.conditions.first_mut() {
                    cond.description = other_meta.encode_description();
                }
                consumed_approvals.push(ap_other.clone());
            }
            restore_governance_from_snapshot(&mut g.governance, next_gov_snap);

            // Unblock task strictly for this 1 repair turn; DA3 acceptance remains false!
            let updated_task = {
                let t_mut = g.orchestration.task_mut(task_id.trim()).unwrap();
                t_mut.state = TaskState::InProgress;
                t_mut.blocker_reason.clear();
                t_mut.technical_accepted = false;
                t_mut.user_accepted = false;
                t_mut.verified_digest_json.clear();
                t_mut.updated_at = Utc::now().to_rfc3339();
                t_mut.clone()
            };
            g.orchestration.control.active_task_id = updated_task.task_id.clone();
            g.sync_governance_snapshot();
            g.sync_orchestration_snapshot();
            (
                target_op_id,
                reused_existing,
                replaced_stale_op_id,
                prev_approval,
                prev_approved_records,
                prev_gov_snap,
                consumed_approvals,
                prev_task,
                updated_task,
                cancelled_stale_ops,
                newly_enqueued_ops,
                db_task.target_paths.clone(),
            )
        };

        // Persist queue mutations + consumed approval before dispatch
        for op in &cancelled_stale_ops {
            let _ = self.store.upsert_orchestration_operation(op);
        }
        for op in &newly_enqueued_ops {
            let _ = self.store.upsert_orchestration_operation(op);
        }
        let _ = self
            .store
            .persist_scope_expansion_decisions_batch_atomic(
                Some(&updated_task),
                &consumed_approvals,
                false,
            );

        // Execute full atomic dispatch critical section (HG-01..HG-07, PAM packet verification, ExclusiveWriter on 2 files)
        let dispatch_res = self.orch_ctx().dispatch_orchestrated_operation_atomic(
            &target_op_id,
            require_live_connection,
            false,
        );
        match dispatch_res {
            Ok(handle) => {
                if !caller_holds_busy_latch {
                    let mut g = self.inner.lock().unwrap();
                    if g.snapshot.orch_busy_action == "dispatching_scope_repair" {
                        g.snapshot.orch_busy_action.clear();
                    }
                    g.orchestration.control.last_feedback = format!(
                        "Đã khởi chạy 1 lượt sửa {} ({} tệp) trên {}.",
                        handle.operation_id,
                        saved_paths.len(),
                        handle.slot_id.display_name()
                    );
                    g.sync_orchestration_snapshot();
                }
                if spawn_live_turn {
                    self.orch_ctx()
                        .spawn_live_orchestrated_turn(handle.clone(), workspace.to_string());
                } else {
                    self.emit();
                }
                Ok(RepairStepDispatchResult {
                    task_id: task_id.trim().to_string(),
                    operation_id: handle.operation_id.clone(),
                    reused_existing_queued: reused_existing,
                    replaced_stale_op_id,
                    target_paths: saved_paths.clone(),
                    summary: format!(
                        "Đã khởi chạy 1 lượt sửa {} cho {} với {} tệp trong phạm vi.",
                        handle.operation_id,
                        task_id.trim(),
                        saved_paths.len()
                    ),
                })
            }
            Err(err) => {
                // Roll back Consumed -> Approved & task state so user can resolve gate blocker and retry cleanly!
                {
                    let mut g = self.inner.lock().unwrap();
                    if !caller_holds_busy_latch
                        && g.snapshot.orch_busy_action == "dispatching_scope_repair"
                    {
                        g.snapshot.orch_busy_action.clear();
                    }
                    restore_governance_from_snapshot(&mut g.governance, prev_gov_snap);
                    if let Some(t_mut) = g.orchestration.task_mut(&prev_task.task_id) {
                        *t_mut = prev_task.clone();
                    }
                    g.orchestration.control.last_feedback = err.clone();
                    g.sync_governance_snapshot();
                    g.sync_orchestration_snapshot();
                }
                let rollback_records = if prev_approved_records.is_empty() {
                    vec![prev_approval]
                } else {
                    prev_approved_records
                };
                let _ = self.store.persist_scope_expansion_decisions_batch_atomic(
                    Some(&prev_task),
                    &rollback_records,
                    false,
                );
                self.emit();
                Err(err)
            }
        }
    }

    /// Non-blocking UI wrapper for explicit `Chạy bước sửa` after DA3 scope expansion.
    pub fn spawn_run_repair_step_after_scope_async<F>(
        self: &Arc<Self>,
        task_id: String,
        approval_id: Option<String>,
        workspace: String,
        on_done: F,
    ) -> Result<(), String>
    where
        F: FnOnce(Result<RepairStepDispatchResult, String>) + Send + 'static,
    {
        self.spawn_orch_blocking_job(
            "dispatching_scope_repair",
            "⏳ Đang kiểm tra phạm vi mới và khởi chạy 1 lượt sửa...",
            "⏳ Verifying expanded scope and dispatching 1 repair turn...",
            move |rt| {
                rt.run_repair_step_after_scope_expansion(
                    &task_id,
                    approval_id.as_deref(),
                    &workspace,
                    true,
                    true,
                    true,
                )
            },
            on_done,
        )
    }

    /// Non-blocking UI wrapper for `on_wf_accept_existing_and_verify` (`Stage 4A AUD-02`, `AUD-04`).
    pub fn spawn_accept_existing_and_verify_async<F>(
        self: &Arc<Self>,
        workspace: String,
        on_done: F,
    ) -> Result<(), String>
    where
        F: FnOnce(Result<String, String>) + Send + 'static,
    {
        self.spawn_orch_blocking_job(
            "accepting_existing",
            "⏳ Đang kiểm tra SHA-256 tệp hiện có & chuyển sang Kiểm chứng...",
            "⏳ Verifying existing target SHA-256 digests & advancing to Verification...",
            move |rt| rt.accept_existing_target_files_internal(&workspace, true),
            on_done,
        )
    }

    /// Non-blocking UI wrapper for `on_wf_fast_accept_verified` (`Stage 4A AUD-04`).
    pub fn spawn_fast_accept_verified_async<F>(
        self: &Arc<Self>,
        task_id: String,
        on_done: F,
    ) -> Result<(), String>
    where
        F: FnOnce(Result<OrchestratedTask, String>) + Send + 'static,
    {
        self.spawn_orch_blocking_job(
            "fast_accepting",
            "⏳ Đang kiểm tra SHA-256 & chốt nghiệm thu nhanh (DA3)...",
            "⏳ Computing verified SHA-256 digests & completing DA3 Fast-Accept...",
            move |rt| rt.accept_verified_work_and_skip_queued_revision(&task_id),
            on_done,
        )
    }

    /// Non-blocking UI wrapper replacing legacy counter-reset Reassessment with real
    /// Section 6 proactive Codex diagnosis & structured proposal before any retry.
    pub fn spawn_reassess_task_async<F>(
        self: &Arc<Self>,
        task_id: String,
        _workspace: String,
        on_done: F,
    ) -> Result<(), String>
    where
        F: FnOnce(Result<(OrchestratedTask, Option<String>), String>) + Send + 'static,
    {
        self.spawn_orch_blocking_job(
            "dispatching",
            "⏳ Codex đang phân loại nguyên nhân và lập đề xuất xử lý...",
            "⏳ Codex is diagnosing root cause and building structured proposal...",
            move |rt| {
                let (task, stage_id, step_id, blocker_ctx) = {
                    let g = rt.inner.lock().unwrap();
                    let t = g
                        .orchestration
                        .task(&task_id)
                        .cloned()
                        .ok_or_else(|| format!("Không tìm thấy tác vụ '{}'.", task_id))?;
                    let sid = g
                        .orchestration
                        .operations
                        .iter()
                        .filter(|o| o.task_id == task_id)
                        .last()
                        .map(|o| o.operation_id.clone())
                        .unwrap_or_else(|| "step-active".to_string());
                    let stg = format!("STG-{}-01", task_id);
                    let ctx = t.blocker_reason.clone();
                    (t, stg, sid, ctx)
                };
                let prop = rt.v31_diagnose_and_propose(
                    &task_id,
                    &stage_id,
                    &step_id,
                    &blocker_ctx,
                    None,
                    Vec::new(),
                    Vec::new(),
                )?;
                let summary = format!(
                    "Codex đã phân loại '{}': {}",
                    prop.category.label_vi(),
                    prop.recommended_option
                );
                Ok((task, Some(summary)))
            },
            on_done,
        )
    }

    /// Explicitly binds uploaded chat image IDs to a task (and its sibling group steps) for E2E forwarding.
    pub fn bind_task_image_ids(
        &self,
        task_id: &str,
        workspace_path: &str,
        image_ids: &[String],
    ) -> usize {
        if image_ids.is_empty() {
            return 0;
        }
        let mut resolved = Vec::new();
        for id in image_ids {
            if let Ok(att) =
                crate::runtime::chat_images::resolve_chat_image_in_workspace(workspace_path, id)
            {
                if !resolved
                    .iter()
                    .any(|x: &crate::runtime::chat_images::ChatImageAttachment| x.image_id == att.image_id)
                {
                    resolved.push(att);
                }
            }
        }
        if resolved.is_empty() {
            return 0;
        }
        let count = resolved.len();
        {
            let mut g = self.inner.lock().unwrap();
            let group_ids: Vec<String> = {
                let proj_refs: Vec<&OrchestratedTask> = g
                    .orchestration
                    .tasks
                    .iter()
                    .filter(|t| !t.blocker_reason.starts_with("[SUPERSEDED_REPLAN]"))
                    .collect();
                if let Some(anc) = proj_refs.iter().copied().find(|t| t.task_id == task_id) {
                    crate::mobile_sync::dto::collect_viewed_plan_tasks(&proj_refs, anc, false)
                        .into_iter()
                        .map(|t| t.task_id.clone())
                        .collect()
                } else {
                    vec![task_id.to_string()]
                }
            };
            for gid in &group_ids {
                v4_router::bind_task_attachments_locked(&mut g, &self.store, gid, &resolved);
            }
            g.sync_v4_snapshot();
        }
        self.emit();
        count
    }

    /// Non-blocking UI wrapper for `on_approve_plan_and_start` & `on_create_plan_only` (`Stage 4A AUD-05`).
    pub fn spawn_approve_or_create_plan_async<F>(
        self: &Arc<Self>,
        proposal: WorkflowPlanProposal,
        project_id: String,
        workspace_path: String,
        preauthorize_write: bool,
        start_immediately: bool,
        on_done: F,
    ) -> Result<(), String>
    where
        F: FnOnce(Result<(OrchestratedTask, Vec<RuntimeOperation>, Option<String>), String>)
            + Send
            + 'static,
    {
        let plan_uid = proposal.plan_uid.clone();
        {
            let mut g = self.inner.lock().unwrap();
            let vi = g.snapshot.app_settings.language.trim() != "en";
            if g.snapshot.approving_plan_uids.contains(&plan_uid)
                || g.snapshot.has_any_orchestration_busy()
            {
                return Err(if vi {
                    "Đang khởi tạo hoặc thực thi quy trình — vui lòng chờ hoàn tất.".into()
                } else {
                    "A workflow plan or operation is already in progress — please wait.".into()
                });
            }
            g.snapshot.approving_plan_uids.insert(plan_uid.clone());
            g.snapshot.orch_busy_action = "approving_plan".into();
        }
        self.emit();

        let rt_clone = Arc::clone(self);
        let inner = Arc::clone(&self.inner);
        let on_update = Arc::clone(&self.on_update);
        self.tokio_rt.spawn(async move {
            let p_uid_guard = plan_uid.clone();
            let _guard = ResetOnDrop::new({
                let inner_g = Arc::clone(&inner);
                let upd_g = Arc::clone(&on_update);
                move || {
                    let snap = {
                        let mut g = inner_g.lock().unwrap();
                        g.snapshot.approving_plan_uids.remove(&p_uid_guard);
                        if g.snapshot.orch_busy_action == "approving_plan" {
                            g.snapshot.orch_busy_action.clear();
                        }
                        g.snapshot.clone()
                    };
                    (upd_g)(snap);
                }
            });
            let rt_work = Arc::clone(&rt_clone);
            let res = match tokio::task::spawn_blocking(move || {
                rt_work.create_task_from_plan_proposal_internal(
                    &proposal,
                    &project_id,
                    &workspace_path,
                    preauthorize_write,
                    start_immediately,
                    true,
                )
            })
            .await
            {
                Ok(r) => r,
                Err(e) => Err(format!("Plan creation worker aborted: {}", e)),
            };
            if let Ok((ref task, ref ops, _)) = res {
                let _ = rt_clone.v31_record_initial_plan_metadata(
                    &task.task_id,
                    &task.title,
                    ops.iter().map(|o| o.operation_id.clone()).collect(),
                );
            }
            {
                let mut g = inner.lock().unwrap();
                g.snapshot.approving_plan_uids.remove(&plan_uid);
                if g.snapshot.orch_busy_action == "approving_plan" {
                    g.snapshot.orch_busy_action.clear();
                }
            }
            drop(_guard);
            on_done(res);
        });
        Ok(())
    }

    /// Non-blocking UI wrapper for `on_acknowledge_unknown` (`Stage 4A AUD-02`).
    pub fn spawn_acknowledge_unknown_async(self: &Arc<Self>, slot_id: SlotId, workspace: String) {
        let _ = self.spawn_orch_blocking_job(
            "reconciling",
            "⏳ Đang đối soát trạng thái thư mục dự án...",
            "⏳ Reconciling workspace snapshot & unknown operation...",
            move |rt| {
                rt.acknowledge_unknown_operation(slot_id, &workspace);
                Ok(())
            },
            |_| {},
        );
    }

    /// Non-blocking UI wrapper for `on_gov_reconcile_ownership` (`Stage 4A AUD-02`).
    pub fn spawn_reconcile_ownership_async<F>(
        self: &Arc<Self>,
        slot_id: SlotId,
        note: String,
        workspace: String,
        on_done: F,
    ) -> Result<(), String>
    where
        F: FnOnce(Result<usize, String>) + Send + 'static,
    {
        self.spawn_orch_blocking_job(
            "reconciling",
            "⏳ Đang đối soát khóa ghi không gian làm việc...",
            "⏳ Reconciling workspace write ownership...",
            move |rt| {
                rt.reconcile_workspace_ownership(
                    slot_id,
                    ApprovalActor::ProductAuthorityUi,
                    &note,
                    &workspace,
                )
                .map(|r| r.len())
            },
            on_done,
        )
    }

    /// Non-blocking UI wrapper for `on_sync_bridge_docs`, `on_cleanup_finished_tasks`, and `on_confirm_add_project` (`Stage 4A AUD-05`, `AUD-27`).
    pub fn spawn_settings_blocking_job<T, W, D>(
        self: &Arc<Self>,
        action_code: &str,
        work: W,
        on_done: D,
    ) -> Result<(), String>
    where
        T: Send + 'static,
        W: FnOnce(&RuntimeManager) -> Result<T, String> + Send + 'static,
        D: FnOnce(Result<T, String>) + Send + 'static,
    {
        {
            let mut g = self.inner.lock().unwrap();
            let vi = g.snapshot.app_settings.language.trim() != "en";
            if !g.snapshot.settings_busy_action.is_empty()
                || g.snapshot.has_any_orchestration_busy()
            {
                return Err(if vi {
                    "Hệ thống đang xử lý tác vụ nền — vui lòng chờ hoàn tất.".into()
                } else {
                    "A background action is currently running — please wait.".into()
                });
            }
            g.snapshot.settings_busy_action = action_code.to_string();
        }
        self.emit();

        let rt_clone = Arc::clone(self);
        let inner = Arc::clone(&self.inner);
        let on_update = Arc::clone(&self.on_update);
        self.tokio_rt.spawn(async move {
            let _guard = ResetOnDrop::new({
                let inner_g = Arc::clone(&inner);
                let upd_g = Arc::clone(&on_update);
                move || {
                    let snap = {
                        let mut g = inner_g.lock().unwrap();
                        g.snapshot.settings_busy_action.clear();
                        g.snapshot.clone()
                    };
                    (upd_g)(snap);
                }
            });
            let rt_work = Arc::clone(&rt_clone);
            let res = match tokio::task::spawn_blocking(move || work(&rt_work)).await {
                Ok(r) => r,
                Err(e) => Err(format!("Settings worker aborted: {}", e)),
            };
            {
                let mut g = inner.lock().unwrap();
                g.snapshot.settings_busy_action.clear();
            }
            drop(_guard);
            on_done(res);
        });
        Ok(())
    }
    #[allow(dead_code)]
    pub fn resolve_blocked_step_via_codex_and_rerun(&self, workspace: &str) -> Result<String, String> {
        let (task, head_op, _vi) = self.locate_active_recoverable_head_op()?;
        {
            let mut g = self.inner.lock().unwrap();
            g.clear_auto_da2_postblock_attempts(&head_op.operation_id);
            g.in_turn_da3_escalated_ops.remove(&head_op.operation_id);
        }
        let ctx = self.orch_ctx();
        let ws = workspace.to_string();
        self.tokio_rt.block_on(async move {
            ctx.arbitrate_post_block_step_with_codex(&task, &head_op, &ws, false)
                .await
        })
    }

    /// Flow B Action 2 (`Stage 3.6 §2.3.3`):
    /// **`✓ Tôi Cấp quyền & Chạy lại Bước`** (`user_grant_scope_and_rerun_blocked_step` — `DA3` Direct Override).
    #[allow(dead_code)]
    pub fn user_grant_scope_and_rerun_blocked_step(&self, workspace: &str) -> Result<String, String> {
        self.user_grant_scope_and_rerun_internal(workspace, false)
    }

    fn user_grant_scope_and_rerun_internal(
        &self,
        workspace: &str,
        allow_self_orch_busy: bool,
    ) -> Result<String, String> {
        let (task, head_op, vi) =
            self.locate_active_recoverable_head_op_internal(allow_self_orch_busy)?;
        {
            let mut g = self.inner.lock().unwrap();
            g.clear_auto_da2_postblock_attempts(&head_op.operation_id);
            g.in_turn_da3_escalated_ops.remove(&head_op.operation_id);
        }
        self.orch_ctx().ensure_codex_or_user_task_write_grant(
            &task,
            head_op.slot_id,
            ApprovalActor::ProductAuthorityUi,
            "Explicitly granted by Product Authority (DA3) on blocked step resolution",
        )?;

        // Stage 4B (`AUD-09`): Extract recorded blocked requests and `dyn_arc` quickly, drop `self.inner.lock()`,
        // and compute 16 MB disk SHA-256 hashes & DA4 checks with ZERO mutexes held!
        let (recorded, dyn_arc) = {
            let mut g = self.inner.lock().unwrap();
            let rec = g
                .snapshot
                .blocked_tool_requests
                .remove(&head_op.operation_id)
                .unwrap_or_default();
            let arc = g.dynamic_grants_for_task(&task.task_id);
            (rec, arc)
        };

        let mut verified_extra_paths: Vec<String> = Vec::new();
        let mut verified_delete_paths: Vec<String> = Vec::new();
        let mut verified_cmd_grants: Vec<ApprovedCommandGrant> = Vec::new();
        for req in &recorded {
            if req.hard_da4 {
                continue;
            }
            if check_hard_da4_prohibition(
                &task.workspace_path,
                &req.extracted_paths,
                &req.command_line,
                &req.cwd,
                vi,
            )
            .is_some()
            {
                continue;
            }
            if req.action_class == "delete_workspace_file" {
                for p in &req.extracted_paths {
                    let full = if Path::new(p).is_absolute() {
                        PathBuf::from(p)
                    } else {
                        Path::new(&task.workspace_path).join(p)
                    };
                    if !is_protected_da4_path(p)
                        && !full.is_dir()
                        && crate::governance::paths_within_workspace(
                            &task.workspace_path,
                            std::slice::from_ref(p),
                        )
                        && !verified_delete_paths.contains(p)
                    {
                        verified_delete_paths.push(p.clone());
                    }
                }
                continue;
            }
            for p in &req.extracted_paths {
                if !is_protected_da4_path(p)
                    && crate::governance::paths_within_workspace(
                        &task.workspace_path,
                        std::slice::from_ref(p),
                    )
                    && !verified_extra_paths.contains(p)
                {
                    verified_extra_paths.push(p.clone());
                }
            }
            if !req.command_line.trim().is_empty() {
                let norm = normalize_command_fingerprint(&req.command_line);
                if !norm.is_empty()
                    && !verified_cmd_grants
                        .iter()
                        .any(|x| x.normalized_command == norm)
                {
                    let hashes = compute_referenced_workspace_file_sha256(
                        &task.workspace_path,
                        &req.extracted_paths,
                        &req.command_line,
                    );
                    verified_cmd_grants.push(ApprovedCommandGrant {
                        normalized_command: norm,
                        referenced_file_sha256: hashes,
                        consume_once: false,
                        granted_by: "Product Authority DA3".into(),
                    });
                }
            }
        }

        if !verified_delete_paths.is_empty() {
            crate::adapters::agy::backup_workspace_files_to_bridge_trash(
                &task.workspace_path,
                &task.task_id,
                &verified_delete_paths,
            )?;
        }

        if !verified_extra_paths.is_empty()
            || !verified_delete_paths.is_empty()
            || !verified_cmd_grants.is_empty()
        {
            if let Ok(mut dg) = dyn_arc.lock() {
                for p in &verified_extra_paths {
                    if !dg.extra_approved_write_paths.contains(p) {
                        dg.extra_approved_write_paths.push(p.clone());
                    }
                }
                for p in &verified_delete_paths {
                    if !dg.approved_delete_paths.contains(p) {
                        dg.approved_delete_paths.push(p.clone());
                    }
                }
                for cg in verified_cmd_grants {
                    if !dg
                        .approved_command_patterns
                        .iter()
                        .any(|x| x.normalized_command == cg.normalized_command)
                    {
                        dg.approved_command_patterns.push(cg);
                    }
                }
            }
        }
        if !verified_delete_paths.is_empty() {
            let updated_task = {
                let mut g = self.inner.lock().unwrap();
                let cloned_opt = if let Some(t) = g.orchestration.task_mut(&task.task_id) {
                    let mut changed = false;
                    for p in &verified_delete_paths {
                        if !t.target_paths.iter().any(|e| e == p) {
                            t.target_paths.push(p.clone());
                            changed = true;
                        }
                    }
                    if changed {
                        t.updated_at = Utc::now().to_rfc3339();
                        Some(t.clone())
                    } else {
                        None
                    }
                } else {
                    None
                };
                if cloned_opt.is_some() {
                    g.sync_orchestration_snapshot();
                }
                cloned_opt
            };
            if let Some(t) = updated_task {
                let _ = self.store.upsert_orchestrated_task(&t);
            }
        }

        let decided_pending: Vec<ApprovalRecord> = {
            let mut g = self.inner.lock().unwrap();
            let pending_ids: Vec<String> = g
                .snapshot
                .governance
                .approvals
                .iter()
                .filter(|a| {
                    a.status == ApprovalStatus::Pending
                        && a.task_id == task.task_id
                        && a.target_slot_id == head_op.slot_id.id_str()
                })
                .map(|a| a.approval_id.clone())
                .collect();
            let mut approved_list = Vec::new();
            for aid in pending_ids {
                if let Ok(rec) = g.governance.decide_approval(
                    &aid,
                    ApprovalActor::ProductAuthorityUi,
                    ApprovalStatus::Approved,
                    None,
                    "Approved by Product Authority (Grant & Rerun)",
                ) {
                    approved_list.push(rec);
                }
            }
            if !approved_list.is_empty() {
                g.sync_governance_snapshot();
            }
            approved_list
        };
        for ap in &decided_pending {
            let _ = self.store.upsert_governance_approval(ap);
        }

        let eff_ws = if workspace.trim().is_empty() {
            task.workspace_path.as_str()
        } else {
            workspace
        };
        let dispatch_msg = self
            .orch_ctx()
            .retry_and_dispatch_recoverable_operation_internal(
                &task.task_id,
                Some(&head_op.operation_id),
                eff_ws,
                allow_self_orch_busy,
            )?;
        Ok(if vi {
            format!(
                "✓ Đã cấp quyền phạm vi tác vụ (DA3) cho {} và chạy lại {} ({}).",
                head_op.slot_id.display_name(),
                head_op.operation_id,
                dispatch_msg
            )
        } else {
            format!(
                "✓ Granted DA3 task scope to {} and re-dispatched {} ({}).",
                head_op.slot_id.display_name(),
                head_op.operation_id,
                dispatch_msg
            )
        })
    }

    /// Flow B Action 3 (`Stage 3.6 §2.3.3`):
    /// **`↷ Giữ tệp hiện có & Chuyển sang Kiểm chứng`** (`accept_existing_target_files_and_proceed` — `DA3` `NO_CHANGE` Acceptance).
    #[allow(dead_code)]
    pub fn accept_existing_target_files_and_proceed(&self, workspace: &str) -> Result<String, String> {
        self.accept_existing_target_files_internal(workspace, false)
    }

    fn accept_existing_target_files_internal(
        &self,
        workspace: &str,
        allow_self_orch_busy: bool,
    ) -> Result<String, String> {
        let (task, head_op, vi) =
            self.locate_active_recoverable_head_op_internal(allow_self_orch_busy)?;
        {
            let mut g = self.inner.lock().unwrap();
            g.clear_auto_da2_postblock_attempts(&head_op.operation_id);
            g.in_turn_da3_escalated_ops.remove(&head_op.operation_id);
        }
        let provenance = if vi {
            format!(
                "[DA3 · Giữ nguyên tệp hiện có trên đĩa & chuyển sang Kiểm chứng] Người dùng xác nhận tệp mục tiêu ({}) đã tồn tại đầy đủ trên đĩa.",
                task.target_paths.join(", ")
            )
        } else {
            format!(
                "[DA3 · Keep Existing Target Files & Proceed to Verification] Product Authority confirmed target file(s) ({}) satisfy scope on disk.",
                task.target_paths.join(", ")
            )
        };
        self.orch_ctx()
            .complete_halted_implement_step_as_no_change_internal(
                &task.task_id,
                &head_op.operation_id,
                ApprovalActor::ProductAuthorityUi,
                &provenance,
                workspace,
                allow_self_orch_busy,
            )
    }

    /// Updates and persists a slot's actual assigned logical role (`DEF-P4-03`, `DEF-P4-05`).
    /// Never modifies model identity; revokes stale approvals on role transition to prevent permission inheritance.
    pub fn set_slot_assigned_role(
        &self,
        slot_id: SlotId,
        new_role: AgentRole,
        workspace: &str,
    ) -> Result<AgentRole, String> {
        let (revoked, released, dec) = {
            let mut g = self.inner.lock().unwrap();
            let (prev_role, op_state, session_id, session_gen, is_connected) = {
                let s = g.snapshot.slot(slot_id);
                (
                    s.assigned_role,
                    s.operation_state,
                    s.selected_session_id.clone(),
                    s.session_generation,
                    s.connection_state == SlotConnectionState::Connected,
                )
            };
            let req = EvaluationRequest {
                acting_slot: slot_id,
                assigned_role: prev_role,
                action: GovernanceAction::AssignSlotRole {
                    target_role: new_role,
                },
                project_id: "bridge-v2".into(),
                workspace_path: workspace.to_string(),
                task_id: String::new(),
                session_id,
                session_generation: session_gen,
                slot_operation_state: op_state,
                is_slot_connected: is_connected,
                vcp_evidence: None,
                has_independent_verification_evidence: false,
                has_active_orchestrated_assignment: g.orchestration.slot_has_active_assignment(slot_id),
            };
            let eval = g.governance.evaluate(&req);
            let dec = g.record_eval_decision(
                slot_id,
                new_role,
                req.action.action_kind(),
                workspace,
                &eval,
            );
            if op_state.blocks_mutation() {
                drop(g);
                let _ = self.store.append_governance_decision(&dec);
                return Err(format!(
                    "Cannot change {} assigned role while operation state is {}.",
                    slot_id.display_name(),
                    op_state.as_label()
                ));
            }
            if eval.outcome != PermissionOutcome::Allowed {
                drop(g);
                let _ = self.store.append_governance_decision(&dec);
                return Err(eval.explanation);
            }

            let role_changed = prev_role != new_role;
            let mut revoked = Vec::new();
            let mut released = Vec::new();
            if role_changed {
                g.snapshot.slot_mut(slot_id).assigned_role = new_role;
                // Prevent stale permission inheritance across role transitions!
                revoked = g.governance.revoke_slot_approvals(
                    slot_id,
                    &format!(
                        "Revoked automatically on role transition '{}' -> '{}' (no stale permission inheritance).",
                        prev_role.label(),
                        new_role.label()
                    ),
                );
                if new_role.is_read_only_role() || slot_id == SlotId::Flexible {
                    released = g.governance.release_slot_ownerships(slot_id);
                }
                g.sync_governance_snapshot();
                g.push_event(
                    "ROLE-SET",
                    slot_id.display_name(),
                    format!(
                        "Assigned role changed: {} -> {} ({} approval(s) revoked)",
                        prev_role.label(),
                        new_role.label(),
                        revoked.len()
                    ),
                    "Updated",
                );
            }
            (revoked, released, dec)
        };
        for ap in &revoked {
            let _ = self.store.upsert_governance_approval(ap);
        }
        for own in &released {
            let _ = self.store.upsert_governance_ownership(own);
        }
        let _ = self.store.append_governance_decision(&dec);
        self.persist_slot(slot_id, workspace);
        // V3.1 P0-05: Mark any running Orchestrator recovery session for this slot as Interrupted (keep lock until confirmed stopped)
        let interrupted_rs: Vec<String> = {
            let g = self.inner.lock().unwrap();
            let slot_name = slot_id.display_name().to_lowercase();
            g.snapshot
                .v31
                .recovery_sessions
                .iter()
                .filter(|r| {
                    r.status == "running"
                        && r.orchestrator_agent.to_lowercase().contains(&slot_name)
                })
                .map(|r| r.recovery_session_id.clone())
                .collect()
        };
        for rs_id in interrupted_rs {
            self.v31_mark_recovery_interrupted(workspace, &rs_id);
        }
        self.emit();
        Ok(new_role)
    }

    /// Updates a slot's requested model; if AGY slot is currently connected & idle, applies & verifies immediately via ACP.
    pub fn set_slot_model(
        &self,
        slot_id: SlotId,
        model_id: String,
        workspace: &str,
    ) -> Result<(), String> {
        let (provider, is_connected, clean_model, decision_rec) = {
            let mut g = self.inner.lock().unwrap();
            let m = model_id.trim().to_string();
            let (req, assigned_role) = {
                let s = g.snapshot.slot(slot_id);
                let role = s.assigned_role;
                (
                    EvaluationRequest {
                        acting_slot: slot_id,
                        assigned_role: role,
                        action: GovernanceAction::ChangeSlotModel {
                            requested_model: m.clone(),
                            user_initiated: true,
                        },
                        project_id: "bridge-v2".into(),
                        workspace_path: workspace.to_string(),
                        task_id: String::new(),
                        session_id: s.selected_session_id.clone(),
                        session_generation: s.session_generation,
                        slot_operation_state: s.operation_state,
                        is_slot_connected: s.connection_state == SlotConnectionState::Connected,
                        vcp_evidence: None,
                        has_independent_verification_evidence: false,
                        has_active_orchestrated_assignment: g.orchestration.slot_has_active_assignment(slot_id),
                    },
                    role,
                )
            };
            let eval = g.governance.evaluate(&req);
            let dec = g.record_eval_decision(
                slot_id,
                assigned_role,
                req.action.action_kind(),
                workspace,
                &eval,
            );
            if eval.outcome != PermissionOutcome::Allowed {
                drop(g);
                let _ = self.store.append_governance_decision(&dec);
                return Err(eval.explanation);
            }
            let cur_op_state = g.snapshot.slot(slot_id).operation_state;
            if cur_op_state.blocks_mutation() {
                let st_label = cur_op_state.as_label();
                drop(g);
                let _ = self.store.append_governance_decision(&dec);
                return Err(format!(
                    "Cannot change {} model while operation state is {}.",
                    slot_id.display_name(),
                    st_label
                ));
            }
            if !slot_id.allows_model(&m) {
                drop(g);
                let _ = self.store.append_governance_decision(&dec);
                return Err(format!(
                    "{} is a fixed Agent Slot restricted to '{}'; cannot assign '{}'.",
                    slot_id.display_name(),
                    slot_id.expected_fixed_model().unwrap_or("its approved model"),
                    m
                ));
            }
            let s = g.snapshot.slot_mut(slot_id);
            s.requested_model = m.clone();
            s.config_warning = None;
            (
                s.provider,
                s.connection_state == SlotConnectionState::Connected,
                m,
                dec,
            )
        };
        let _ = self.store.append_governance_decision(&decision_rec);
        self.persist_slot(slot_id, workspace);
        // V3.1 P0-05: Mark any running Orchestrator recovery session for this slot as Interrupted (keep lock until confirmed stopped)
        let interrupted_rs: Vec<String> = {
            let g = self.inner.lock().unwrap();
            let slot_name = slot_id.display_name().to_lowercase();
            g.snapshot
                .v31
                .recovery_sessions
                .iter()
                .filter(|r| {
                    r.status == "running"
                        && r.orchestrator_agent.to_lowercase().contains(&slot_name)
                })
                .map(|r| r.recovery_session_id.clone())
                .collect()
        };
        for rs_id in interrupted_rs {
            self.v31_mark_recovery_interrupted(workspace, &rs_id);
        }
        self.emit();

        if is_connected && provider == ProviderKind::Agy && !clean_model.is_empty() {
            let inner = Arc::clone(&self.inner);
            let handle_slot = Arc::clone(self.handles.get(&slot_id).expect("fixed 5 slots"));
            let on_update = Arc::clone(&self.on_update);
            let store = self.store.clone();
            let ws = workspace.to_string();

            self.tokio_rt.spawn(async move {
                let mut guard = handle_slot.lock().await;
                if let Some(SlotHandle::Agy(conn)) = guard.as_mut() {
                    let res = conn.apply_model(&clean_model).await;
                    let model_obs = conn.model_observed().map(ToString::to_string);
                    let eff_obs = conn.effort_observed().map(ToString::to_string);
                    let avail_eff = conn.available_efforts().to_vec();
                    let (snap, rec) = {
                        let mut g = inner.lock().unwrap();
                        let s = g.snapshot.slot_mut(slot_id);
                        s.observed_model = model_obs;
                        s.observed_effort = eff_obs;
                        s.available_efforts = avail_eff;
                        match res {
                            Ok(applied) => {
                                s.config_warning = None;
                                let rec = s.to_persisted(&ws);
                                g.push_event(
                                    "MODEL-SET",
                                    slot_id.display_name(),
                                    format!("Verified AGY model '{}'", applied),
                                    "Verified",
                                );
                                (g.snapshot.clone(), rec)
                            }
                            Err(warn) => {
                                s.config_warning = Some(warn.clone());
                                let rec = s.to_persisted(&ws);
                                g.push_event("MODEL-WARN", slot_id.display_name(), warn, "Warning");
                                (g.snapshot.clone(), rec)
                            }
                        }
                    };
                    let _ = store.upsert_slot(&rec);
                    (on_update)(snap);
                }
            });
        }
        Ok(())
    }

    /// Updates a slot's requested effort; if AGY slot is connected & idle, applies & verifies immediately via ACP.
    pub fn set_slot_effort(
        &self,
        slot_id: SlotId,
        effort: String,
        workspace: &str,
    ) -> Result<(), String> {
        let (provider, is_connected, clean_effort, decision_rec) = {
            let mut g = self.inner.lock().unwrap();
            let e = effort.trim().to_ascii_lowercase();
            let (req, assigned_role) = {
                let s = g.snapshot.slot(slot_id);
                let role = s.assigned_role;
                (
                    EvaluationRequest {
                        acting_slot: slot_id,
                        assigned_role: role,
                        action: GovernanceAction::ChangeSlotEffort {
                            requested_effort: e.clone(),
                            user_initiated: true,
                        },
                        project_id: "bridge-v2".into(),
                        workspace_path: workspace.to_string(),
                        task_id: String::new(),
                        session_id: s.selected_session_id.clone(),
                        session_generation: s.session_generation,
                        slot_operation_state: s.operation_state,
                        is_slot_connected: s.connection_state == SlotConnectionState::Connected,
                        vcp_evidence: None,
                        has_independent_verification_evidence: false,
                        has_active_orchestrated_assignment: g.orchestration.slot_has_active_assignment(slot_id),
                    },
                    role,
                )
            };
            let eval = g.governance.evaluate(&req);
            let dec = g.record_eval_decision(
                slot_id,
                assigned_role,
                req.action.action_kind(),
                workspace,
                &eval,
            );
            if eval.outcome != PermissionOutcome::Allowed {
                drop(g);
                let _ = self.store.append_governance_decision(&dec);
                return Err(eval.explanation);
            }
            let cur_op_state = g.snapshot.slot(slot_id).operation_state;
            if cur_op_state.blocks_mutation() {
                let st_label = cur_op_state.as_label();
                drop(g);
                let _ = self.store.append_governance_decision(&dec);
                return Err(format!(
                    "Cannot change {} effort while operation state is {}.",
                    slot_id.display_name(),
                    st_label
                ));
            }
            let s = g.snapshot.slot_mut(slot_id);
            s.requested_effort = e.clone();
            s.config_warning = None;
            (
                s.provider,
                s.connection_state == SlotConnectionState::Connected,
                e,
                dec,
            )
        };
        let _ = self.store.append_governance_decision(&decision_rec);
        self.persist_slot(slot_id, workspace);
        // V3.1 P0-05: Mark any running Orchestrator recovery session for this slot as Interrupted (keep lock until confirmed stopped)
        let interrupted_rs: Vec<String> = {
            let g = self.inner.lock().unwrap();
            let slot_name = slot_id.display_name().to_lowercase();
            g.snapshot
                .v31
                .recovery_sessions
                .iter()
                .filter(|r| {
                    r.status == "running"
                        && r.orchestrator_agent.to_lowercase().contains(&slot_name)
                })
                .map(|r| r.recovery_session_id.clone())
                .collect()
        };
        for rs_id in interrupted_rs {
            self.v31_mark_recovery_interrupted(workspace, &rs_id);
        }
        self.emit();

        if is_connected && provider == ProviderKind::Agy && !clean_effort.is_empty() {
            let inner = Arc::clone(&self.inner);
            let handle_slot = Arc::clone(self.handles.get(&slot_id).expect("fixed 5 slots"));
            let on_update = Arc::clone(&self.on_update);
            let store = self.store.clone();
            let ws = workspace.to_string();

            self.tokio_rt.spawn(async move {
                let mut guard = handle_slot.lock().await;
                if let Some(SlotHandle::Agy(conn)) = guard.as_mut() {
                    let res = conn.apply_effort(&clean_effort).await;
                    let eff_obs = conn.effort_observed().map(ToString::to_string);
                    let avail_eff = conn.available_efforts().to_vec();
                    let (snap, rec) = {
                        let mut g = inner.lock().unwrap();
                        let s = g.snapshot.slot_mut(slot_id);
                        s.observed_effort = eff_obs;
                        s.available_efforts = avail_eff;
                        match res {
                            Ok(applied) => {
                                s.config_warning = None;
                                let rec = s.to_persisted(&ws);
                                g.push_event(
                                    "EFFORT-SET",
                                    slot_id.display_name(),
                                    format!("Verified AGY effort '{}'", applied),
                                    "Verified",
                                );
                                (g.snapshot.clone(), rec)
                            }
                            Err(warn) => {
                                s.config_warning = Some(warn.clone());
                                let rec = s.to_persisted(&ws);
                                g.push_event("EFFORT-WARN", slot_id.display_name(), warn, "Warning");
                                (g.snapshot.clone(), rec)
                            }
                        }
                    };
                    let _ = store.upsert_slot(&rec);
                    (on_update)(snap);
                }
            });
        }
        Ok(())
    }

    pub fn cancel_active_turn(&self, slot_id: SlotId) {
        let mut g = self.inner.lock().unwrap();
        if let Some(tx) = g.cancels.remove(&slot_id) {
            let _ = tx.send(());
            g.snapshot.slot_mut(slot_id).operation_state = SlotOperationState::Cancelling;
            g.push_event(
                "CANCEL-REQ",
                slot_id.display_name(),
                "Requested native turn cancellation (awaiting terminal confirmation)",
                "Cancelling",
            );
            drop(g);
            self.emit();
        }
    }

    /// Sends one non-blocking turn on a connected Agent Slot, persisting dispatch intent & user message first.
    /// Direct manual chat is checked by GovernanceEngine (never acquires source-write ownership).
    pub fn send_message(
        &self,
        slot_id: SlotId,
        prompt: String,
        workspace: &str,
    ) -> Result<(), String> {
        let ddh = self.direct_dispatch_handles();
        dispatch_direct_turn_with_handles(ddh, slot_id, prompt, None, workspace, false, None)
    }

    /// Sends one non-blocking direct turn while keeping the persisted/displayed `"you"` message
    /// clean (`visible_prompt`) and dispatching `wire_prompt` to the live adapter (`Codex` / `Agy`).
    pub fn send_message_with_wire_prompt_and_ctx(
        &self,
        slot_id: SlotId,
        visible_prompt: String,
        wire_prompt: String,
        workspace: &str,
        ctx_meta: Option<crate::runtime::v31_ops::DirectTurnContextMeta>,
    ) -> Result<(), String> {
        let ddh = self.direct_dispatch_handles();
        dispatch_direct_turn_with_handles(
            ddh,
            slot_id,
            visible_prompt,
            Some(wire_prompt),
            workspace,
            false,
            ctx_meta,
        )
    }

    /// Sends a user message from Interaction (`Kênh Chung` or `Codex` channel):
    /// - V3.1 Decision 2.1: `"Gọi agent con trực tiếp"` (`call_subagent == true`) is unconditionally rejected.
    /// - Plain `"exchange"` chat dispatches raw prompt untouched (zero auto workflow creation).
    pub fn send_group_interaction_message(
        &self,
        _is_group_chat: bool,
        call_subagent: bool,
        ask_plan_instruction: Option<String>,
        raw_prompt: String,
        workspace: &str,
    ) -> Result<(), String> {
        if call_subagent {
            return Err(
                "Tính năng 'Gọi agent con trực tiếp' đã bị loại bỏ theo V3.1. Vui lòng trao đổi tại Kênh chung — Codex."
                    .into(),
            );
        }
        let coord_slot = self.inner.lock().unwrap().snapshot.active_coordinator_slot();
        if let Some(plan_prompt) = ask_plan_instruction {
            return self.send_message(coord_slot, plan_prompt, workspace);
        }
        self.send_message(coord_slot, raw_prompt, workspace)
    }

    fn direct_dispatch_handles(&self) -> DirectDispatchHandles {
        DirectDispatchHandles {
            tokio_handle: self.tokio_rt.handle().clone(),
            store: self.store.clone(),
            inner: Arc::clone(&self.inner),
            handles: self.handles.clone(),
            on_update: Arc::clone(&self.on_update),
            quota_refresh_lock: Arc::clone(&self.quota_refresh_lock),
            #[cfg(test)]
            test_live_turn_fn: Arc::clone(&self.test_live_turn_fn),
        }
    }
}

#[derive(Clone)]
struct DirectDispatchHandles {
    tokio_handle: tokio::runtime::Handle,
    store: StateStore,
    inner: Arc<TrackedRuntimeMutex>,
    handles: HashMap<SlotId, Arc<AsyncMutex<Option<SlotHandle>>>>,
    on_update: SnapshotCallback,
    quota_refresh_lock: Arc<AtomicBool>,
    #[cfg(test)]
    test_live_turn_fn: Arc<Mutex<Option<TestLiveTurnFn>>>,
}

fn dispatch_direct_turn_with_handles(
    ddh: DirectDispatchHandles,
    slot_id: SlotId,
    prompt: String,
    wire_prompt_override: Option<String>,
    workspace: &str,
    mark_codex_delegation: bool,
    ctx_meta: Option<crate::runtime::v31_ops::DirectTurnContextMeta>,
) -> Result<(), String> {
    // Pre-seed `next_conversation_seq` outside `inner.lock()` only if this `(provider, session_id)` has not been cached in RAM yet (`Stage 4B AUD-08`).
    let pre_seq_seed = {
        let need_lookup = {
            let g = ddh.inner.lock().unwrap();
            let s = g.snapshot.slot(slot_id);
            let key = (s.provider.as_str().to_string(), s.active_session_id.clone());
            if s.active_session_id.is_empty() || g.next_seq_by_session.contains_key(&key) {
                None
            } else {
                Some(key)
            }
        };
        need_lookup.and_then(|(prov, sid)| ddh.store.next_conversation_seq(&prov, &sid).ok())
    };
    let (ctx, persisted_slot_before, snap_before) = {
        let mut g = ddh.inner.lock().unwrap();
        let vi = g
            .snapshot
            .app_settings
            .language
            .trim()
            .eq_ignore_ascii_case("vi");

            // Fix 3 (`I §15`, `II.12 RT-R31`, `VIII.6 AAH-R49`): Global Sequential Execution Lock
            // Block Direct Manual Chat whenever an orchestrated operation is in-flight OR another slot has an active turn!
            if let Some(ref active_op_id) = g.orchestration.control.active_execution_op_id {
                let owner_name = g
                    .orchestration
                    .control
                    .active_execution_owner_slot
                    .map(|s| s.display_name())
                    .unwrap_or("Agent");
                return Err(if vi {
                    format!(
                        "Khóa Thực thi Tuần tự Toàn cục (RT-R31): Bước quy trình '{}' đang chạy trên {}. Chỉ một Agent được thực thi tại một thời điểm — vui lòng chờ hoàn tất hoặc nhấn Tạm dừng / Hủy trước.",
                        active_op_id, owner_name
                    )
                } else {
                    format!(
                        "Global Sequential Execution Lock (RT-R31): Orchestrated step '{}' is actively running on {}. Only one agent may execute at a time — wait for completion or Pause/Cancel first.",
                        active_op_id, owner_name
                    )
                });
            }
            if let Some(inflight_op) = g
                .orchestration
                .operations
                .iter()
                .find(|o| o.state.is_in_flight())
            {
                return Err(if vi {
                    format!(
                        "Khóa Thực thi Tuần tự Toàn cục (RT-R31): Bước '{}' trên {} đang thực thi ({}). Vui lòng chờ hoàn tất hoặc Tạm dừng / Hủy trước.",
                        inflight_op.operation_id,
                        inflight_op.slot_id.display_name(),
                        inflight_op.state.label()
                    )
                } else {
                    format!(
                        "Global Sequential Execution Lock (RT-R31): Step '{}' on {} is currently in-flight ({}). Wait for completion or Pause/Cancel first.",
                        inflight_op.operation_id,
                        inflight_op.slot_id.display_name(),
                        inflight_op.state.label()
                    )
                });
            }
            if g.snapshot.codex_mediating_permission
                || !g.snapshot.orch_busy_action.is_empty()
                || g.snapshot.retry_backoff_in_flight
            {
                return Err(if vi {
                    "Khóa Thực thi Tuần tự Toàn cục (RT-R31): Hệ thống đang thực hiện thẩm định quyền Codex (DA2) hoặc chuyển bước quy trình. Vui lòng chờ hoàn tất hoặc nhấn Hủy trước.".into()
                } else {
                    "Global Sequential Execution Lock (RT-R31): Codex (DA2) permission arbitration or an orchestration action is currently in progress. Wait for completion or Cancel first.".into()
                });
            }
            if let Some(other_busy) = SlotId::ALL.into_iter().find(|&other| {
                other != slot_id
                    && matches!(
                        g.snapshot.slot(other).operation_state,
                        SlotOperationState::Sending | SlotOperationState::Cancelling
                    )
            }) {
                return Err(if vi {
                    format!(
                        "Khóa Thực thi Tuần tự Toàn cục (RT-R31): {} hiện đang có lượt phản hồi đang chạy. Chỉ một Agent được thực thi tại một thời điểm — vui lòng chờ {} hoàn tất hoặc Hủy lượt trước.",
                        other_busy.display_name(),
                        other_busy.display_name()
                    )
                } else {
                    format!(
                        "Global Sequential Execution Lock (RT-R31): {} currently has an active turn in progress. Only one agent may execute at a time — wait for {} to finish or Cancel first.",
                        other_busy.display_name(),
                        other_busy.display_name()
                    )
                });
            }

            let gov_req = {
                let s = g.snapshot.slot(slot_id);
                EvaluationRequest {
                    acting_slot: slot_id,
                    assigned_role: AgentRole::ManualChat,
                    action: GovernanceAction::DirectManualChat,
                    project_id: "bridge-v2".into(),
                    workspace_path: workspace.to_string(),
                    task_id: String::new(),
                    session_id: s.active_session_id.clone(),
                    session_generation: s.session_generation,
                    slot_operation_state: s.operation_state,
                    is_slot_connected: s.connection_state == SlotConnectionState::Connected,
                    vcp_evidence: None,
                    has_independent_verification_evidence: false,
                    has_active_orchestrated_assignment: g.orchestration.slot_has_active_assignment(slot_id),
                }
            };
            let eval = g.governance.evaluate(&gov_req);
            if eval.outcome != PermissionOutcome::Allowed {
                return Err(eval.explanation);
            }
            let mut ctx = g.try_begin_turn(slot_id, &prompt, pre_seq_seed)?;
            if let Some(ref cm) = ctx_meta {
                if !cm.images.is_empty() {
                    let ids: Vec<String> = cm.images.iter().map(|i| i.image_id.clone()).collect();
                    ctx.user_record.meta =
                        crate::runtime::chat_images::append_chat_images_to_meta(
                            &ctx.user_record.meta,
                            &ids,
                        );
                    let user_uid_match = ctx.user_record.message_uid.clone();
                    if let Some(lm) = g
                        .snapshot
                        .slot_mut(slot_id)
                        .messages
                        .iter_mut()
                        .find(|m| m.message_uid == user_uid_match)
                    {
                        lm.meta = ctx.user_record.meta.clone();
                    }
                }
            }
            if mark_codex_delegation && slot_id == SlotId::Codex {
                g.delegation_pending_ops.insert(ctx.op_id.clone());
            }
            let persisted = g.snapshot.slot(slot_id).to_persisted(workspace);
            let snap = g.snapshot.clone();
            (ctx, persisted, snap)
        };
        let BeginTurnContext {
            assistant_id: msg_id,
            assistant_created_ms,
            assistant_uid,
            assistant_seq,
            op_id,
            session_id: dispatched_session_id,
            generation: dispatched_generation,
            prompt_clean,
            cancel_rx,
            provider,
            user_record,
        } = ctx;

        // Persist durable dispatch intent & submitted user message BEFORE external runtime dispatch
        let _ = ddh.store.upsert_slot(&persisted_slot_before);
        let _ = ddh.store.upsert_conversation_message(&user_record);
        let _ = ddh.store.append_journal(
            slot_id.id_str(),
            "DISPATCH-INTENT",
            &format!(
                "op={} provider={} session={}",
                op_id,
                provider.as_str(),
                short_id(&dispatched_session_id)
            ),
        );
        (ddh.on_update)(snap_before);

        let inner = Arc::clone(&ddh.inner);
        let handle_slot = Arc::clone(ddh.handles.get(&slot_id).expect("fixed 6 slots"));
        let store = ddh.store.clone();
        let on_update = Arc::clone(&ddh.on_update);
        let quota_lock_direct = Arc::clone(&ddh.quota_refresh_lock);
        let ws = workspace.to_string();
        let ddh_for_delegation = ddh.clone();
        #[cfg(test)]
        let direct_test_fn = ddh.test_live_turn_fn.lock().unwrap().clone();

        ddh.tokio_handle.spawn(async move {
            // Update initial status hint immediately if resuming an existing Codex thread on its very first turn!
            {
                let is_resumed_first = {
                    let guard = handle_slot.lock().await;
                    matches!(guard.as_ref(), Some(SlotHandle::Codex(c)) if c.is_first_turn_on_resumed_thread())
                };
                if is_resumed_first {
                    let snap_opt = {
                        let mut g = inner.lock().unwrap();
                        let s = g.snapshot.slot_mut(slot_id);
                        if s.session_generation == dispatched_generation && s.last_operation_id == op_id {
                            if let Some(m) = s.messages.iter_mut().find(|m| m.id == msg_id) {
                                if m.body.is_empty() {
                                    m.status_text = "Dispatching to Codex & hydrating thread history (large threads take longer on first turn; + New Thread is instant)...".into();
                                    m.meta = format!("Session {} · Hydrating thread...", short_id(&dispatched_session_id));
                                }
                            }
                            Some(g.snapshot.clone())
                        } else {
                            None
                        }
                    };
                    if let Some(snap) = snap_opt {
                        (on_update)(snap);
                    }
                }
            }

            let (ev_tx, mut ev_rx) = mpsc::channel::<TurnEvent>(64);

            let inner_ev = Arc::clone(&inner);
            let update_ev = Arc::clone(&on_update);
            let ev_sid = dispatched_session_id.clone();
            let ev_op = op_id.clone();
            let event_pump = tokio::spawn(async move {
                while let Some(ev) = ev_rx.recv().await {
                    let snap_opt = {
                        let mut g = inner_ev.lock().unwrap();
                        let still_same_turn = {
                            let s = g.snapshot.slot(slot_id);
                            s.session_generation == dispatched_generation
                                && s.last_operation_id == ev_op
                                && (s.active_session_id == ev_sid || s.selected_session_id == ev_sid)
                        };
                        if !still_same_turn {
                            None
                        } else {
                            match ev {
                                TurnEvent::TurnStarted { turn_id } => {
                                    if let Some(m) = g
                                        .snapshot
                                        .slot_mut(slot_id)
                                        .messages
                                        .iter_mut()
                                        .find(|m| m.id == msg_id)
                                    {
                                        m.native_turn_id = turn_id.clone();
                                        m.meta = format!("Turn {} · Streaming...", short_id(&turn_id));
                                        m.status_text = if provider == ProviderKind::Codex {
                                            "Codex is thinking & analyzing workspace...".into()
                                        } else {
                                            format!("{} is thinking...", slot_id.display_name())
                                        };
                                    }
                                }
                                TurnEvent::TextDelta { text } => {
                                    if let Some(m) = g
                                        .snapshot
                                        .slot_mut(slot_id)
                                        .messages
                                        .iter_mut()
                                        .find(|m| m.id == msg_id)
                                    {
                                        m.body.push_str(&text);
                                    }
                                }
                                TurnEvent::ToolActivity { summary } => {
                                    if let Some(m) = g
                                        .snapshot
                                        .slot_mut(slot_id)
                                        .messages
                                        .iter_mut()
                                        .find(|m| m.id == msg_id)
                                    {
                                        m.status_text = summary.clone();
                                        if m.body.is_empty() {
                                            m.meta = summary.clone();
                                        }
                                    }
                                    g.push_event("TOOL", slot_id.display_name(), summary, "Observed");
                                }
                                TurnEvent::ModelReroutedWarning { detail } => {
                                    g.snapshot.slot_mut(slot_id).config_warning = Some(detail.clone());
                                    g.push_event("MODEL-WARN", slot_id.display_name(), detail, "Warning");
                                }
                                TurnEvent::QuotaUpdated { snapshot } => {
                                    g.snapshot.codex_env.quota_snapshot = Some(snapshot);
                                }
                                TurnEvent::ApprovalDeclinedSafely { method, detail } => {
                                    g.push_event(
                                        "SAFE-DECLINE",
                                        "Governance",
                                        format!("{}: {}", method, detail),
                                        "Declined",
                                    );
                                }
                            }
                            Some(g.snapshot.clone())
                        }
                    };
                    if let Some(snap) = snap_opt {
                        (update_ev)(snap);
                    }
                }
            });

            let (cached_quota, lang_vi_direct) = {
                let g = inner.lock().unwrap();
                (
                    g.snapshot.codex_env.quota_snapshot.clone(),
                    g.snapshot.app_settings.language.trim().eq_ignore_ascii_case("vi"),
                )
            };

            let effective_wire_prompt = wire_prompt_override.unwrap_or_else(|| prompt_clean.clone());
            let (codex_image_paths, agy_image_pairs): (Vec<String>, Vec<(String, String)>) = ctx_meta
                .as_ref()
                .map(|cm| {
                    let paths = cm
                        .images
                        .iter()
                        .take(crate::runtime::chat_images::MAX_CHAT_IMAGES_PER_MESSAGE)
                        .map(|i| i.abs_path.clone())
                        .collect();
                    let pairs = cm
                        .images
                        .iter()
                        .take(crate::runtime::chat_images::MAX_CHAT_IMAGES_PER_MESSAGE)
                        .map(|i| (i.mime_type.clone(), i.abs_path.clone()))
                        .collect();
                    (paths, pairs)
                })
                .unwrap_or_default();

            #[cfg(test)]
            let test_override = direct_test_fn.map(|tfn| {
                let _ = &cancel_rx;
                tfn(slot_id, &op_id, &effective_wire_prompt, ev_tx.clone())
            });
            #[cfg(not(test))]
            let test_override: Option<TurnOutcome> = None;

            let outcome = if let Some(ov) = test_override {
                drop(ev_tx);
                ov
            } else {
                let mut guard = handle_slot.lock().await;
                match guard.as_mut() {
                    Some(SlotHandle::Codex(conn)) => {
                        // V4.0 §2 P0: Enforce `gpt-6.2-sol` (default `low`) with runtime model verification — zero fallback!
                        let (codex_req_model, codex_req_effort) = {
                            let g = inner.lock().unwrap();
                            let s = g.snapshot.slot(SlotId::Codex);
                            let rm = crate::orchestration::v4_department::SOL_MODEL_ID.to_string();
                            let re = if !s.requested_effort.trim().is_empty() {
                                s.requested_effort.trim().to_string()
                            } else {
                                crate::orchestration::v4_department::SOL_DEFAULT_EFFORT.to_string()
                            };
                            (rm, re)
                        };
                        let obs_model = conn.model_observed().unwrap_or("").trim().to_string();
                        if !obs_model.eq_ignore_ascii_case(&codex_req_model) {
                            drop(ev_tx);
                            TurnOutcome {
                                turn_id: String::new(),
                                end_kind: TurnEndKind::Failed,
                                final_text: String::new(),
                                model_observed: if obs_model.is_empty() { None } else { Some(obs_model.clone()) },
                                effort_observed: conn.effort_observed().map(ToString::to_string),
                                quota_snapshot: cached_quota.clone(),
                                error_detail: Some(format!(
                                    "Từ chối gửi: phiên điều phối đang chạy model '{}' thay vì '{}' (không fallback sang model khác). Hãy kết nối lại slot Codex.",
                                    obs_model, codex_req_model
                                )),
                                uncertain_dispatch: false,
                                process_exited: false,
                                reused_connection: false,
                            }
                        } else {
                            conn.send_message_with_images(
                                &effective_wire_prompt,
                                &codex_image_paths,
                                Some(&codex_req_model),
                                Some(&codex_req_effort),
                                cached_quota.as_ref(),
                                ev_tx,
                                cancel_rx,
                            )
                            .await
                        }
                    }
                    Some(SlotHandle::Agy(conn)) => {
                        // Stage 3.4 §2.1.5: Guarantee exact fixed Gemini 4 model (`Hydrogen/Neon/Carbon`)
                        // and eject any prohibited `Orchestrator` model on `Flexible` BEFORE sending Direct Chat!
                        let mut model_refreshed = false;
                        if let Some(expected) = slot_id.expected_fixed_model() {
                            if !conn
                                .model_observed()
                                .is_some_and(|obs| obs.eq_ignore_ascii_case(expected))
                            {
                                let _ = conn.apply_model(expected).await;
                                model_refreshed = true;
                            }
                        } else if conn
                            .model_observed()
                            .is_some_and(is_prohibited_agy_orchestrator_model)
                        {
                            let _ = conn.apply_model("gemini-4-neon").await;
                            model_refreshed = true;
                        }
                        if model_refreshed {
                            let obs_m = conn.model_observed().map(ToString::to_string);
                            let obs_e = conn.effort_observed().map(ToString::to_string);
                            let avail_e = conn.available_efforts().to_vec();
                            let mut g = inner.lock().unwrap();
                            let s = g.snapshot.slot_mut(slot_id);
                            if obs_m.is_some() {
                                s.observed_model = obs_m;
                            }
                            if obs_e.is_some() {
                                s.observed_effort = obs_e;
                            }
                            s.available_efforts = avail_e;
                        }

                        // Stage 1 Minimum Sufficient Effort default for Direct Free Chat (no manual dropdown needed)
                        let default_eff = default_direct_chat_agy_effort(slot_id);
                        let resolved_eff = if conn.effort_observed().is_some() {
                            None
                        } else {
                            resolve_agy_effort_capability(default_eff, conn.available_efforts())
                        };
                        let direct_policy = NativeTurnPermissionPolicy::read_only_in_workspace(
                            &ws,
                            "DirectManualChat",
                            lang_vi_direct,
                        );
                        conn.send_message_with_images(
                            &effective_wire_prompt,
                            &agy_image_pairs,
                            resolved_eff.as_deref(),
                            &direct_policy,
                            None,
                            ev_tx,
                            cancel_rx,
                        )
                        .await
                    }
                    None => {
                        drop(ev_tx);
                        TurnOutcome {
                            turn_id: String::new(),
                            end_kind: TurnEndKind::Failed,
                            final_text: String::new(),
                            model_observed: None,
                            effort_observed: None,
                            quota_snapshot: None,
                            error_detail: Some(format!(
                                "{} native handle is no longer open.",
                                slot_id.display_name()
                            )),
                            uncertain_dispatch: false,
                            process_exited: true,
                            reused_connection: false,
                        }
                    }
                }
            };

            let _ = event_pump.await;

            let status_key = match outcome.end_kind {
                TurnEndKind::Completed => "completed",
                TurnEndKind::Cancelled => "cancelled",
                TurnEndKind::Interrupted => "interrupted",
                TurnEndKind::QuotaExhausted => "failed",
                TurnEndKind::TransportError { .. } => {
                    if outcome.uncertain_dispatch {
                        "unknown"
                    } else {
                        "failed"
                    }
                }
                TurnEndKind::Failed => "failed",
            };
            let status_tag = match outcome.end_kind {
                TurnEndKind::Completed => "Completed",
                TurnEndKind::Cancelled => "Cancelled",
                TurnEndKind::Interrupted => "Interrupted",
                TurnEndKind::QuotaExhausted => "Quota Exhausted",
                TurnEndKind::TransportError { .. } => {
                    if outcome.uncertain_dispatch {
                        "Transport Error (Unknown Outcome)"
                    } else {
                        "Transport Error"
                    }
                }
                TurnEndKind::Failed => "Failed",
            };
            let meta_line = format!(
                "Turn {} · {} · {}",
                if outcome.turn_id.is_empty() {
                    "none".into()
                } else {
                    short_id(&outcome.turn_id)
                },
                status_tag,
                if outcome.reused_connection {
                    "Continued"
                } else {
                    "Initial"
                }
            );

            let observed_short_git_head = if outcome.end_kind == TurnEndKind::Completed
                && ctx_meta.is_some()
                && !ws.trim().is_empty()
            {
                crate::runtime::commit_luna::git_head_sha(Path::new(&ws))
                    .ok()
                    .map(|sha| sha.chars().take(12).collect::<String>())
                    .unwrap_or_default()
            } else {
                String::new()
            };

            let (snap_opt, persisted_slot_opt, asst_record, ctx_persist_opt) = {
                let mut g = inner.lock().unwrap();
                g.cancels.remove(&slot_id);
                if outcome.quota_snapshot.is_some() {
                    g.snapshot.codex_env.quota_snapshot = outcome.quota_snapshot.clone();
                }

                let still_same_turn = {
                    let s = g.snapshot.slot(slot_id);
                    s.session_generation == dispatched_generation && s.last_operation_id == op_id
                };

                let mut final_body = outcome.final_text.clone();
                let mut final_role = "agent".to_string();

                if still_same_turn {
                    let s = g.snapshot.slot_mut(slot_id);
                    if outcome.model_observed.is_some() {
                        s.observed_model = outcome.model_observed.clone();
                    }
                    if outcome.effort_observed.is_some() {
                        s.observed_effort = outcome.effort_observed.clone();
                    }
                    let updated_badge = slot_model_badge(s);
                    if outcome.uncertain_dispatch {
                        s.operation_state = SlotOperationState::Unknown;
                        s.connection_state = SlotConnectionState::UnknownOperation;
                    } else {
                        s.operation_state = SlotOperationState::Idle;
                        if outcome.process_exited {
                            s.active_session_id.clear();
                            s.connected_at_unix = 0;
                            s.connection_state = SlotConnectionState::ConnectionFailed;
                        }
                    }
                    s.error = outcome.error_detail.clone();

                    if let Some(m) = s.messages.iter_mut().find(|m| m.id == msg_id) {
                        m.streaming = false;
                        m.status_text.clear();
                        m.status = status_key.to_string();
                        m.native_turn_id = outcome.turn_id.clone();
                        m.model_badge = updated_badge;
                        if !outcome.final_text.trim().is_empty() {
                            m.body = outcome.final_text.clone();
                            final_body = m.body.clone();
                        } else if !m.body.trim().is_empty() {
                            final_body = m.body.clone();
                        } else if let Some(err) = &outcome.error_detail {
                            m.body = format!("[No text response — {}]", err);
                            m.sender_kind = "error".into();
                            final_body = m.body.clone();
                            final_role = "error".into();
                        }
                        m.meta = meta_line.clone();
                    }
                } else if final_body.trim().is_empty() {
                    if let Some(err) = &outcome.error_detail {
                        final_body = format!("[No text response — {}]", err);
                        final_role = "error".into();
                    }
                }

                let asst_rec = PersistedMessageRecord {
                    provider: provider.as_str().to_string(),
                    native_session_id: dispatched_session_id.clone(),
                    slot_id: slot_id.id_str().to_string(),
                    message_uid: assistant_uid,
                    native_turn_id: outcome.turn_id.clone(),
                    native_item_id: String::new(),
                    operation_id: op_id.clone(),
                    role: final_role,
                    author: slot_id.display_name().to_string(),
                    meta: meta_line,
                    content_md: final_body,
                    seq_order: assistant_seq,
                    status: status_key.to_string(),
                    provenance: "bridge_local".to_string(),
                    created_at: epoch_ms_to_rfc3339(assistant_created_ms),
                };

                let ctx_persist = if still_same_turn
                    && outcome.end_kind == TurnEndKind::Completed
                    && !asst_rec.content_md.trim().is_empty()
                {
                    if let Some(meta) = ctx_meta {
                        let seq = g.snapshot.v31.alloc_next_context_seq();
                        let epoch = g.snapshot.v31.current_context_epoch(&meta.project_key);
                        if !observed_short_git_head.is_empty() {
                            g.snapshot
                                .v31
                                .latest_git_head_by_project
                                .insert(meta.project_key.clone(), observed_short_git_head.clone());
                        }
                        let prompt_for_ledger = if meta.images.is_empty() {
                            meta.visible_prompt
                        } else {
                            let refs: Vec<&str> = meta
                                .images
                                .iter()
                                .map(|i| i.rel_path.as_str())
                                .collect();
                            format!("{} (Ảnh đính kèm: {})", meta.visible_prompt, refs.join(", "))
                        };
                        let entry = crate::orchestration::v31_hardening::ProjectContextEntry {
                            seq,
                            project_key: meta.project_key.clone(),
                            epoch,
                            source_mode: meta.chat_mode,
                            source_slot_id: slot_id.id_str().to_string(),
                            source_session_id: dispatched_session_id.clone(),
                            actor_label: meta.actor_label,
                            user_prompt: crate::runtime::v31_ops::smart_preserve_head_and_conclusion(
                                &prompt_for_ledger,
                                800,
                            ),
                            summary_body: crate::runtime::v31_ops::smart_preserve_head_and_conclusion(
                                &asst_rec.content_md,
                                12_000,
                            ),
                            git_head: observed_short_git_head,
                            workflow_id: String::new(),
                            settled: false,
                            created_at_ms: Utc::now().timestamp_millis(),
                        };
                        g.snapshot.v31.push_context_entry_ram(entry.clone());
                        let mut wm_updates = Vec::new();
                        if meta.forwarded_max_seq > 0 && !meta.watermark_key.is_empty() {
                            let prev = g
                                .snapshot
                                .v31
                                .context_watermarks
                                .get(&meta.watermark_key)
                                .copied()
                                .unwrap_or(0);
                            if meta.forwarded_max_seq > prev {
                                g.snapshot
                                    .v31
                                    .context_watermarks
                                    .insert(meta.watermark_key.clone(), meta.forwarded_max_seq);
                                wm_updates.push((meta.watermark_key, meta.forwarded_max_seq));
                            }
                        }
                        if meta.handover_watermark_seq > 0
                            && !meta.handover_watermark_key.is_empty()
                        {
                            let prev_ho = g
                                .snapshot
                                .v31
                                .context_watermarks
                                .get(&meta.handover_watermark_key)
                                .copied()
                                .unwrap_or(0);
                            if meta.handover_watermark_seq > prev_ho {
                                g.snapshot.v31.context_watermarks.insert(
                                    meta.handover_watermark_key.clone(),
                                    meta.handover_watermark_seq,
                                );
                                wm_updates.push((
                                    meta.handover_watermark_key,
                                    meta.handover_watermark_seq,
                                ));
                            }
                        }
                        Some((entry, wm_updates))
                    } else {
                        None
                    }
                } else {
                    None
                };

                if still_same_turn {
                    let rec = g.snapshot.slot(slot_id).to_persisted(&ws);
                    g.push_event(
                        "TURN-END",
                        slot_id.display_name(),
                        outcome
                            .error_detail
                            .clone()
                            .unwrap_or_else(|| format!("Turn {} completed", short_id(&outcome.turn_id))),
                        if outcome.end_kind == TurnEndKind::Completed {
                            "Done"
                        } else {
                            "Error"
                        },
                    );
                    (Some(g.snapshot.clone()), Some(rec), asst_rec, ctx_persist)
                } else {
                    (None, None, asst_rec, None)
                }
            };

            if let Some((ctx_entry, wm_updates)) = ctx_persist_opt {
                let _ = store.v31_insert_project_context_entry(&ctx_entry);
                let now_ms = Utc::now().timestamp_millis();
                for (wm_k, wm_v) in wm_updates {
                    let _ = store.v31_upsert_context_watermark(&wm_k, wm_v, now_ms);
                }
            }

            if !asst_record.content_md.trim().is_empty() {
                let _ = store.upsert_conversation_message(&asst_record);
            }
            if let Some(persisted) = persisted_slot_opt {
                let _ = store.upsert_slot(&persisted);
            }
            let _ = store.append_journal(
                slot_id.id_str(),
                "TURN-END",
                &format!("op={} end={:?}", op_id, outcome.end_kind),
            );
            if let Some(snap) = snap_opt {
                (on_update)(snap);
            }

            let was_delegation_op = {
                let mut g = inner.lock().unwrap();
                g.delegation_pending_ops.remove(&op_id)
            };
            if was_delegation_op
                && slot_id == SlotId::Codex
                && outcome.end_kind == TurnEndKind::Completed
            {
                handle_codex_delegation_after_turn(
                    &ddh_for_delegation,
                    &op_id,
                    &asst_record.message_uid,
                    &asst_record.content_md,
                    &ws,
                );
            }

            // Detached zero-latency post-turn quota refresh (`Stage 3.2 §3.2`)
            #[cfg(not(test))]
            if matches!(
                outcome.end_kind,
                TurnEndKind::Completed | TurnEndKind::QuotaExhausted
            ) {
                let need_codex = provider == ProviderKind::Codex && outcome.quota_snapshot.is_none();
                let need_agy = provider == ProviderKind::Agy;
                if (need_codex || need_agy)
                    && quota_lock_direct
                        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                        .is_ok()
                {
                    let q_cwd = resolve_safe_cwd(&ws);
                    let q_inner = Arc::clone(&inner);
                    let q_update = Arc::clone(&on_update);
                    let q_lock = Arc::clone(&quota_lock_direct);
                    tokio::spawn(async move {
                        let codex_q = if need_codex {
                            probe_codex_quota_only(&q_cwd).await
                        } else {
                            None
                        };
                        let agy_q = if need_agy {
                            read_agy_usage_quota().await
                        } else {
                            None
                        };
                        q_lock.store(false, Ordering::SeqCst);
                        if codex_q.is_some() || agy_q.is_some() {
                            let snap = {
                                let mut g = q_inner.lock().unwrap();
                                if codex_q.is_some() {
                                    g.snapshot.codex_env.quota_snapshot = codex_q;
                                }
                                if agy_q.is_some() {
                                    g.snapshot.agy_env.quota_snapshot = agy_q;
                                }
                                g.snapshot.clone()
                            };
                            (q_update)(snap);
                        }
                    });
                }
            }
            #[cfg(test)]
            let _ = &quota_lock_direct;
        });

        Ok(())
    }

impl RuntimeManager {

    // --- Phase 4 Governance Engine Entry Points ---

    /// Deterministically evaluates a governance action, persists the decision record, and emits updated snapshot.
    #[allow(dead_code)]
    pub fn evaluate_governance_action(
        &self,
        slot_id: SlotId,
        role: AgentRole,
        action: GovernanceAction,
        project_id: &str,
        workspace: &str,
        task_id: &str,
        vcp_evidence: Option<VcpCandidateEvidence>,
        has_independent_verification_evidence: bool,
    ) -> PermissionEvaluation {
        let (eval, decision_rec, consumed_approval) = {
            let mut g = self.inner.lock().unwrap();
            let req = {
                let s = g.snapshot.slot(slot_id);
                EvaluationRequest {
                    acting_slot: slot_id,
                    assigned_role: role,
                    action: action.clone(),
                    project_id: project_id.to_string(),
                    workspace_path: workspace.to_string(),
                    task_id: task_id.to_string(),
                    session_id: if !s.active_session_id.is_empty() {
                        s.active_session_id.clone()
                    } else {
                        s.selected_session_id.clone()
                    },
                    session_generation: s.session_generation,
                    slot_operation_state: s.operation_state,
                    is_slot_connected: s.connection_state == SlotConnectionState::Connected,
                    vcp_evidence,
                    has_independent_verification_evidence,
                    has_active_orchestrated_assignment: g.orchestration.slot_has_active_assignment(slot_id),
                }
            };
            let eval = g.governance.evaluate(&req);
            let consumed = if eval.outcome == PermissionOutcome::Allowed {
                eval.matched_approval_id
                    .as_deref()
                    .and_then(|aid| g.governance.consume_if_once(aid))
            } else {
                None
            };
            let dec = GovernanceDecisionRecord {
                id: 0,
                slot_id: slot_id.id_str().to_string(),
                role: role.as_str().to_string(),
                action_kind: action.action_kind().to_string(),
                workspace_path: workspace.to_string(),
                outcome: eval.outcome,
                required_authority: eval.required_authority,
                autonomy_class: eval.autonomy_class,
                enforcement_boundary: eval.enforcement_boundary,
                rule_refs: eval.rule_refs.clone(),
                approval_id: eval.matched_approval_id.clone().unwrap_or_default(),
                explanation: eval.explanation.clone(),
                created_at: eval.evaluated_at.clone(),
            };
            g.governance.record_decision(dec.clone());
            g.sync_governance_snapshot();
            g.push_event(
                "GOV-EVAL",
                slot_id.display_name(),
                format!(
                    "{} -> {} ({})",
                    action.action_kind(),
                    eval.outcome.label(),
                    eval.rule_refs.join(", ")
                ),
                eval.outcome.label(),
            );
            (eval, dec, consumed)
        };

        let _ = self.store.append_governance_decision(&decision_rec);
        if let Some(ap) = consumed_approval {
            let _ = self.store.upsert_governance_approval(&ap);
        }
        // V3.1 P0-02/P0-06: Record blocker + ResumeCheckpoint without burning MAX_NO_PROGRESS_ATTEMPTS
        if !task_id.trim().is_empty()
            && matches!(
                eval.outcome,
                PermissionOutcome::ApprovalRequired | PermissionOutcome::Denied
            )
        {
            let cat = if eval.explanation.to_lowercase().contains("gui") {
                crate::orchestration::v31_hardening::BlockerCategory::ToolGapGui
            } else if eval.explanation.to_lowercase().contains("scope")
                || eval.explanation.to_lowercase().contains("target")
            {
                crate::orchestration::v31_hardening::BlockerCategory::OutOfScope
            } else {
                crate::orchestration::v31_hardening::BlockerCategory::WaitingPermission
            };
            let _ = self.v31_raise_blocker_and_checkpoint(
                task_id,
                "",
                "",
                "",
                cat,
                &eval.explanation,
            );
        }
        self.emit();
        eval
    }

    /// Creates a durable Pending approval request (no silence approval; no unlimited Always).
    pub fn request_governance_approval(
        &self,
        slot_id: SlotId,
        action_kind: &str,
        project_id: &str,
        workspace: &str,
        task_id: &str,
        scope: ApprovalScope,
        reason: &str,
        conditions: Vec<ApprovalCondition>,
    ) -> Result<ApprovalRecord, String> {
        let rec = {
            let mut g = self.inner.lock().unwrap();
            let gen = g.snapshot.slot(slot_id).session_generation;
            if let Some(existing) = g
                .snapshot
                .governance
                .approvals
                .iter()
                .find(|a| {
                    a.status == ApprovalStatus::Pending
                        && a.action_kind == action_kind
                        && a.target_slot_id == slot_id.id_str()
                        && a.project_id == project_id
                        && a.task_id == task_id
                        && a.scope == scope
                })
                .cloned()
            {
                return Ok(existing);
            }
            let rec = g.governance.create_approval_request(
                action_kind,
                slot_id,
                project_id,
                workspace,
                task_id,
                gen,
                scope,
                reason,
                conditions,
            );
            g.sync_governance_snapshot();
            g.push_event(
                "GOV-REQ",
                slot_id.display_name(),
                format!(
                    "Approval request {} created for '{}' (scope: {})",
                    rec.approval_id,
                    rec.action_kind,
                    rec.scope.label()
                ),
                "Pending",
            );
            rec
        };
        self.store.upsert_governance_approval(&rec)?;
        self.emit();
        Ok(rec)
    }

    /// Applies an explicit Product Authority or bounded Codex governance decision to an approval request.
    pub fn decide_governance_approval(
        &self,
        approval_id: &str,
        actor: ApprovalActor,
        status: ApprovalStatus,
        conditions: Option<Vec<ApprovalCondition>>,
        note: &str,
    ) -> Result<ApprovalRecord, String> {
        // Stage 4B (`AUD-22`): Snapshot previous approval state so RAM rolls back cleanly if SQLite write fails!
        let (prev_approvals, rec) = {
            let mut g = self.inner.lock().unwrap();
            let prev = g.governance.snapshot().approvals;
            let rec = g
                .governance
                .decide_approval(approval_id, actor, status, conditions, note)?;
            g.sync_governance_snapshot();
            (prev, rec)
        };
        if let Err(err) = self.store.upsert_governance_approval(&rec) {
            let mut g = self.inner.lock().unwrap();
            let snap_gov = g.governance.snapshot();
            g.governance = GovernanceEngine::new(
                snap_gov.rules,
                prev_approvals,
                snap_gov.ownerships,
                snap_gov.recent_decisions,
                snap_gov.verification_refs,
            );
            g.sync_governance_snapshot();
            return Err(err);
        }
        {
            let mut g = self.inner.lock().unwrap();
            g.push_event(
                "GOV-DECIDE",
                &rec.target_slot_id,
                format!(
                    "Approval {} -> {} by {}",
                    rec.approval_id,
                    rec.status.label(),
                    actor.as_str()
                ),
                rec.status.label(),
            );
        }
        self.emit();
        Ok(rec)
    }

    /// One-click Product Authority inline write approval for an orchestrated task:
    /// reuses an existing active or Pending task-scoped `write_workspace_source` record for the
    /// task's executor slot (updating `session_generation` cleanly if a new session was created on a
    /// dedicated executor slot, `Stage 3.6 §2.3.1`) or creates one, then immediately approves it and
    /// re-evaluates handover gates so Workflows & Agents stay 100% synced.
    pub fn approve_or_grant_active_task_write(&self, task_id: &str) -> Result<ApprovalRecord, String> {
        self.orch_ctx().approve_or_grant_active_task_write(task_id)
    }

    /// Acquires deterministic Single-Writer ExclusiveWriter ownership for a workspace.
    #[allow(dead_code)]
    pub fn acquire_workspace_write_ownership(
        &self,
        slot_id: SlotId,
        role: AgentRole,
        workspace: &str,
        path_scope: Vec<String>,
        task_id: &str,
    ) -> Result<WorkspaceOwnershipRecord, String> {
        let rec = {
            let mut g = self.inner.lock().unwrap();
            let gen = g.snapshot.slot(slot_id).session_generation;
            let rec = g.governance.acquire_ownership(
                workspace,
                path_scope,
                slot_id,
                role,
                gen,
                task_id,
                OwnershipMode::ExclusiveWriter,
            )?;
            g.sync_governance_snapshot();
            g.push_event(
                "GOV-OWN",
                slot_id.display_name(),
                format!("Acquired ExclusiveWriter ownership {} on {}", rec.ownership_id, workspace),
                "Active",
            );
            rec
        };
        self.store.upsert_governance_ownership(&rec)?;
        self.emit();
        Ok(rec)
    }

    /// Releases normal `Active` workspace ownership records held by `slot_id`.
    /// Does NOT release `UncertainReconciliationRequired` or `Suspended` holds (use `reconcile_workspace_ownership`).
    #[allow(dead_code)]
    pub fn release_workspace_ownership(&self, slot_id: SlotId) {
        let released = {
            let mut g = self.inner.lock().unwrap();
            let rel = g.governance.release_slot_ownerships(slot_id);
            if !rel.is_empty() {
                g.sync_governance_snapshot();
                g.push_event(
                    "GOV-REL",
                    slot_id.display_name(),
                    format!("Released {} workspace ownership record(s)", rel.len()),
                    "Released",
                );
            }
            rel
        };
        for own in &released {
            let _ = self.store.upsert_governance_ownership(own);
        }
        if !released.is_empty() {
            self.emit();
        }
    }

    /// Transitions active ownerships on `workspace` to `Suspended` safety hold (`REV-R141-152`) and persists durably.
    #[allow(dead_code)]
    pub fn suspend_workspace_ownership(&self, workspace: &str) -> Vec<WorkspaceOwnershipRecord> {
        let suspended = {
            let mut g = self.inner.lock().unwrap();
            let sus = g.governance.suspend_workspace_ownerships(workspace);
            if !sus.is_empty() {
                g.sync_governance_snapshot();
                g.push_event(
                    "GOV-SUSPEND",
                    "Workspace",
                    format!("Safety-suspended {} ownership hold(s) on {}", sus.len(), workspace),
                    "Suspended",
                );
            }
            sus
        };
        for own in &suspended {
            let _ = self.store.upsert_governance_ownership(own);
        }
        if !suspended.is_empty() {
            self.emit();
        }
        suspended
    }

    #[allow(dead_code)]
    pub fn has_verified_evidence_for_slot(&self, workspace: &str, slot_id: SlotId) -> bool {
        let g = self.inner.lock().unwrap();
        g.governance.has_verified_evidence_for_slot(workspace, slot_id)
    }

    /// Registers a durable candidate- & workspace-bound verification evidence record (`VET-P01-26`).
    #[allow(dead_code)]
    pub fn register_verification_ref(
        &self,
        rec: VerificationReferenceRecord,
    ) -> Result<(), String> {
        if rec.ref_id.trim().is_empty() || rec.candidate_id.trim().is_empty() {
            return Err("VerificationReferenceRecord requires non-empty ref_id and candidate_id.".into());
        }
        if !rec.verifier_slot.is_empty() && rec.verifier_slot == rec.author_slot {
            return Err("Independent verifier cannot equal author_slot (DEC-024 / CSR-R59).".into());
        }
        {
            let mut g = self.inner.lock().unwrap();
            g.governance.record_verification_ref(rec.clone());
            g.sync_governance_snapshot();
        }
        self.store.upsert_verification_ref(&rec)?;
        self.emit();
        Ok(())
    }

    /// Evaluates Verified Incremental Code Preservation (`VCP`) eligibility without executing any Git mutations.
    /// Does NOT fabricate verification evidence records when `verification_ref` is missing or unbound (`DEF-P4-04`).
    #[allow(dead_code)]
    pub fn evaluate_vcp_candidate(
        &self,
        evidence: &VcpCandidateEvidence,
        actor_is_bridge_handler: bool,
    ) -> VcpEligibilityResult {
        let (res, updated_vref, dec) = {
            let mut g = self.inner.lock().unwrap();
            let res = g
                .governance
                .evaluate_vcp_eligibility(evidence, actor_is_bridge_handler);
            let updated_vref = if res.eligible {
                let vref = VerificationReferenceRecord {
                    ref_id: evidence.verification_ref.trim().to_string(),
                    candidate_id: evidence.candidate_id.clone(),
                    workspace_path: evidence.workspace_path.clone(),
                    author_slot: evidence.author_slot.id_str().to_string(),
                    verifier_slot: evidence
                        .verifier_slot
                        .map(|s| s.id_str().to_string())
                        .unwrap_or_default(),
                    vcp_eligible: true,
                    codex_accepted: evidence.codex_technical_acceptance,
                    summary: res.explanation.clone(),
                    created_at: Utc::now().to_rfc3339(),
                };
                g.governance.record_verification_ref(vref.clone());
                Some(vref)
            } else {
                None
            };
            let eval_view = PermissionEvaluation {
                outcome: res.outcome,
                required_authority: AuthorityTier::Da0BridgeDeterministic,
                autonomy_class: AutonomyDecisionClass::BridgeDeterministic,
                enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                rule_refs: res.rule_refs.clone(),
                matched_approval_id: None,
                explanation: res.explanation.clone(),
                evaluated_at: Utc::now().to_rfc3339(),
            };
            let author_role = g.snapshot.slot(evidence.author_slot).assigned_role;
            let dec = g.record_eval_decision(
                evidence.author_slot,
                author_role,
                "vcp_local_stage_commit",
                &evidence.workspace_path,
                &eval_view,
            );
            g.push_event(
                "GOV-VCP",
                "VCP",
                format!(
                    "VCP candidate '{}' -> {} (eligible={})",
                    evidence.candidate_id,
                    res.outcome.label(),
                    res.eligible
                ),
                res.outcome.label(),
            );
            (res, updated_vref, dec)
        };
        if let Some(vref) = updated_vref {
            let _ = self.store.upsert_verification_ref(&vref);
        }
        let _ = self.store.append_governance_decision(&dec);
        self.emit();
        res
    }

    // --- Phase 5 Deterministic Runtime Orchestration Engine Entry Points ---

    #[allow(dead_code)]
    pub fn create_orchestrated_task(
        &self,
        title: String,
        objective: String,
        project_id: String,
        workspace_path: String,
        target_paths: Vec<String>,
        depends_on: Vec<String>,
        executor_slot: SlotId,
        verifier_slot: SlotId,
        include_survey: bool,
    ) -> Result<(OrchestratedTask, Vec<RuntimeOperation>), String> {
        let (task, ops, ctrl) = {
            let mut g = self.inner.lock().unwrap();
            let (task, ops) = g.orchestration.create_bounded_task(
                title,
                objective,
                project_id,
                workspace_path,
                target_paths,
                depends_on,
                executor_slot,
                verifier_slot,
                include_survey,
            )?;
            let ctrl = g.orchestration.control.clone();
            let _ = v4_router::create_delegation_and_initial_context_locked(
                &mut g,
                &self.store,
                &task.project_id,
                &task.workspace_path,
                &task.task_id,
                &task.objective,
                &task.title,
                vec![],
                true,
                vec![],
            );
            g.sync_orchestration_snapshot();
            g.push_event(
                "ORCH-TASK",
                "Orchestration",
                format!(
                    "Created bounded task {} '{}' ({} ops, executor={}, verifier={})",
                    task.task_id,
                    task.title,
                    ops.len(),
                    executor_slot.display_name(),
                    verifier_slot.display_name()
                ),
                "Ready",
            );
            (task, ops, ctrl)
        };
        self.store.upsert_orchestrated_task(&task)?;
        for op in &ops {
            self.store.upsert_orchestration_operation(op)?;
        }
        self.store.save_orchestration_control(&ctrl)?;
        self.sync_task_bridge_docs(&task.task_id);
        self.emit();
        Ok((task, ops))
    }

    /// Creates a planned orchestrated task from a validated Codex `WorkflowPlanProposal`
    /// WITHOUT redundant `FrameTaskPrompt` (`Batch B §3.3`), and records the durable
    /// `plan_uid -> task_id` link so the Plan Card displays `"✓ Approved -> TASK-XXXXXX"` + `"View Workflow ->"`.
    /// When `approve_and_start` is true:
    /// 1. Ensures `executor_slot` holds a write-capable role if it was still in `ManualChat` / read-only default.
    /// 2. Records Task-scoped `WriteWorkspaceSource` preauthorization (`DA3 ProductAuthorityUi`).
    /// 3. Switches `ExecutionMode` from `ManualTaskExecution` -> `SelectedTaskExecution` (`APM03`)
    ///    while honoring explicit `ReviewOnly` (`APM01`) or `BoundedAutonomousExecution` (`APM04`).
    /// 4. Starts `start_orchestration` immediately when mode permits (`auto_start_live`).
    #[allow(dead_code)]
    pub fn create_task_from_plan_proposal(
        &self,
        proposal: &WorkflowPlanProposal,
        project_id: &str,
        workspace_path: &str,
        approve_and_start: bool,
        auto_start_live: bool,
    ) -> Result<(OrchestratedTask, Vec<RuntimeOperation>, Option<String>), String> {
        self.create_task_from_plan_proposal_internal(
            proposal,
            project_id,
            workspace_path,
            approve_and_start,
            auto_start_live,
            false,
        )
    }

    fn create_task_from_plan_proposal_internal(
        &self,
        proposal: &WorkflowPlanProposal,
        project_id: &str,
        workspace_path: &str,
        approve_and_start: bool,
        auto_start_live: bool,
        allow_self_orch_busy: bool,
    ) -> Result<(OrchestratedTask, Vec<RuntimeOperation>, Option<String>), String> {
        if !proposal.is_valid {
            return Err(format!(
                "Cannot create workflow from invalid plan proposal: {}",
                if proposal.validation_warning.is_empty() {
                    "plan validation failed"
                } else {
                    &proposal.validation_warning
                }
            ));
        }

        // Prevent accidental duplicate task creation for the exact same `plan_uid`
        {
            let g = self.inner.lock().unwrap();
            if let Some(existing_tid) = g.snapshot.plan_task_links.get(&proposal.plan_uid) {
                if let Some(existing_task) = g.orchestration.task(existing_tid).cloned() {
                    let existing_ops: Vec<RuntimeOperation> = g
                        .orchestration
                        .operations
                        .iter()
                        .filter(|o| o.task_id == existing_task.task_id)
                        .cloned()
                        .collect();
                    return Ok((existing_task, existing_ops, None));
                }
            }
        }

        // Smart Connected-Slot Adaptation on Plan Approval (`Fix 1.2`, `Fix 2` — NO `set_slot_assigned_role` / `revoke_slot_approvals`!):
        // - Operation-scoped governance evaluation (`op.role`) eliminates destructive cross-task approval revocation
        //   when multi-task chains mix `JuniorExecutor` (`T01`) and `SeniorExecutor` (`T02`) on the same slot!
        // - When `approve_and_start == true`, if a planned `executor_slot` (`Hydrogen` / `Neon`) is currently
        //   `Disconnected` while the alternate primary executor (`Neon` / `Hydrogen`) IS `Connected` and
        //   conflict-free (`!= verifier_slot`, idle, no active/unknown assignment), adapt cleanly to the
        //   connected slot while preserving the complexity-resolved role (`JuniorExecutor` for `CX1`) & effort (`low`)!
        let (adapted_proposal, adaptation_notes) = {
            let g = self.inner.lock().unwrap();
            let vi = g
                .snapshot
                .app_settings
                .language
                .trim()
                .eq_ignore_ascii_case("vi");
            let mut prop = proposal.clone();
            let mut notes: Vec<String> = Vec::new();

            if approve_and_start {
                let adapt_slot = |planned_exec: SlotId, ver_slot: SlotId, cx: &str| -> (SlotId, Option<String>) {
                    let planned_view = g.snapshot.slot(planned_exec);
                    if planned_view.connection_state == SlotConnectionState::Connected {
                        return (planned_exec, None);
                    }
                    let alt_opt = match planned_exec {
                        SlotId::Hydrogen => Some(SlotId::Neon),
                        SlotId::Neon => Some(SlotId::Hydrogen),
                        _ => None,
                    };
                    if let Some(alt) = alt_opt {
                        let alt_view = g.snapshot.slot(alt);
                        if alt != ver_slot
                            && alt_view.connection_state == SlotConnectionState::Connected
                            && alt_view.operation_state == SlotOperationState::Idle
                            && !g.orchestration.slot_has_active_assignment(alt)
                        {
                            let role = crate::orchestration::plan::resolve_executor_role(cx, "RK1", 0);
                            let note = if vi {
                                format!(
                                    "Tự động điều phối sang {} đang kết nối (thay cho {} chưa kết nối) với vai trò {} ({}).",
                                    alt.display_name(),
                                    planned_exec.display_name(),
                                    role.label(),
                                    cx
                                )
                            } else {
                                format!(
                                    "Adapted executor from disconnected {} -> connected {} preserving {} posture ({}).",
                                    planned_exec.display_name(),
                                    alt.display_name(),
                                    role.label(),
                                    cx
                                )
                            };
                            return (alt, Some(note));
                        }
                    }
                    (planned_exec, None)
                };

                if prop.tasks.is_empty() {
                    let (chosen, note) =
                        adapt_slot(prop.executor_slot, prop.verifier_slot, &prop.complexity);
                    prop.executor_slot = chosen;
                    if let Some(n) = note {
                        notes.push(n);
                    }
                } else {
                    for st in &mut prop.tasks {
                        let (chosen, note) =
                            adapt_slot(st.executor_slot, st.verifier_slot, &st.complexity);
                        st.executor_slot = chosen;
                        if let Some(n) = note {
                            notes.push(format!("[{}] {}", st.symbolic_id, n));
                        }
                    }
                    if let Some(first) = prop.tasks.first() {
                        prop.executor_slot = first.executor_slot;
                        prop.verifier_slot = first.verifier_slot;
                    }
                }
            }
            (prop, notes)
        };

        let (chain, ctrl, is_review_only, plan_artifacts) = {
            let mut g = self.inner.lock().unwrap();
            let chain = g.orchestration.create_planned_task_chain(
                &adapted_proposal,
                project_id.to_string(),
                workspace_path.to_string(),
            )?;
            let head_task_id = chain[0].0.task_id.clone();
            let total_ops: usize = chain.iter().map(|(_, ops)| ops.len()).sum();
            let cur_mode = g.orchestration.control.execution_mode;
            let switch_apm03 = approve_and_start
                && cur_mode == ExecutionMode::ManualTaskExecution
                && g.orchestration.control.active_execution_op_id.is_none();
            if switch_apm03 {
                g.orchestration.control.execution_mode = ExecutionMode::SelectedTaskExecution;
            }
            let review_only = g.orchestration.control.execution_mode == ExecutionMode::ReviewOnly;
            g.orchestration.control.last_feedback = if approve_and_start && review_only {
                format!(
                    "Created planned workflow {} — Execution Mode is Read & Plan Only (APM01), so write execution was not auto-started.",
                    head_task_id
                )
            } else if approve_and_start {
                if chain.len() > 1 {
                    format!(
                        "Approved Codex multi-task plan -> {} ({} sequential tasks, {} total steps).",
                        head_task_id,
                        chain.len(),
                        total_ops
                    )
                } else {
                    format!(
                        "Approved Codex plan -> {} ({} steps, executor={}, verifier={}).{}",
                        head_task_id,
                        total_ops,
                        adapted_proposal.executor_slot.display_name(),
                        adapted_proposal.verifier_slot.display_name(),
                        if adaptation_notes.is_empty() {
                            String::new()
                        } else {
                            format!(" {}", adaptation_notes.join(" "))
                        }
                    )
                }
            } else if chain.len() > 1 {
                format!(
                    "Created multi-task planned workflow {} ({} sequential tasks, {} total steps) in Ready state.",
                    head_task_id,
                    chain.len(),
                    total_ops
                )
            } else {
                format!(
                    "Created planned workflow {} ({} steps) in Ready state for DAG inspection.",
                    head_task_id, total_ops
                )
            };
            g.snapshot
                .plan_task_links
                .insert(proposal.plan_uid.clone(), head_task_id.clone());
            let chain_refs: Vec<&OrchestratedTask> = chain.iter().map(|(t, _)| t).collect();
            let acc_state = crate::runtime::streamlined_wf::build_default_acceptance_state(
                &adapted_proposal.acceptance_mode,
                &adapted_proposal.acceptance_scenario_vi,
                &chain_refs,
            );
            g.snapshot
                .streamlined
                .workflow_acceptances
                .insert(head_task_id.clone(), acc_state);

            let now_art = Utc::now().to_rfc3339();
            // Gather recent chat images from BOTH coordinator (`Codex`) AND survey (`Agent6`/Helium) channels
            // to forward seamlessly into the created workflow and all downstream agents (§6 P1, §15.1).
            let recent_chat_imgs: Vec<crate::runtime::chat_images::ChatImageAttachment> = {
                let mut found = Vec::new();
                for ch_slot in [SlotId::Codex, SlotId::Agent6] {
                    let mut ch_found = false;
                    for msg in g.snapshot.slot(ch_slot).messages.iter().rev().take(12) {
                        if msg.sender_kind == "you" {
                            let ids = crate::runtime::chat_images::parse_chat_image_ids_from_meta(&msg.meta);
                            for id in ids {
                                if let Ok(att) = crate::runtime::chat_images::resolve_chat_image_in_workspace(workspace_path, &id) {
                                    ch_found = true;
                                    if !found.iter().any(|x: &crate::runtime::chat_images::ChatImageAttachment| x.image_id == att.image_id) {
                                        found.push(att);
                                    }
                                }
                            }
                            if ch_found {
                                break;
                            }
                        }
                    }
                }
                found
            };
            let mut plan_arts = Vec::with_capacity(chain.len());
            for (t, t_ops) in &chain {
                if !recent_chat_imgs.is_empty() {
                    v4_router::bind_task_attachments_locked(&mut g, &self.store, &t.task_id, &recent_chat_imgs);
                }
                // V4.0 §4.1: Every user-approved plan creates an authoritative goal-based delegation + Req v1 + ContextPackage!
                if approve_and_start {
                    let criteria = if !adapted_proposal.acceptance_scenario_vi.trim().is_empty() {
                        vec![adapted_proposal.acceptance_scenario_vi.trim().to_string()]
                    } else if !proposal.steps_summary.is_empty() {
                        proposal.steps_summary.clone()
                    } else {
                        vec![t.objective.clone()]
                    };
                    let _ = v4_router::create_delegation_and_initial_context_locked(
                        &mut g,
                        &self.store,
                        &t.project_id,
                        &t.workspace_path,
                        &t.task_id,
                        &t.objective,
                        &t.title,
                        criteria,
                        true,
                        vec![],
                    );
                }
                let summary_md = format!(
                    "Plan UID: {}\nTask: {} — {}\nProject: {}\nWorkspace: {}\nTarget Scope: {}\nDependencies: {}\nSteps ({}):\n{}",
                    proposal.plan_uid,
                    t.task_id,
                    t.title,
                    t.project_id,
                    t.workspace_path,
                    t.target_paths.join(", "),
                    if t.depends_on.is_empty() {
                        "None (root task)".to_string()
                    } else {
                        t.depends_on.join(", ")
                    },
                    t_ops.len(),
                    proposal.steps_summary.join("\n")
                );
                let art = ArtifactRegistryRecord {
                    artifact_id: format!("art-plan-{}", t.task_id),
                    project_id: t.project_id.clone(),
                    workspace_path: t.workspace_path.clone(),
                    task_id: t.task_id.clone(),
                    operation_id: String::new(),
                    category: "Plan".into(),
                    artifact_type: "plan".into(),
                    title: format!("Plan — {}", t.title),
                    producer_slot: SlotId::Codex.id_str().to_string(),
                    validity_status: "Verified".into(),
                    location_ref: t.workspace_path.clone(),
                    content_hash: sha256_bytes(summary_md.as_bytes()),
                    summary_md,
                    created_at: now_art.clone(),
                    updated_at: now_art.clone(),
                };
                g.upsert_artifact_in_memory(art.clone());
                plan_arts.push(art);
            }

            let ctrl = g.orchestration.control.clone();
            g.sync_orchestration_snapshot();
            g.push_event(
                "ORCH-PLAN",
                "Codex Plan",
                format!(
                    "Created {} planned task(s) (head {}) from Codex Plan Card ({} total ops, FrameTaskPrompt skipped)",
                    chain.len(),
                    head_task_id,
                    total_ops
                ),
                "Ready",
            );
            (chain, ctrl, review_only, plan_arts)
        };

        for (t, t_ops) in &chain {
            self.store.upsert_orchestrated_task(t)?;
            for op in t_ops {
                self.store.upsert_orchestration_operation(op)?;
            }
        }
        for art in &plan_artifacts {
            let _ = self.store.upsert_artifact_registry_record(art);
        }
        self.store.save_orchestration_control(&ctrl)?;
        // Stage 4B (`AUD-07`): Write individual task folders without rebuilding INDEX.md N times, then rebuild INDEX.md ONCE!
        for (t, _) in &chain {
            sync_task_bridge_docs_shared(&self.inner, &self.store, &t.task_id, false);
        }
        {
            let (settings, all_tasks, vcp_map) = {
                let g = self.inner.lock().unwrap();
                let mut vmap = HashMap::new();
                for vr in &g.snapshot.governance.verification_refs {
                    if vr.summary.contains("VCP Local Commit ") {
                        let tid = vr
                            .candidate_id
                            .strip_prefix("vcp-")
                            .unwrap_or(vr.candidate_id.as_str())
                            .to_string();
                        vmap.insert(tid, vr.summary.clone());
                    }
                }
                (
                    g.snapshot.app_settings.clone(),
                    g.orchestration.tasks.clone(),
                    vmap,
                )
            };
            if settings.bridge_docs_enabled && !workspace_path.trim().is_empty() {
                if settings.bridge_docs_auto_gitignore {
                    let _ = bridge_docs::ensure_bridge_folder_in_gitignore(
                        workspace_path,
                        &settings.bridge_docs_folder,
                    );
                }
                let _ = bridge_docs::write_workspace_bridge_index(
                    workspace_path,
                    &settings.bridge_docs_folder,
                    &all_tasks,
                    &vcp_map,
                );
            }
        }
        self.refresh_cached_workspace_fs_info();
        let (task, ops) = chain[0].clone();
        let _ = self
            .store
            .save_plan_task_link(&proposal.plan_uid, &task.task_id);

        let mut dispatch_note: Option<String> = None;
        if approve_and_start {
            // Record explicit DA3 Task-scoped WriteWorkspaceSource approval for EVERY planned task in the approved chain
            for (t, _) in &chain {
                let _ = self.approve_or_grant_active_task_write(&t.task_id)?;
            }
            if auto_start_live && !is_review_only {
                match self
                    .orch_ctx()
                    .start_orchestration_internal(workspace_path, allow_self_orch_busy)
                {
                    Ok(msg) => dispatch_note = Some(msg),
                    Err(blocker) => dispatch_note = Some(blocker),
                }
            } else if is_review_only {
                dispatch_note = Some(
                    "Created plan & write approval, but Execution Mode is Read & Plan Only (APM01); switch mode to run write steps."
                        .into(),
                );
            }
        } else if let Some(first_op) = ops.first() {
            let _ = self.evaluate_handover_for_operation(&first_op.operation_id, false);
        }

        self.emit();
        Ok((task, ops, dispatch_note))
    }

    #[cfg(test)]
    pub fn preserve_verified_code_vcp_commit(&self, task_id: &str) -> Result<String, String> {
        let (task, vcp_enabled, already_committed) = {
            let g = self.inner.lock().unwrap();
            let t = g
                .orchestration
                .task(task_id)
                .cloned()
                .ok_or_else(|| format!("Task '{}' not found.", task_id))?;
            let enabled = g.snapshot.app_settings.vcp_local_commit_enabled;
            let committed = g.snapshot.governance.verification_refs.iter().any(|r| {
                r.candidate_id == format!("vcp-{}", t.task_id) && r.summary.contains("VCP Local Commit ")
            });
            (t, enabled, committed)
        };

        if !vcp_enabled {
            return Err(
                "VCP Local Commit is disabled in Settings -> Security (vcp.local_commit_enabled = false)."
                    .into(),
            );
        }
        if already_committed {
            return Err(format!(
                "VCP local commit was already recorded for {}.",
                task.task_id
            ));
        }
        if task.state != TaskState::Completed || !task.technical_accepted || !task.user_accepted {
            return Err(format!(
                "VCP local commit requires Completed state with both Codex Technical Acceptance and User Acceptance (current: {}).",
                task.state.label()
            ));
        }
        let ws_dir = Path::new(task.workspace_path.trim());
        if !ws_dir.join(".git").exists() {
            return Err(format!(
                "Workspace '{}' is not a Git repository (.git not found).",
                task.workspace_path
            ));
        }
        if task.target_paths.is_empty()
            || !crate::governance::paths_within_workspace(&task.workspace_path, &task.target_paths)
        {
            return Err("Task target_paths failed canonical workspace containment check.".into());
        }

        let candidate_id = format!("vcp-{}", task.task_id);
        let ref_id = format!("vref-{}", task.task_id);
        self.register_verification_ref(VerificationReferenceRecord {
            ref_id: ref_id.clone(),
            candidate_id: candidate_id.clone(),
            workspace_path: task.workspace_path.clone(),
            author_slot: task.executor_slot.id_str().to_string(),
            verifier_slot: task.verifier_slot.id_str().to_string(),
            vcp_eligible: true,
            codex_accepted: task.technical_accepted,
            summary: format!(
                "Verified task {} ('{}') by {} + Codex Technical Acceptance + Product Authority User Acceptance.",
                task.task_id,
                task.title,
                task.verifier_slot.display_name()
            ),
            created_at: Utc::now().to_rfc3339(),
        })?;

        let evidence = VcpCandidateEvidence {
            candidate_id: candidate_id.clone(),
            workspace_path: task.workspace_path.clone(),
            changed_paths: task.target_paths.clone(),
            logical_boundary_label: format!("{}: {}", task.task_id, task.title),
            author_slot: task.executor_slot,
            verifier_slot: Some(task.verifier_slot),
            verification_ref: ref_id.clone(),
            tests_passed: true,
            regression_protected: true,
            existing_verified_code_preserved: true,
            user_changes_protected: true,
            codex_technical_acceptance: task.technical_accepted,
            bounded_commit_authorized: vcp_enabled && task.user_accepted,
        };
        let vcp_eval = self.evaluate_vcp_candidate(&evidence, true);
        if !vcp_eval.eligible || vcp_eval.outcome != PermissionOutcome::Allowed {
            return Err(vcp_eval.explanation);
        }

        let verified_manifest: std::collections::BTreeMap<String, String> =
            if task.verified_digest_json.trim().is_empty() {
                return Err(format!(
                    "VCP fail-closed (EIC12): Task '{}' has no candidate SHA-256 verification digest recorded. Re-run verification before committing.",
                    task.task_id
                ));
            } else {
                serde_json::from_str(&task.verified_digest_json).map_err(|e| {
                    format!(
                        "VCP fail-closed (EIC12): Corrupted verified_digest_json on '{}': {}",
                        task.task_id, e
                    )
                })?
            };
        let live_manifest =
            compute_target_files_digest_manifest(&task.workspace_path, &task.target_paths)
                .map_err(|e| format!("VCP fail-closed (EIC12): {}", e))?;
        if live_manifest != verified_manifest {
            let mut drifted: Vec<String> = Vec::new();
            for (path, expected_hash) in &verified_manifest {
                match live_manifest.get(path) {
                    None => drifted.push(format!("{} (missing from live manifest)", path)),
                    Some(actual_hash) if actual_hash != expected_hash => {
                        drifted.push(format!(
                            "{} (expected sha256:{}.., found sha256:{}..)",
                            path,
                            &expected_hash[..expected_hash.len().min(12)],
                            &actual_hash[..actual_hash.len().min(12)]
                        ));
                    }
                    _ => {}
                }
            }
            for (path, actual_hash) in &live_manifest {
                if !verified_manifest.contains_key(path) {
                    drifted.push(format!(
                        "{} (unreviewed file added after verification, sha256:{}..)",
                        path,
                        &actual_hash[..actual_hash.len().min(12)]
                    ));
                }
            }
            return Err(format!(
                "VCP fail-closed (EIC12 — Post-Review File Drift Detected): Target file(s) changed on disk after IndependentVerification/TechnicalReview: [{}]. Commit aborted without staging; re-verify before committing.",
                drifted.join("; ")
            ));
        }

        let ws_mutex =
            crate::runtime::streamlined_wf::workspace_commit_mutex(&task.workspace_path);
        let _ws_guard = ws_mutex.lock().unwrap_or_else(|e| e.into_inner());

        let pre_staged = run_git_local(&task.workspace_path, &["diff", "--cached", "--name-only"])?;
        for line in pre_staged.lines().map(str::trim).filter(|l| !l.is_empty()) {
            if !git_rel_path_matches_targets(line, &task.target_paths) {
                return Err(format!(
                    "VCP aborted safely: Git index already contains pre-staged file '{}' outside task target_paths {:?}. Unstage unrelated index changes manually first.",
                    line, task.target_paths
                ));
            }
        }

        let porcelain = run_git_local(&task.workspace_path, &["status", "--porcelain"])?;
        if porcelain.trim().is_empty() {
            return Err(format!(
                "No modified or untracked files detected in '{}' to commit for {}.",
                task.workspace_path, task.task_id
            ));
        }

        let mut index_rollback_guard =
            crate::runtime::streamlined_wf::GitIndexRollbackGuard::capture(ws_dir)?;

        let mut tracked_targets: Vec<String> = Vec::new();
        let mut untracked_targets: Vec<String> = Vec::new();
        for tp in &task.target_paths {
            let norm = tp.trim().replace('\\', "/").trim_start_matches("./").to_string();
            if norm.is_empty() {
                continue;
            }
            if run_git_local(&task.workspace_path, &["ls-files", "--error-unmatch", "--", &norm])
                .is_ok()
            {
                tracked_targets.push(norm);
            } else if ws_dir.join(&norm).exists()
                && run_git_local(&task.workspace_path, &["check-ignore", "-q", "--", &norm]).is_err()
            {
                untracked_targets.push(norm);
            }
        }
        if !tracked_targets.is_empty() {
            let mut add_u_args: Vec<String> = vec!["add".into(), "-u".into(), "--".into()];
            add_u_args.extend(tracked_targets);
            let add_u_refs: Vec<&str> = add_u_args.iter().map(String::as_str).collect();
            run_git_local(&task.workspace_path, &add_u_refs)?;
        }
        if !untracked_targets.is_empty() {
            let mut add_args: Vec<String> = vec!["add".into(), "--".into()];
            add_args.extend(untracked_targets);
            let add_refs: Vec<&str> = add_args.iter().map(String::as_str).collect();
            run_git_local(&task.workspace_path, &add_refs)?;
        }

        let staged_out = run_git_local(&task.workspace_path, &["diff", "--cached", "--name-only"])?;
        let staged_files: Vec<String> = staged_out
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(ToString::to_string)
            .collect();
        if staged_files.is_empty() {
            return Err(format!(
                "No changes inside target_paths {:?} were staged for VCP commit (unrelated workspace files were left untouched).",
                task.target_paths
            ));
        }
        for sf in &staged_files {
            if !git_rel_path_matches_targets(sf, &task.target_paths) {
                return Err(format!(
                    "VCP fail-closed: staged file '{}' lies outside approved task target_paths {:?}. Commit aborted without modifying working tree.",
                    sf, task.target_paths
                ));
            }
        }

        let commit_msg = format!("vcp({}): {}", task.task_id, task.title);
        run_git_local(&task.workspace_path, &["commit", "-m", &commit_msg])?;
        index_rollback_guard.mark_committed();
        let commit_hash = run_git_local(&task.workspace_path, &["rev-parse", "--short=12", "HEAD"])
            .unwrap_or_else(|_| "HEAD".into())
            .trim()
            .to_string();

        let summary = format!(
            "VCP Local Commit {} — '{}' ({} scoped file(s): {}; remote sync/push never executed).",
            commit_hash,
            commit_msg,
            staged_files.len(),
            staged_files.join(", ")
        );
        self.register_verification_ref(VerificationReferenceRecord {
            ref_id,
            candidate_id,
            workspace_path: task.workspace_path.clone(),
            author_slot: task.executor_slot.id_str().to_string(),
            verifier_slot: task.verifier_slot.id_str().to_string(),
            vcp_eligible: true,
            codex_accepted: true,
            summary: summary.clone(),
            created_at: Utc::now().to_rfc3339(),
        })?;
        let _ = self
            .store
            .append_journal("vcp", "VCP-LOCAL-COMMIT", &summary);
        let now_vcp = Utc::now().to_rfc3339();
        let vcp_artifact = ArtifactRegistryRecord {
            artifact_id: format!("art-vcp-{}", task.task_id),
            project_id: task.project_id.clone(),
            workspace_path: task.workspace_path.clone(),
            task_id: task.task_id.clone(),
            operation_id: String::new(),
            category: "Verification".into(),
            artifact_type: "vcp_commit".into(),
            title: format!("VCP Local Commit {} — {}", commit_hash, task.title),
            producer_slot: task.verifier_slot.id_str().to_string(),
            validity_status: "VCP Verified".into(),
            location_ref: format!("{} ({})", task.workspace_path, commit_hash),
            content_hash: sha256_bytes(task.verified_digest_json.as_bytes()),
            summary_md: format!(
                "{}\n\nVerified Candidate SHA-256 Manifest:\n{}",
                summary,
                format_digest_manifest_summary(&live_manifest)
            ),
            created_at: now_vcp.clone(),
            updated_at: now_vcp,
        };
        let _ = self.store.upsert_artifact_registry_record(&vcp_artifact);
        {
            let mut g = self.inner.lock().unwrap();
            g.upsert_artifact_in_memory(vcp_artifact);
            g.orchestration.control.last_feedback = summary.clone();
            g.sync_orchestration_snapshot();
            g.push_event("VCP-COMMIT", "VCP", summary.clone(), "Committed");
        }
        self.sync_task_bridge_docs(&task.task_id);
        self.emit();
        Ok(commit_hash)
    }

    pub fn select_orchestrated_task(&self, task_id: &str) -> Result<(), String> {
        let ctrl = {
            let mut g = self.inner.lock().unwrap();
            let Some(target_task) = g.orchestration.task(task_id).cloned() else {
                return Err(format!("Task '{}' not found.", task_id));
            };
            g.orchestration.control.active_task_id = task_id.to_string();
            // DEF-P5-03: Selecting a non-cancelled task resets terminal Cancelled control state to Idle
            // (preserving manual Paused and CancelRequested awaiting stop confirmation).
            let has_unconfirmed_interrupt = g
                .orchestration
                .operations
                .iter()
                .any(|o| o.state == OperationState::Interrupting && !o.stop_confirmed);
            if g.orchestration.control.control_state == OrchestrationControlState::Cancelled
                && !g.orchestration.control.manual_pause_active
                && !has_unconfirmed_interrupt
                && target_task.state != TaskState::Cancelled
            {
                g.orchestration.control.control_state = OrchestrationControlState::Idle;
                g.orchestration.control.last_feedback = format!(
                    "Selected {} ({}) — control reset from Cancelled -> Idle.",
                    target_task.task_id,
                    target_task.state.label()
                );
            }
            g.orchestration.control.updated_at = Utc::now().to_rfc3339();
            let ctrl = g.orchestration.control.clone();
            g.sync_orchestration_snapshot();
            ctrl
        };
        self.store.save_orchestration_control(&ctrl)?;
        self.emit();
        Ok(())
    }

    pub fn set_execution_mode(&self, mode: ExecutionMode) -> Result<ExecutionMode, String> {
        let ctrl = {
            let mut g = self.inner.lock().unwrap();
            if g.orchestration.control.active_execution_op_id.is_some() {
                return Err(
                    "Cannot change execution mode while an orchestrated operation is actively running; wait for safe boundary or Pause first.".into(),
                );
            }
            g.orchestration.control.execution_mode = mode;
            g.orchestration.control.last_feedback =
                format!("Execution mode set to {} (persisted; never auto-escalates).", mode.label());
            g.orchestration.control.updated_at = Utc::now().to_rfc3339();
            let ctrl = g.orchestration.control.clone();
            g.sync_orchestration_snapshot();
            g.push_event(
                "ORCH-MODE",
                "Orchestration",
                format!("Execution mode changed to {}", mode.label()),
                mode.code(),
            );
            ctrl
        };
        self.store.save_orchestration_control(&ctrl)?;
        if mode.auto_continues_after_operation() && !ctrl.active_task_id.is_empty() {
            let _ = self.v31_evaluate_auto_mode(&ctrl.active_task_id, None, true, true, "queued");
        }
        self.emit();
        Ok(mode)
    }

    /// Durable manual pause (`X.13 §§12–13`):
    /// Blocks all new dispatches immediately, persists `manual_pause_active = true` to SQLite,
    /// and truthfully distinguishes `PauseRequested` (when an active turn is still finishing)
    /// from `Paused` (safe boundary reached). Never auto-resumes on restart/reconnect/project switch!
    pub fn pause_orchestration(&self) -> Result<OrchestrationControlState, String> {
        let (prev_ctrl, state, ctrl) = {
            let mut g = self.inner.lock().unwrap();
            let prev_ctrl = g.orchestration.control.clone();
            let has_active = g.orchestration.control.active_execution_op_id.is_some()
                || g.snapshot.active_operations() > 0;
            g.orchestration.control.manual_pause_active = true;
            g.orchestration.control.control_state = if has_active {
                OrchestrationControlState::PauseRequested
            } else {
                OrchestrationControlState::Paused
            };
            g.orchestration.control.last_feedback = if has_active {
                "Pause Requested (finishing active turn — new dispatches blocked; persisted across restarts)."
                    .into()
            } else {
                "Paused (Manual) — new dispatches blocked until explicit Resume (persisted across restarts)."
                    .into()
            };
            g.orchestration.control.updated_at = Utc::now().to_rfc3339();
            let st = g.orchestration.control.control_state;
            let ctrl = g.orchestration.control.clone();
            g.sync_orchestration_snapshot();
            (prev_ctrl, st, ctrl)
        };
        if let Err(err) = self.store.save_orchestration_control(&ctrl) {
            let mut g = self.inner.lock().unwrap();
            g.orchestration.control = prev_ctrl;
            g.sync_orchestration_snapshot();
            return Err(err);
        }
        {
            let mut g = self.inner.lock().unwrap();
            g.push_event(
                "ORCH-PAUSE",
                "Orchestration",
                ctrl.last_feedback.clone(),
                state.label(),
            );
        }
        self.emit();
        Ok(state)
    }

    /// Explicit authorized Resume (`X.13 §13`, `Stage 4B AUD-22` atomic transaction + rollback):
    /// Revalidates recovery blockers (`Unknown` ops / `Uncertain` or `Suspended` holds);
    /// moves `WaitingQuota` operations back to `Queued` without resetting budgets or switching models.
    pub fn resume_orchestration(&self) -> Result<OrchestrationControlState, String> {
        let (prev_ctrl, prev_ops, prev_tasks, ctrl, resumed_ops, resumed_tasks) = {
            let mut g = self.inner.lock().unwrap();
            if g.orchestration
                .operations
                .iter()
                .any(|o| o.state == OperationState::Unknown)
                || g.governance.snapshot().ownerships.iter().any(|o| {
                    matches!(
                        o.state,
                        OwnershipState::UncertainReconciliationRequired | OwnershipState::Suspended
                    )
                })
            {
                return Err(
                    "Cannot resume while unresolved Unknown operations or Uncertain/Suspended workspace holds exist; reconcile first (X.13 UCM-R026)."
                        .into(),
                );
            }
            let prev_ctrl = g.orchestration.control.clone();
            let prev_ops = g.orchestration.operations.clone();
            let prev_tasks = g.orchestration.tasks.clone();
            let now = Utc::now().to_rfc3339();
            let mut rops = Vec::new();
            for op in &mut g.orchestration.operations {
                if op.state == OperationState::Waiting
                    && op.waiting_reason == Some(WaitingReason::WaitingQuota)
                {
                    op.state = OperationState::Queued;
                    op.waiting_reason = None;
                    op.blocker_reason.clear();
                    op.updated_at = now.clone();
                    rops.push(op.clone());
                }
            }
            let mut rtasks = Vec::new();
            for task in &mut g.orchestration.tasks {
                if matches!(task.state, TaskState::SuspendedQuota | TaskState::Paused) {
                    task.state = TaskState::Ready;
                    task.blocker_reason.clear();
                    task.updated_at = now.clone();
                    rtasks.push(task.clone());
                }
            }
            g.orchestration.control.manual_pause_active = false;
            g.orchestration.control.control_state = OrchestrationControlState::Idle;
            g.orchestration.control.last_feedback = format!(
                "Resumed explicitly by Product Authority ({} waiting-quota op(s) re-queued; budgets preserved).",
                rops.len()
            );
            g.orchestration.control.updated_at = now.clone();
            let ctrl = g.orchestration.control.clone();
            g.sync_orchestration_snapshot();
            (prev_ctrl, prev_ops, prev_tasks, ctrl, rops, rtasks)
        };
        if let Err(err) = self
            .store
            .persist_resume_atomic(&resumed_ops, &resumed_tasks, &ctrl)
        {
            let mut g = self.inner.lock().unwrap();
            g.orchestration.control = prev_ctrl;
            g.orchestration.operations = prev_ops;
            g.orchestration.tasks = prev_tasks;
            g.sync_orchestration_snapshot();
            return Err(err);
        }
        {
            let mut g = self.inner.lock().unwrap();
            g.push_event(
                "ORCH-RESUME",
                "Orchestration",
                ctrl.last_feedback.clone(),
                "Resumed",
            );
        }
        self.emit();
        Ok(ctrl.control_state)
    }

    /// Scoped Cancellation (`X.13 §14`, `KL-P4-06`, `DEF-P5-03`):
    /// Scopes cancellation strictly to the active orchestrated task (`active_task_id`) and any
    /// currently in-flight operation (preserving other independent unstarted tasks), releases
    /// `Reserved` budget reservations on operations cancelled prior to execution, and if an active
    /// operation is running, marks it `Interrupting` (`stop_confirmed = false`) and sends native
    /// cancel signal WITHOUT prematurely marking `Cancelled` or releasing `ExclusiveWriter`!
    pub fn cancel_orchestration(&self) -> Result<OrchestrationControlState, String> {
        // Stage 4A (`AUD-17`, `AUD-24`): Check whether Codex (DA2) arbitration or 400ms retry backoff is active!
        let post_block_da2_only = {
            let mut g = self.inner.lock().unwrap();
            let vi = g.snapshot.app_settings.language.trim() != "en";
            if let Some(backoff_tx) = g.retry_backoff_cancel.take() {
                let _ = backoff_tx.send(());
            }
            g.snapshot.retry_backoff_in_flight = false;

            let is_da2 = g.snapshot.codex_mediating_permission || g.codex_da2_active;
            let has_active_exec = g.orchestration.control.active_execution_op_id.is_some()
                || g.orchestration
                    .operations
                    .iter()
                    .any(|o| o.state.is_in_flight());
            if is_da2 && !has_active_exec {
                g.codex_da2_active = false;
                g.snapshot.codex_mediating_permission = false;
                g.snapshot.codex_mediating_banner_text.clear();
                g.orchestration.control.manual_pause_active = false;
                g.orchestration.control.control_state = OrchestrationControlState::Idle;
                g.orchestration.control.last_feedback = if vi {
                    "Đã hủy lượt thẩm định Codex (DA2) — các nút xử lý đã sẵn sàng để bạn chọn lại.".into()
                } else {
                    "Cancelled Codex (DA2) arbitration — resolution actions are ready.".into()
                };
                g.orchestration.control.updated_at = Utc::now().to_rfc3339();
                let ctrl = g.orchestration.control.clone();
                g.sync_orchestration_snapshot();
                g.push_event(
                    "DA2-CANCEL",
                    "Codex DA2",
                    ctrl.last_feedback.clone(),
                    "Idle",
                );
                Some(ctrl)
            } else {
                None
            }
        };
        if let Some(ctrl) = post_block_da2_only {
            let _ = self.store.save_orchestration_control(&ctrl);
            self.cancel_active_turn(SlotId::Codex);
            // Restore Codex slot state immediately if its cancel token already fired or was mock-cancelled
            {
                let mut g = self.inner.lock().unwrap();
                let no_codex_cancel = !g.cancels.contains_key(&SlotId::Codex);
                let c_mut = g.snapshot.slot_mut(SlotId::Codex);
                if c_mut.current_assignment.contains("Codex (DA2)") && no_codex_cancel {
                    c_mut.operation_state = SlotOperationState::Idle;
                    c_mut.current_assignment = "Idle (Chief Supervisor)".into();
                }
            }
            self.emit();
            return Ok(ctrl.control_state);
        }

        let (active_slot, was_codex_mediating, ctrl, updated_ops, updated_tasks, released_reservations) = {
            let mut g = self.inner.lock().unwrap();
            let now = Utc::now().to_rfc3339();
            let was_codex_mediating =
                g.snapshot.codex_mediating_permission || g.codex_da2_active;
            if was_codex_mediating {
                g.codex_da2_active = false;
                g.snapshot.codex_mediating_permission = false;
                g.snapshot.codex_mediating_banner_text.clear();
            }
            let active_op_id = g.orchestration.control.active_execution_op_id.clone();
            let active_slot = g.orchestration.control.active_execution_owner_slot;
            let active_op_task_id = active_op_id
                .as_deref()
                .and_then(|oid| g.orchestration.operation(oid))
                .map(|o| o.task_id.clone());
            let scoped_task_id = if !g.orchestration.control.active_task_id.is_empty() {
                Some(g.orchestration.control.active_task_id.clone())
            } else {
                active_op_task_id
                    .clone()
                    .or_else(|| g.orchestration.tasks.first().map(|t| t.task_id.clone()))
            };

            let mut uops = Vec::new();
            let mut cancelled_op_ids: Vec<String> = Vec::new();
            let mut has_inflight_interrupt = false;
            for op in &mut g.orchestration.operations {
                let is_active_inflight =
                    Some(op.operation_id.as_str()) == active_op_id.as_deref()
                        || op.state.is_in_flight();
                let belongs_to_scoped_task = scoped_task_id
                    .as_deref()
                    .map(|tid| op.task_id == tid)
                    .unwrap_or(false)
                    || active_op_task_id
                        .as_deref()
                        .map(|tid| op.task_id == tid)
                        .unwrap_or(false);

                if is_active_inflight {
                    op.state = OperationState::Interrupting;
                    op.stop_confirmed = false; // KL-P4-06: cancel request != confirmed stop!
                    op.blocker_reason =
                        "Cancel requested; awaiting confirmed native turn termination (ownership retained)."
                            .into();
                    op.updated_at = now.clone();
                    uops.push(op.clone());
                    has_inflight_interrupt = true;
                } else if belongs_to_scoped_task
                    && (op.state.is_queue_dispatchable() || op.state == OperationState::Waiting)
                {
                    op.state = OperationState::Cancelled;
                    op.waiting_reason = None;
                    op.stop_confirmed = true;
                    op.blocker_reason = "Cancelled by user before dispatch.".into();
                    op.updated_at = now.clone();
                    cancelled_op_ids.push(op.operation_id.clone());
                    uops.push(op.clone());
                }
            }

            // Release any Reserved budget reservations on operations confirmed cancelled before execution
            let mut rel_res = Vec::new();
            let res_ids: Vec<String> = g
                .orchestration
                .budget_reservations
                .iter()
                .filter(|r| {
                    r.state == crate::orchestration::BudgetReservationState::Reserved
                        && cancelled_op_ids.contains(&r.operation_id)
                })
                .map(|r| r.reservation_id.clone())
                .collect();
            for rid in res_ids {
                if let Ok(rel) = g.orchestration.release_budget_reservation(&rid) {
                    rel_res.push(rel);
                }
            }

            // Scope task cancellation ONLY to the active task (preserving other independent tasks!)
            let mut utasks = Vec::new();
            if !has_inflight_interrupt {
                if let Some(ref tid) = scoped_task_id {
                    if let Some(task) = g.orchestration.task_mut(tid) {
                        if !matches!(task.state, TaskState::Completed | TaskState::Cancelled) {
                            task.state = TaskState::Cancelled;
                            task.blocker_reason = "Cancelled by Product Authority.".into();
                            task.updated_at = now.clone();
                            utasks.push(task.clone());
                        }
                    }
                }
            }

            g.orchestration.control.manual_pause_active = false;
            g.orchestration.control.control_state = if has_inflight_interrupt {
                OrchestrationControlState::CancelRequested
            } else {
                OrchestrationControlState::Cancelled
            };
            g.orchestration.control.last_feedback = if has_inflight_interrupt {
                "Cancel Requested — awaiting confirmed native turn stop (ExclusiveWriter retained until confirmed)."
                    .into()
            } else if let Some(ref tid) = scoped_task_id {
                format!(
                    "Cancelled {} safely (other queued tasks preserved; create or select a Ready task to continue).",
                    tid
                )
            } else {
                "Cancelled safely (no active writer; existing workspace files preserved without rollback)."
                    .into()
            };
            g.orchestration.control.updated_at = now.clone();
            let ctrl = g.orchestration.control.clone();
            g.sync_orchestration_snapshot();
            g.push_event(
                "ORCH-CANCEL",
                "Orchestration",
                ctrl.last_feedback.clone(),
                ctrl.control_state.label(),
            );
            (
                active_slot,
                was_codex_mediating,
                ctrl,
                uops,
                utasks,
                rel_res,
            )
        };
        for op in &updated_ops {
            let _ = self.store.upsert_orchestration_operation(op);
        }
        for t in &updated_tasks {
            let _ = self.store.upsert_orchestrated_task(t);
        }
        for r in &released_reservations {
            let _ = self.store.upsert_orchestration_budget_reservation(r);
        }
        self.store.save_orchestration_control(&ctrl)?;
        self.emit();

        if was_codex_mediating {
            self.cancel_active_turn(SlotId::Codex);
        }
        if let Some(slot) = active_slot {
            self.cancel_active_turn(slot);
        }
        Ok(ctrl.control_state)
    }

    pub fn evaluate_handover_for_operation(
        &self,
        op_id: &str,
        require_live_connection: bool,
    ) -> HandoverEvaluation {
        self.orch_ctx()
            .evaluate_handover_for_operation(op_id, require_live_connection)
    }

    /// Atomic Dispatch Critical Section (`KL-P4-04`) + Durable Pre-Dispatch Intent + Rollback.
    #[cfg(test)]
    pub fn dispatch_orchestrated_operation_atomic(
        &self,
        op_id: &str,
        require_live_connection: bool,
        fail_intent_persist_for_test: bool,
    ) -> Result<DispatchedOperationHandle, String> {
        self.orch_ctx().dispatch_orchestrated_operation_atomic(
            op_id,
            require_live_connection,
            fail_intent_persist_for_test,
        )
    }

    /// Marks a dispatched operation as actively `Running` once the native adapter accepts the turn.
    #[cfg(test)]
    pub fn mark_operation_running(
        &self,
        op_id: &str,
        attempt_id: &str,
        native_turn_id: &str,
    ) -> Result<(), String> {
        self.orch_ctx()
            .mark_operation_running(op_id, attempt_id, native_turn_id)
    }

    /// Deterministic completion / interruption / failure / quota-wait handler (`X.6 §§10–14`, `KL-P4-06`).
    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub fn finalize_orchestrated_operation(
        &self,
        op_id: &str,
        attempt_id: &str,
        end_kind: TurnEndKind,
        evidence_summary: String,
        error_detail: Option<String>,
        quota_reset_at: Option<String>,
        confirmed_stop: bool,
        budget_reservation_id: Option<&str>,
    ) -> Result<OperationState, String> {
        self.orch_ctx().finalize_orchestrated_operation(
            op_id,
            attempt_id,
            end_kind,
            evidence_summary,
            error_detail,
            quota_reset_at,
            confirmed_stop,
            budget_reservation_id,
            false,
        )
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub fn finalize_orchestrated_operation_with_zero_change_gate(
        &self,
        op_id: &str,
        attempt_id: &str,
        end_kind: TurnEndKind,
        evidence_summary: String,
        error_detail: Option<String>,
        quota_reset_at: Option<String>,
        confirmed_stop: bool,
        budget_reservation_id: Option<&str>,
    ) -> Result<OperationState, String> {
        self.orch_ctx().finalize_orchestrated_operation(
            op_id,
            attempt_id,
            end_kind,
            evidence_summary,
            error_detail,
            quota_reset_at,
            confirmed_stop,
            budget_reservation_id,
            true,
        )
    }
}

impl OrchestrationRuntimeCtx {
    fn emit(&self) {
        let snap = {
            let mut g = self.inner.lock().unwrap();
            g.sync_v4_snapshot();
            g.snapshot.clone()
        };
        (self.on_update)(snap);
    }

    #[allow(dead_code)]
    fn persist_slot(&self, slot_id: SlotId, workspace: &str) {
        let rec = {
            let g = self.inner.lock().unwrap();
            g.snapshot.slot(slot_id).to_persisted(workspace)
        };
        let _ = self.store.upsert_slot(&rec);
    }

    /// Atomic Dispatch Critical Section (`KL-P4-04`) + Durable Pre-Dispatch Intent + Rollback:
    /// Combines `HG-01..HG-07` + `governance.evaluate` + `consume_if_once` + `ActiveExecutionOwner`
    /// claim + `acquire_ownership` (for write-capable ops) + budget reservation + durable SQLite
    /// `persist_dispatch_intent_atomic` inside **ONE** `RuntimeInner` mutex acquisition!
    /// If durable SQLite persistence fails, rolls back ALL in-memory mutations immediately.
    fn dispatch_orchestrated_operation_atomic(
        &self,
        op_id: &str,
        require_live_connection: bool,
        fail_intent_persist_for_test: bool,
    ) -> Result<DispatchedOperationHandle, String> {
        // Capture read-only pre-dispatch workspace snapshot & candidate SHA-256 digests BEFORE acquiring the mutex
        // so file hashing / read-only git status never stalls other threads (`KL-P4-06`).
        let (snap_target, digest_target) = {
            let g = self.inner.lock().unwrap();
            let pair = g.orchestration.operation(op_id).and_then(|op| {
                g.orchestration
                    .task(&op.task_id)
                    .map(|t| (op.kind, t.workspace_path.clone(), t.target_paths.clone()))
            });
            match pair {
                Some((kind, ws_p, paths)) if kind.is_write_capable() => {
                    (Some((ws_p, paths)), None)
                }
                Some((
                    OperationKind::IndependentVerification | OperationKind::TechnicalReview,
                    ws_p,
                    paths,
                )) => (None, Some((ws_p, paths))),
                _ => (None, None),
            }
        };
        let pre_snapshot_json = match snap_target {
            Some((ws_p, paths)) => {
                let snap = capture_workspace_snapshot(&ws_p, &paths);
                serde_json::to_string(&snap).unwrap_or_default()
            }
            None => String::new(),
        };
        let dispatch_candidate_digests = match digest_target {
            Some((ws_p, paths)) => {
                compute_target_files_digest_manifest(&ws_p, &paths).unwrap_or_default()
            }
            None => std::collections::BTreeMap::new(),
        };
        let dispatch_candidate_json = if dispatch_candidate_digests.is_empty() {
            String::new()
        } else {
            serde_json::to_string(&dispatch_candidate_digests).unwrap_or_default()
        };

        let result = {
            let mut g = self.inner.lock().unwrap();
            let op_snapshot = g
                .orchestration
                .operation(op_id)
                .cloned()
                .ok_or_else(|| format!("Operation '{}' not found.", op_id))?;
            let task_snapshot = g
                .orchestration
                .task(&op_snapshot.task_id)
                .cloned()
                .ok_or_else(|| format!("Parent task '{}' not found.", op_snapshot.task_id))?;

            let slot_id = op_snapshot.slot_id;
            let (slot_op_state, slot_connected, slot_assigned_role, slot_session_id, slot_gen) = {
                let s = g.snapshot.slot(slot_id);
                let sid = if !s.active_session_id.is_empty() {
                    s.active_session_id.clone()
                } else {
                    s.selected_session_id.clone()
                };
                (
                    s.operation_state,
                    s.connection_state == SlotConnectionState::Connected,
                    s.assigned_role,
                    sid,
                    s.session_generation,
                )
            };

            // 1. Evaluate all 7 handover gates (`HG-01`..`HG-07`) atomically inside lock
            let any_slot_busy = g.any_slot_turn_active();
            let hg_eval = g.orchestration.evaluate_handover_gates(
                op_id,
                &g.governance,
                slot_op_state,
                slot_connected,
                slot_assigned_role,
                &slot_session_id,
                slot_gen,
                &g.snapshot.budgets,
                require_live_connection,
                any_slot_busy,
            );
            g.orchestration.last_handover_eval = Some(hg_eval.clone());
            if !hg_eval.all_passed {
                let blocker = hg_eval
                    .first_blocker
                    .unwrap_or_else(|| "Handover gate blocked dispatch.".into());
                if let Some(op_m) = g.orchestration.operation_mut(op_id) {
                    if blocker.contains("ApprovalRequired") || blocker.contains("Waiting for Approval") {
                        op_m.state = OperationState::Waiting;
                        op_m.waiting_reason = Some(WaitingReason::WaitingApproval);
                    } else if blocker.contains("Reassessment") {
                        op_m.state = OperationState::Waiting;
                        op_m.waiting_reason = Some(WaitingReason::WaitingReassessment);
                    } else if op_m.state.is_queue_dispatchable() {
                        op_m.state = OperationState::Blocked;
                    }
                    op_m.blocker_reason = blocker.clone();
                    op_m.updated_at = Utc::now().to_rfc3339();
                }
                g.orchestration.control.last_feedback = blocker.clone();
                g.sync_orchestration_snapshot();
                return Err(blocker);
            }

            // 2. Deterministic Governance evaluation inside the SAME atomic lock
            let gov_action = if op_snapshot.kind.is_write_capable() {
                GovernanceAction::WriteWorkspaceSource {
                    target_paths: task_snapshot.target_paths.clone(),
                }
            } else {
                GovernanceAction::ReadWorkspace {
                    target_paths: task_snapshot.target_paths.clone(),
                }
            };
            // Fix 2 (`IX`, `X.5`, `X.6`): Evaluate operation-scoped governance role (`op_snapshot.role`),
            // except on `SlotId::Codex` (`CSG10`) where explicit operator slot-role assignment is honored.
            let eval_role = if op_snapshot.kind.is_write_capable() {
                if slot_id == SlotId::Codex {
                    slot_assigned_role
                } else if op_snapshot.role.is_allowed_for_slot(slot_id) {
                    op_snapshot.role
                } else {
                    slot_assigned_role
                }
            } else {
                op_snapshot.role
            };
            let gov_req = EvaluationRequest {
                acting_slot: slot_id,
                assigned_role: eval_role,
                action: gov_action,
                project_id: task_snapshot.project_id.clone(),
                workspace_path: task_snapshot.workspace_path.clone(),
                task_id: task_snapshot.task_id.clone(),
                session_id: slot_session_id.clone(),
                session_generation: slot_gen,
                slot_operation_state: slot_op_state,
                is_slot_connected: slot_connected,
                vcp_evidence: None,
                has_independent_verification_evidence: false,
                has_active_orchestrated_assignment: g
                    .orchestration
                    .slot_has_active_assignment(slot_id),
            };
            let gov_eval = g.governance.evaluate(&gov_req);
            if gov_eval.outcome != PermissionOutcome::Allowed {
                let reason = format!(
                    "Governance {} ({}): {}",
                    gov_eval.outcome.label(),
                    gov_eval.rule_refs.join(", "),
                    gov_eval.explanation
                );
                g.sync_governance_snapshot();
                return Err(reason);
            }

            // Capture rollback snapshots BEFORE mutating in-memory state (`KL-P4-04`)
            let prev_control = g.orchestration.control.clone();
            let prev_task = task_snapshot.clone();
            let prev_op = op_snapshot.clone();
            let prev_slot_role = g.snapshot.slot(slot_id).assigned_role;
            let prev_slot_op_state = g.snapshot.slot(slot_id).operation_state;
            let prev_slot_last_op = g.snapshot.slot(slot_id).last_operation_id.clone();
            let prev_slot_assign = g.snapshot.slot(slot_id).current_assignment.clone();

            // 3. Consume `Once` approval if matched (recording previous status for rollback)
            let consumed_once = gov_eval
                .matched_approval_id
                .as_deref()
                .and_then(|aid| g.governance.consume_if_once_with_prev(aid));

            // 4. Acquire `ExclusiveWriter` ONLY if write-capable (`Survey`/`Verify`/`Review` hold
            //    execution ownership WITHOUT acquiring write ownership — `X.6 §9.1`)
            let acquired_ownership = if op_snapshot.kind.is_write_capable() {
                match g.governance.acquire_ownership(
                    &task_snapshot.workspace_path,
                    task_snapshot.target_paths.clone(),
                    slot_id,
                    eval_role,
                    slot_gen,
                    &task_snapshot.task_id,
                    OwnershipMode::ExclusiveWriter,
                ) {
                    Ok(rec) => Some(rec),
                    Err(e) => {
                        if let Some((ref ap, prev_st)) = consumed_once {
                            g.governance
                                .rollback_once_consumption(&ap.approval_id, prev_st);
                        }
                        return Err(e);
                    }
                }
            } else {
                None
            };

            // 5. Build prompt, Assignment, ExecutionAttempt (`attempt_index` increments on retries
            //    while preserving `operation_id`!), ParticipationRecord, and optional BudgetReservation
            let now = Utc::now().to_rfc3339();
            let attempt_index = (g.orchestration.attempts_for_operation(op_id).len() as i32) + 1;
            let attempt_id = format!("ATT-{}-{:02}", &op_id[op_id.len().saturating_sub(6)..], attempt_index);
            let lang = g.snapshot.app_settings.language.clone();
            let (assembly_mode, mut prompt_text) = g
                .orchestration
                .assemble_operation_dispatch_prompt(
                    op_id,
                    &g.governance,
                    eval_role,
                    &slot_session_id,
                    slot_gen,
                    &dispatch_candidate_digests,
                    &lang,
                )
                .unwrap_or_else(|_| {
                    (
                        crate::orchestration::PromptAssemblyMode::Full,
                        task_snapshot.objective.clone(),
                    )
                });
            // V4.0 §7.2–§7.3: Prepend validated 7-layer ContextPackage / compact ContextDelta
            // + concise inter-agent directive protocol strictly scoped to (project_id, task_id)!
            let is_new_or_first_turn = attempt_index <= 1 || assembly_mode == crate::orchestration::PromptAssemblyMode::Full;
            let dispatch_role = v4_router::slot_to_department_role(slot_id);
            let (_ctx_rev, v4_ctx_block) = v4_router::build_and_deliver_context_block_locked(
                &mut g,
                &self.store,
                &task_snapshot.task_id,
                op_id,
                &attempt_id,
                dispatch_role,
                &slot_session_id,
                is_new_or_first_turn,
                "",
                &task_snapshot.target_paths,
            );
            if !v4_ctx_block.trim().is_empty() {
                let mut combined = String::with_capacity(v4_ctx_block.len() + prompt_text.len() + 4);
                combined.push_str(&v4_ctx_block);
                combined.push('\n');
                combined.push_str(&prompt_text);
                prompt_text = combined;
            }
            // V4.0 §15.1: Attach verified task image references into wire prefix so every role knows exact host paths!
            let task_images = v4_router::resolve_task_image_attachments_locked(&g, &task_snapshot.task_id);
            if !task_images.is_empty() {
                let img_prefix = crate::runtime::chat_images::build_chat_image_wire_prefix(&task_images);
                prompt_text = format!("{}{}", img_prefix, prompt_text);
            }
            if op_snapshot.kind.is_write_capable() {
                if let Err(scope_err) =
                    OrchestrationEngine::verify_dispatch_packet_matches_target_scope(
                        &task_snapshot,
                        &prompt_text,
                    )
                {
                    if let Some((ref ap, prev_st)) = consumed_once {
                        g.governance
                            .rollback_once_consumption(&ap.approval_id, prev_st);
                    }
                    if let Some(ref own) = acquired_ownership {
                        let _ = g.governance.release_slot_ownerships(slot_id);
                        let _ = own;
                    }
                    return Err(scope_err);
                }
            }
            // Stage 3.8 §1.1: On authorized retries (`attempt_index >= 2`), append the authoritative
            // host permission update block (ONLY after HG-07, governance.evaluate, and ExclusiveWriter
            // acquisition have deterministically succeeded!) so an existing native CLI session never
            // self-censors due to stale `"user denied permission"` messages from an earlier turn.
            if attempt_index >= 2 {
                let (extra_write_paths, approved_delete_paths, approved_cmds) = g
                    .task_dynamic_grants
                    .get(&task_snapshot.task_id)
                    .and_then(|arc| arc.lock().ok())
                    .map(|dg| {
                        (
                            dg.extra_approved_write_paths.clone(),
                            dg.approved_delete_paths.clone(),
                            dg.approved_command_patterns
                                .iter()
                                .map(|c| c.normalized_command.clone())
                                .collect::<Vec<_>>(),
                        )
                    })
                    .unwrap_or_default();
                if let Some(unlock_block) =
                    crate::orchestration::build_rerun_permission_unlock_directive(
                        attempt_index,
                        op_snapshot.kind,
                        &task_snapshot.target_paths,
                        &extra_write_paths,
                        &approved_cmds,
                        &lang,
                    )
                {
                    prompt_text.push_str("\n\n");
                    prompt_text.push_str(&unlock_block);
                }
                if op_snapshot.kind.is_write_capable() && !approved_delete_paths.is_empty() {
                    prompt_text.push_str(&format!(
                        "\n- Newly unlocked single-file deletion path(s) (Product Authority DA3 approved; original file(s) already backed up safely to .bridge/trash/{}/): {}. You are authorized to delete ONLY these exact file(s) now (via delete_file or single-file Remove-Item) to complete the step objective.",
                        task_snapshot.task_id,
                        approved_delete_paths.join(", ")
                    ));
                }
            }
            let prompt_digest = sha256_bytes(prompt_text.as_bytes());

            let budget_res = if op_snapshot.kind == OperationKind::ReviseImplementation {
                let budgets_clone = g.snapshot.budgets.clone();
                match g.orchestration.reserve_budget(
                    "implementation_revision",
                    op_id,
                    &attempt_id,
                    &budgets_clone,
                ) {
                    Ok(res) => Some(res),
                    Err(e) => {
                        if let Some(ref own) = acquired_ownership {
                            g.governance.rollback_ownership(&own.ownership_id);
                        }
                        if let Some((ref ap, prev_st)) = consumed_once {
                            g.governance
                                .rollback_once_consumption(&ap.approval_id, prev_st);
                        }
                        return Err(e);
                    }
                }
            } else {
                None
            };

            let assignment = TaskAssignment {
                assignment_id: format!("asg-{}", &Uuid::new_v4().to_string()[..8]),
                task_id: task_snapshot.task_id.clone(),
                role: eval_role,
                slot_id,
                native_session_id: slot_session_id.clone(),
                session_generation: slot_gen,
                scope_paths: task_snapshot.target_paths.clone(),
                authority_tier: AuthorityTier::default_for_slot(slot_id),
                active: true,
                created_at: now.clone(),
                updated_at: now.clone(),
            };
            g.orchestration.assignments.insert(0, assignment.clone());

            let attempt = ExecutionAttempt {
                attempt_id: attempt_id.clone(),
                operation_id: op_id.to_string(),
                attempt_index,
                slot_id,
                native_session_id: slot_session_id.clone(),
                session_generation: slot_gen,
                native_turn_id: String::new(),
                state: OperationState::Dispatching,
                prompt_digest: prompt_digest[..16].to_string(),
                outcome_summary: String::new(),
                error_detail: String::new(),
                stop_confirmed: false,
                started_at: now.clone(),
                ended_at: String::new(),
            };
            g.orchestration.attempts.insert(0, attempt.clone());

            let participation = g.orchestration.record_participation(
                &task_snapshot.task_id,
                slot_id,
                &slot_session_id,
                slot_gen,
                op_snapshot.kind.participation_role(),
                op_id,
            );

            // Claim ActiveExecutionOwner & transition operation/task to Dispatching/InProgress
            g.orchestration.control.active_execution_owner_slot = Some(slot_id);
            g.orchestration.control.active_execution_op_id = Some(op_id.to_string());
            g.orchestration.control.control_state = OrchestrationControlState::Running;
            if slot_id == SlotId::Flexible {
                g.orchestration.control.flexible_context_state =
                    FlexibleSlotContextState::DirtyAssigned;
                g.orchestration.control.flexible_last_task_id = task_snapshot.task_id.clone();
            }
            g.orchestration.control.last_feedback = format!(
                "Dispatched {} ({}) to {} [attempt #{}]",
                op_id,
                op_snapshot.kind.short_label(),
                slot_id.display_name(),
                attempt_index
            );
            g.orchestration.control.updated_at = now.clone();

            if let Some(op_m) = g.orchestration.operation_mut(op_id) {
                op_m.assignment_id = assignment.assignment_id.clone();
                op_m.state = OperationState::Dispatching;
                op_m.waiting_reason = None;
                op_m.blocker_reason.clear();
                op_m.stop_confirmed = false;
                if !pre_snapshot_json.is_empty() {
                    op_m.pre_snapshot_json = pre_snapshot_json.clone();
                }
                let hreq_tag = op_m
                    .assembly_mode
                    .split(';')
                    .find(|p| p.starts_with("helium_req:"))
                    .map(ToString::to_string);
                let mut mode_parts = vec![assembly_mode.as_str().to_string()];
                if let Some(sm) = op_m.effective_step_mode() {
                    mode_parts.push(format!("step_mode:{}", sm));
                }
                if let Some(hr) = hreq_tag {
                    mode_parts.push(hr);
                }
                op_m.assembly_mode = mode_parts.join(";");
                op_m.dispatched_prompt = prompt_text.clone();
                if !dispatch_candidate_json.is_empty() {
                    op_m.candidate_fingerprint_json = dispatch_candidate_json.clone();
                }
                op_m.updated_at = now.clone();
            }
            if let Some(task_m) = g.orchestration.task_mut(&task_snapshot.task_id) {
                task_m.state = TaskState::InProgress;
                task_m.blocker_reason.clear();
                task_m.updated_at = now.clone();
            }

            {
                let s = g.snapshot.slot_mut(slot_id);
                if slot_id != SlotId::Codex && op_snapshot.role.is_allowed_for_slot(slot_id) {
                    s.assigned_role = op_snapshot.role;
                }
                s.current_assignment = format!("{} · {}", task_snapshot.task_id, op_snapshot.kind.short_label());
                s.last_operation_id = op_id.to_string();
                if require_live_connection {
                    s.operation_state = SlotOperationState::Sending;
                }
            }

            let committed_ctrl = g.orchestration.control.clone();
            let committed_task = g.orchestration.task(&task_snapshot.task_id).unwrap().clone();
            let committed_op = g.orchestration.operation(op_id).unwrap().clone();
            let slot_rec = if require_live_connection {
                Some(g.snapshot.slot(slot_id).to_persisted(&task_snapshot.workspace_path))
            } else {
                None
            };

            g.sync_governance_snapshot();
            g.sync_orchestration_snapshot();

            (
                prev_control,
                prev_task,
                prev_op,
                prev_slot_role,
                prev_slot_op_state,
                prev_slot_last_op,
                prev_slot_assign,
                committed_ctrl,
                committed_task,
                committed_op,
                assignment,
                attempt,
                participation,
                acquired_ownership,
                consumed_once,
                budget_res,
                slot_rec,
                slot_id,
                attempt_index,
                op_snapshot,
                task_snapshot,
                prompt_text,
                attempt_id,
            )
        };

        // 6. Stage 4B (`AUD-08`): Run durable SQLite pre-dispatch intent commit OUTSIDE `self.inner.lock()`!
        // Because `active_execution_op_id = Some(op_id)` and `OperationState::Dispatching` are already set,
        // `has_any_orchestration_busy()` and `HG-03` reject any concurrent dispatch while SQLite commits.
        let persist_res = if fail_intent_persist_for_test {
            Err("Simulated durable pre-dispatch intent persistence failure (KL-P4-04 rollback test).".into())
        } else {
            self.store.persist_dispatch_intent_atomic(
                &result.7,
                &result.8,
                &result.10,
                &result.9,
                &result.11,
                Some(&result.12),
                result.13.as_ref(),
                result.14.as_ref().map(|(ap, _)| ap),
                result.15.as_ref(),
                result.16.as_ref(),
            )
        };

        let (
            prev_control,
            prev_task,
            prev_op,
            prev_slot_role,
            prev_slot_op_state,
            prev_slot_last_op,
            prev_slot_assign,
            _committed_ctrl,
            _committed_task,
            _committed_op,
            assignment,
            attempt,
            participation,
            acquired_ownership,
            consumed_once,
            budget_res,
            _slot_rec,
            slot_id,
            attempt_index,
            op_snapshot,
            task_snapshot,
            prompt_text,
            attempt_id,
        ) = result;

        if let Err(err) = persist_res {
            // ATOMIC ROLLBACK of all in-memory state (`KL-P4-04`)!
            let mut g = self.inner.lock().unwrap();
            g.orchestration.control = prev_control;
            if let Some(t) = g.orchestration.task_mut(&prev_task.task_id) {
                *t = prev_task;
            }
            if let Some(o) = g.orchestration.operation_mut(op_id) {
                *o = prev_op;
            }
            g.orchestration
                .assignments
                .retain(|a| a.assignment_id != assignment.assignment_id);
            g.orchestration
                .attempts
                .retain(|a| a.attempt_id != attempt.attempt_id);
            g.orchestration
                .participations
                .retain(|p| p.record_id != participation.record_id);
            if let Some(ref bres) = budget_res {
                g.orchestration
                    .budget_reservations
                    .retain(|b| b.reservation_id != bres.reservation_id);
            }
            if let Some(ref own) = acquired_ownership {
                g.governance.rollback_ownership(&own.ownership_id);
            }
            if let Some((ref ap, prev_st)) = consumed_once {
                g.governance
                    .rollback_once_consumption(&ap.approval_id, prev_st);
            }
            {
                let s = g.snapshot.slot_mut(slot_id);
                s.assigned_role = prev_slot_role;
                s.operation_state = prev_slot_op_state;
                s.last_operation_id = prev_slot_last_op;
                s.current_assignment = prev_slot_assign;
            }
            g.sync_governance_snapshot();
            g.sync_orchestration_snapshot();
            return Err(format!("Dispatch aborted (durable intent commit failed): {}", err));
        }

        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot.auto_transition_in_flight = false;
            g.push_event(
                "ORCH-DISP",
                slot_id.display_name(),
                format!(
                    "Committed pre-dispatch intent {} ({}, attempt #{})",
                    op_id,
                    op_snapshot.kind.short_label(),
                    attempt_index
                ),
                "Dispatching",
            );
        }

        let handle = DispatchedOperationHandle {
            operation_id: op_id.to_string(),
            task_id: task_snapshot.task_id,
            attempt_id,
            attempt_index,
            slot_id,
            kind: op_snapshot.kind,
            ownership_id: acquired_ownership.map(|o| o.ownership_id),
            budget_reservation_id: budget_res.map(|b| b.reservation_id),
            prompt_text,
        };

        self.emit();
        Ok(handle)
    }

    /// Marks a dispatched operation as actively `Running` once the native adapter accepts the turn.
    fn mark_operation_running(
        &self,
        op_id: &str,
        attempt_id: &str,
        native_turn_id: &str,
    ) -> Result<(), String> {
        let (op_rec, att_rec) = {
            let mut g = self.inner.lock().unwrap();
            let now = Utc::now().to_rfc3339();
            let op_rec = if let Some(op) = g.orchestration.operation_mut(op_id) {
                if op.state == OperationState::Dispatching {
                    op.state = OperationState::Running;
                    op.updated_at = now.clone();
                }
                Some(op.clone())
            } else {
                None
            };
            let att_rec = if let Some(att) = g
                .orchestration
                .attempts
                .iter_mut()
                .find(|a| a.attempt_id == attempt_id)
            {
                if att.state == OperationState::Dispatching {
                    att.state = OperationState::Running;
                }
                if !native_turn_id.is_empty() {
                    att.native_turn_id = native_turn_id.to_string();
                }
                Some(att.clone())
            } else {
                None
            };
            g.sync_orchestration_snapshot();
            (op_rec, att_rec)
        };
        if let Some(op) = op_rec {
            let _ = self.store.upsert_orchestration_operation(&op);
        }
        if let Some(att) = att_rec {
            let _ = self.store.upsert_orchestration_attempt(&att);
        }
        self.emit();
        Ok(())
    }

    /// Deterministic completion / interruption / failure / quota-wait handler (`X.6 §§10–14`, `KL-P4-06`, `UNI-R044`).
    #[allow(clippy::too_many_arguments)]
    fn finalize_orchestrated_operation(
        &self,
        op_id: &str,
        attempt_id: &str,
        end_kind: TurnEndKind,
        evidence_summary: String,
        error_detail: Option<String>,
        quota_reset_at: Option<String>,
        confirmed_stop: bool,
        budget_reservation_id: Option<&str>,
        enforce_zero_change_implement_gate: bool,
    ) -> Result<OperationState, String> {
        // V4.0 §8.2: Route authenticated inter-agent directives (`[RESEARCH_REQUEST]`, `[PERMISSION_REQUEST]`, etc.)
        let mut emitted_research_reqs: Vec<crate::orchestration::v4_department::AgentMessageEnvelope> = Vec::new();
        let mut finalized_slot_session_id = String::new();
        if confirmed_stop && end_kind == TurnEndKind::Completed && !evidence_summary.trim().is_empty() {
            let dir_meta = {
                let g = self.inner.lock().unwrap();
                g.orchestration.operation(op_id).map(|o| {
                    let sv = g.snapshot.slot(o.slot_id);
                    let sid = if !sv.active_session_id.trim().is_empty() {
                        sv.active_session_id.clone()
                    } else {
                        sv.selected_session_id.clone()
                    };
                    (o.slot_id, o.task_id.clone(), o.operation_id.clone(), sid)
                })
            };
            if let Some((slot_id, tid, step_ref, sess_id)) = dir_meta {
                finalized_slot_session_id = sess_id.clone();
                let emitted_dirs = v4_router::process_agent_turn_directives_shared(
                    &self.inner,
                    &self.store,
                    &self.on_update,
                    slot_id,
                    &tid,
                    &step_ref,
                    attempt_id,
                    &sess_id,
                    &evidence_summary,
                );
                emitted_research_reqs = emitted_dirs
                    .into_iter()
                    .filter(|m| {
                        m.kind == crate::orchestration::v4_department::AgentMessageKind::ResearchRequest
                    })
                    .collect();
            }
        }
        // Capture read-only machine-observed post-operation workspace snapshot + candidate SHA-256 digests outside mutex (`KL-P4-06`)
        let (post_target, finalize_digest_target) = {
            let g = self.inner.lock().unwrap();
            let info = g.orchestration.operation(op_id).and_then(|op| {
                g.orchestration.task(&op.task_id).map(|t| {
                    (
                        op.kind,
                        t.workspace_path.clone(),
                        t.target_paths.clone(),
                        op.pre_snapshot_json.clone(),
                    )
                })
            });
            match info {
                Some((kind, ws_p, paths, pre_json)) if kind.is_write_capable() => {
                    (Some((ws_p.clone(), paths.clone(), pre_json)), Some((ws_p, paths)))
                }
                Some((
                    OperationKind::IndependentVerification | OperationKind::TechnicalReview,
                    ws_p,
                    paths,
                    _,
                )) => (None, Some((ws_p, paths))),
                _ => (None, None),
            }
        };
        let (post_snapshot_json, diff_summary, changed_target_files) = match post_target {
            Some((ws_p, paths, pre_json)) => {
                let post = capture_workspace_snapshot(&ws_p, &paths);
                let (diff, changed_list) =
                    match serde_json::from_str::<WorkspaceObservationSnapshot>(&pre_json) {
                        Ok(pre) => {
                            let cmp = compare_workspace_snapshots(&pre, &post);
                            (cmp.summary, cmp.changed_targets)
                        }
                        Err(_) => (post.summary_line(), Vec::new()),
                    };
                (serde_json::to_string(&post).unwrap_or_default(), diff, changed_list)
            }
            None => (String::new(), String::new(), Vec::new()),
        };
        let finalized_candidate_digests = match finalize_digest_target {
            Some((ws_p, paths)) => {
                compute_target_files_digest_manifest(&ws_p, &paths).unwrap_or_default()
            }
            None => std::collections::BTreeMap::new(),
        };
        let finalized_candidate_json = if finalized_candidate_digests.is_empty() {
            String::new()
        } else {
            serde_json::to_string(&finalized_candidate_digests).unwrap_or_default()
        };

        let (
            final_state,
            ctrl_rec,
            task_rec,
            op_rec,
            att_rec,
            assign_rec,
            updated_ownerships,
            updated_bres,
            updated_budget,
            revision_cycle_ops,
            created_scope_approval,
            superseded_task_for_store,
            artifact_for_store,
            checkpoint_for_store,
            proposal_for_store,
            slot_id_for_persist,
            ws_for_persist,
        ) = {
            let mut g = self.inner.lock().unwrap();
            let now = Utc::now().to_rfc3339();
            let mut checkpoint_for_store: Option<crate::orchestration::v31_hardening::ResumeCheckpoint> = None;
            let mut proposal_for_store: Option<crate::orchestration::v31_hardening::CodexProposalRecord> = None;
            let op_before = g
                .orchestration
                .operation(op_id)
                .cloned()
                .ok_or_else(|| format!("Operation '{}' not found.", op_id))?;
            let slot_id = op_before.slot_id;
            let task_id = op_before.task_id.clone();
            let (ws_path, target_paths_for_msg) = g
                .orchestration
                .task(&task_id)
                .map(|t| (t.workspace_path.clone(), t.target_paths.clone()))
                .unwrap_or_default();
            let lang_vi_outer = g
                .snapshot
                .app_settings
                .language
                .trim()
                .eq_ignore_ascii_case("vi");

            let mut updated_ownerships: Vec<WorkspaceOwnershipRecord> = Vec::new();
            let mut updated_bres: Option<BudgetReservation> = None;
            let mut updated_budget: Option<PersistedBudgetRecord> = None;

            // Stage 3.6 §2.2.2: If Tier 2 `Codex (DA2)` or fallback parked this turn for `DA3` User review
            // (`pending_user_escalation_reasons` non-empty), park cleanly in `OperationState::Blocked`
            // (zero `Implementation Revision` budget burn, 3-button post-block resolution banner unlocked!).
            let parked_user_escalation_reason = if confirmed_stop {
                g.pending_user_escalation_reasons.remove(op_id)
            } else {
                None
            };

            // Fix 4 (`IV.9 AC-R01`, `VI.8 VAR06`, `X.22 UNI-R044`):
            // Zero-Change `ImplementChange` Gate on live workspace turns:
            // If a live `ImplementChange` finishes `TurnEndKind::Completed` with `0` modified target files
            // on disk (`changed_target_files.is_empty()` across real pre/post snapshots), transition to
            // `OperationState::Blocked` (re-dispatchable via `Run Step`, halting auto-progression before
            // `Carbon` verification to save tokens!) instead of falsely marking `Completed`!
            // Packaging steps (`assembly_mode == "step_mode:package"`) complete via exit code 0 +
            // artifact/SHA-256 evidence report without requiring source file diffs.
            let ev_trimmed_for_gate = evidence_summary.trim();
            let has_real_turn_report = !ev_trimmed_for_gate.is_empty()
                && !(ev_trimmed_for_gate.starts_with(&op_before.operation_id)
                    && ev_trimmed_for_gate.contains(" ended with "));
            let is_package_step = op_before.has_step_mode("package");
            let is_diagnostic_step = op_before.has_step_mode("diagnostic");
            // V4.0 §3.1 P1: Allow dynamic Helium `ResearchRequest` at ANY point during execution —
            // including AFTER the executor has already modified files on disk!
            // Deduplicate by content hash (task_id + op_id + normalized summary/body), cap <= 6 per op.
            let parent_hreq_prefix = format!("{}-HREQ-", op_id);
            let existing_hreq_count = g
                .orchestration
                .operations
                .iter()
                .filter(|o| o.operation_id.starts_with(&parent_hreq_prefix))
                .count();
            let mut new_research_reqs_to_spawn: Vec<(
                crate::orchestration::v4_department::AgentMessageEnvelope,
                String,
            )> = Vec::new();
            let mut dedup_hashes_seen: std::collections::HashSet<String> = g
                .orchestration
                .operations
                .iter()
                .filter(|o| o.operation_id.starts_with(&parent_hreq_prefix))
                .filter_map(|o| {
                    o.assembly_mode
                        .split(';')
                        .find_map(|p| p.strip_prefix("helium_req:"))
                })
                .filter_map(|rid| g.v4.agent_messages.iter().find(|m| m.message_id == rid))
                .map(|m| {
                    crate::orchestration::workspace::sha256_bytes(
                        format!(
                            "{}\n{}\n{}\n{}",
                            task_id,
                            op_id,
                            m.summary.trim().to_ascii_lowercase(),
                            m.body.trim().to_ascii_lowercase()
                        )
                        .as_bytes(),
                    )
                })
                .collect();
            if confirmed_stop
                && parked_user_escalation_reason.is_none()
                && end_kind == TurnEndKind::Completed
                && matches!(
                    op_before.kind,
                    OperationKind::ImplementChange | OperationKind::ReviseImplementation
                )
            {
                let mut budget_left = 6usize.saturating_sub(existing_hreq_count);
                for req_msg in &emitted_research_reqs {
                    if budget_left == 0 {
                        break;
                    }
                    let req_hash = crate::orchestration::workspace::sha256_bytes(
                        format!(
                            "{}\n{}\n{}\n{}",
                            task_id,
                            op_id,
                            req_msg.summary.trim().to_ascii_lowercase(),
                            req_msg.body.trim().to_ascii_lowercase()
                        )
                        .as_bytes(),
                    );
                    if !dedup_hashes_seen.insert(req_hash.clone()) {
                        continue;
                    }
                    let short_req: String = req_hash.chars().take(8).collect();
                    let h_op_id = format!("{}-HREQ-{}", op_id, short_req);
                    if g.orchestration
                        .operations
                        .iter()
                        .any(|o| o.operation_id == h_op_id)
                    {
                        continue;
                    }
                    new_research_reqs_to_spawn.push((req_msg.clone(), h_op_id));
                    budget_left -= 1;
                }
            }
            let can_spawn_dynamic_helium = !new_research_reqs_to_spawn.is_empty();
            let zero_change_implement_blocked = enforce_zero_change_implement_gate
                && confirmed_stop
                && parked_user_escalation_reason.is_none()
                && !can_spawn_dynamic_helium
                && end_kind == TurnEndKind::Completed
                && matches!(
                    op_before.kind,
                    OperationKind::ImplementChange | OperationKind::ReviseImplementation
                )
                && !is_diagnostic_step
                && !(is_package_step && has_real_turn_report)
                && !op_before.pre_snapshot_json.is_empty()
                && !post_snapshot_json.is_empty()
                && changed_target_files.is_empty();
            // Explicit blocker report on executor/survey turns MUST halt immediately instead of
            // falsely completing and ping-ponging into Carbon verification!
            let explicit_exec_blocker_reason = if confirmed_stop
                && parked_user_escalation_reason.is_none()
                && !can_spawn_dynamic_helium
                && end_kind == TurnEndKind::Completed
                && matches!(
                    op_before.kind,
                    OperationKind::ImplementChange
                        | OperationKind::ReviseImplementation
                        | OperationKind::SurveyOrResearch
                )
            {
                crate::orchestration::plan::response_reports_explicit_blocker(&evidence_summary)
            } else {
                None
            };
            // Guard `IndependentVerification` against inconclusive / mid-check turns falsely
            // auto-approving `TechnicalReview` (`VERDICT: PASS` / `APPROVE` required on live turns).
            let incomplete_verify_reason = if confirmed_stop
                && parked_user_escalation_reason.is_none()
                && end_kind == TurnEndKind::Completed
                && op_before.kind == OperationKind::IndependentVerification
                && response_requests_revision(&evidence_summary).is_none()
            {
                crate::orchestration::plan::verification_turn_lacks_pass_verdict(
                    &evidence_summary,
                    enforce_zero_change_implement_gate,
                )
            } else {
                None
            };
            let explicit_blocker_msg = explicit_exec_blocker_reason
                .clone()
                .or_else(|| incomplete_verify_reason.clone());
            let zero_change_msg = if zero_change_implement_blocked {
                let t_list = target_paths_for_msg.join(", ");
                if lang_vi_outer {
                    format!(
                        "Chưa ghi nhận thay đổi nào trên tệp mục tiêu ({}) sau lượt {}",
                        t_list,
                        if op_before.kind == OperationKind::ReviseImplementation {
                            "Sửa đổi"
                        } else {
                            "Thực thi"
                        }
                    )
                } else {
                    format!(
                        "No modifications detected on target file(s) ({}) after {} step",
                        t_list,
                        op_before.kind.short_label()
                    )
                }
            } else {
                String::new()
            };
            if zero_change_implement_blocked && explicit_blocker_msg.is_none() {
                g.record_blocked_tool_request(
                    op_id,
                    BlockedToolRequestRecord {
                        request_id: String::new(),
                        tool_label: "zero_change_gate".into(),
                        action_class: "zero_change_gate".into(),
                        command_line: String::new(),
                        cwd: ws_path.clone(),
                        extracted_paths: target_paths_for_msg.clone(),
                        reason: zero_change_msg.clone(),
                        hard_da4: false,
                    },
                );
            }
            if let Some(ref blk_txt) = explicit_blocker_msg {
                let diag = crate::orchestration::v31_hardening::diagnose_blocker_structured(
                    &format!("{}\n{}", blk_txt, evidence_summary),
                    false,
                    false,
                    false,
                    false,
                    false,
                    incomplete_verify_reason.is_some(),
                    false,
                );
                let (cp, prop) = v31_ops::v31_record_step_blocker_checkpoint_locked(
                    &mut g,
                    &task_id,
                    op_id,
                    op_before.kind,
                    &diag,
                    &finalized_candidate_json,
                    blk_txt,
                    diag.deterministic_stop,
                );
                checkpoint_for_store = Some(cp);
                proposal_for_store = Some(prop);
            }

            // Determine honest final OperationState based on confirmed_stop & TurnEndKind
            let is_req_change_requeue = confirmed_stop
                && end_kind == TurnEndKind::Cancelled
                && op_before.blocker_reason.starts_with("[REQ_CHANGE_REQUEUE]");
            let (new_op_state, new_waiting_reason, release_owners) = if !confirmed_stop {
                // KL-P4-06: Unconfirmed stop / disconnect -> Unknown + retain ExclusiveWriter as Uncertain!
                (OperationState::Unknown, None, false)
            } else if can_spawn_dynamic_helium {
                // V4.0 §3.1: Spawn dynamic Helium sub-survey(s) and re-queue executor behind them.
                (OperationState::Queued, None, true)
            } else if is_req_change_requeue {
                // V4.0 §5 (`LIVE-07`): Live requirement change cancelled the stale turn cleanly ->
                // re-queue on the updated objective/context without burning revision budget!
                (OperationState::Queued, None, true)
            } else if parked_user_escalation_reason.is_some()
                || zero_change_implement_blocked
                || explicit_blocker_msg.is_some()
            {
                (OperationState::Blocked, None, true)
            } else {
                match end_kind {
                    TurnEndKind::Completed => (OperationState::Completed, None, true),
                    TurnEndKind::Cancelled => (OperationState::Cancelled, None, true),
                    TurnEndKind::Interrupted => (OperationState::Interrupted, None, true),
                    TurnEndKind::QuotaExhausted => (
                        OperationState::Waiting,
                        Some(WaitingReason::WaitingQuota),
                        true,
                    ),
                    TurnEndKind::TransportError { retryable } => {
                        if retryable && op_before.transport_retries_used < op_before.transport_retry_limit {
                            (OperationState::Queued, None, true)
                        } else {
                            (OperationState::Failed, None, true)
                        }
                    }
                    TurnEndKind::Failed => (OperationState::Failed, None, true),
                }
            };

            // Budget accounting (`reserve -> consume -> release (only if confirmed never executed)`):
            // - QuotaExhausted NEVER burns Implementation Revision budget (`DEC-023`, `IV.10`)!
            // - TransportError (confirmed retryable) releases reservation without burning revision budget!
            // - Completed / semantic Failed consumes revision reservation!
            // - Unknown retains reservation (never blindly releases)!
            if let Some(bres_id) = budget_reservation_id {
                if confirmed_stop {
                    if parked_user_escalation_reason.is_some() || can_spawn_dynamic_helium {
                        // Stage 3.6 §2.2.3: Permission escalation / WAITING_PERMISSION park NEVER burns Implementation Revision budget!
                        if let Ok(rel) = g.orchestration.release_budget_reservation(bres_id) {
                            updated_bres = Some(rel);
                        }
                    } else {
                        match end_kind {
                            TurnEndKind::QuotaExhausted
                            | TurnEndKind::Cancelled
                            | TurnEndKind::TransportError { retryable: true } => {
                                if let Ok(rel) = g.orchestration.release_budget_reservation(bres_id) {
                                    updated_bres = Some(rel);
                                }
                            }
                            TurnEndKind::Completed
                            | TurnEndKind::Failed
                            | TurnEndKind::Interrupted
                            | TurnEndKind::TransportError { retryable: false } => {
                                let mut budgets = g.snapshot.budgets.clone();
                                if let Ok((cons, b)) = g
                                    .orchestration
                                    .consume_budget_reservation(bres_id, &mut budgets)
                                {
                                    g.snapshot.budgets = budgets;
                                    updated_bres = Some(cons);
                                    updated_budget = Some(b);
                                }
                            }
                        }
                    }
                }
            }

            // Update operation entity
            let op_rec = {
                let lang_vi = g
                    .snapshot
                    .app_settings
                    .language
                    .trim()
                    .eq_ignore_ascii_case("vi");
                let op = g.orchestration.operation_mut(op_id).unwrap();
                op.state = new_op_state;
                op.waiting_reason = new_waiting_reason;
                op.stop_confirmed = confirmed_stop;
                if !post_snapshot_json.is_empty() {
                    op.post_snapshot_json = post_snapshot_json.clone();
                }
                if !finalized_candidate_json.is_empty() {
                    op.candidate_fingerprint_json = finalized_candidate_json.clone();
                }
                let trimmed_ev = evidence_summary.trim();
                let is_synthetic_empty_end = trimmed_ev.is_empty()
                    || (trimmed_ev.starts_with(&op_before.operation_id)
                        && trimmed_ev.contains(" ended with "));
                let human_diff_note = if !op.kind.is_write_capable() || diff_summary.is_empty() {
                    String::new()
                } else if !changed_target_files.is_empty() {
                    if lang_vi {
                        format!(
                            "Đã ghi nhận {} tệp mục tiêu thay đổi trên đĩa: {}",
                            changed_target_files.len(),
                            changed_target_files.join(", ")
                        )
                    } else {
                        format!(
                            "Observed {} target file(s) modified on disk: {}",
                            changed_target_files.len(),
                            changed_target_files.join(", ")
                        )
                    }
                } else if lang_vi {
                    "0 tệp mục tiêu thay đổi trên đĩa".to_string()
                } else {
                    "0 target files modified on disk".to_string()
                };

                if !is_synthetic_empty_end {
                    op.evidence_summary = if human_diff_note.is_empty() {
                        trimmed_ev.to_string()
                    } else {
                        format!("{} ({})", trimmed_ev, human_diff_note)
                    };
                } else if new_op_state == OperationState::Completed {
                    if op.kind.is_write_capable() {
                        if !changed_target_files.is_empty() {
                            op.evidence_summary = if lang_vi {
                                format!(
                                    "Đã thực thi xong — ghi nhận {} tệp mục tiêu thay đổi trên đĩa ({}).",
                                    changed_target_files.len(),
                                    changed_target_files.join(", ")
                                )
                            } else {
                                format!(
                                    "Implementation completed — {} target file(s) modified on disk ({}).",
                                    changed_target_files.len(),
                                    changed_target_files.join(", ")
                                )
                            };
                        } else {
                            op.evidence_summary = if lang_vi {
                                "Agent đã kết thúc lượt nhưng chưa ghi thay đổi nào lên tệp mục tiêu (0 tệp thay đổi).".to_string()
                            } else {
                                "Agent finished turn without modifying any target files on disk (0 files changed).".to_string()
                            };
                        }
                    } else {
                        op.evidence_summary = if lang_vi {
                            format!(
                                "{} đã hoàn thành bước {} an toàn.",
                                slot_id.display_name(),
                                op.kind.short_label()
                            )
                        } else {
                            format!("{} completed cleanly.", op.kind.label())
                        };
                    }
                }
                match end_kind {
                    TurnEndKind::QuotaExhausted => {
                        op.quota_reset_at = quota_reset_at
                            .clone()
                            .unwrap_or_else(|| "Awaiting provider quota reset".into());
                        op.blocker_reason = format!(
                            "QuotaExhausted -> WaitingQuota ({}; revision budget preserved, zero auto-fallback).",
                            op.quota_reset_at
                        );
                    }
                    TurnEndKind::TransportError { retryable: true } if confirmed_stop => {
                        op.transport_retries_used += 1;
                        if op.transport_retries_used <= op.transport_retry_limit {
                            op.blocker_reason = format!(
                                "Transport error (retry {}/{} queued on same operation_id).",
                                op.transport_retries_used, op.transport_retry_limit
                            );
                        } else {
                            op.state = OperationState::Failed;
                            op.blocker_reason = format!(
                                "Transport retry budget exhausted ({}/{}) on '{}'.",
                                op.transport_retries_used, op.transport_retry_limit, op.operation_id
                            );
                        }
                    }
                    _ => {
                        if let Some(ref parked_reason) = parked_user_escalation_reason {
                            op.blocker_reason = parked_reason.clone();
                            if op.evidence_summary.trim().is_empty() {
                                op.evidence_summary = parked_reason.clone();
                            }
                        } else if is_req_change_requeue {
                            op.blocker_reason = op_before
                                .blocker_reason
                                .strip_prefix("[REQ_CHANGE_REQUEUE]")
                                .unwrap_or(&op_before.blocker_reason)
                                .trim()
                                .to_string();
                        } else if let Some(err) = &error_detail {
                            op.blocker_reason = err.clone();
                        } else if let Some(ref cp) = checkpoint_for_store {
                            op.blocker_reason = cp.cause_vi.clone();
                        } else if zero_change_implement_blocked {
                            op.blocker_reason = zero_change_msg.clone();
                            if op.evidence_summary.trim().is_empty() {
                                op.evidence_summary = zero_change_msg.clone();
                            }
                        } else if !confirmed_stop {
                            op.blocker_reason =
                                "Unconfirmed stop / disconnect; marked Unknown and write ownership retained."
                                    .into();
                        } else if new_op_state == OperationState::Completed {
                            op.blocker_reason.clear();
                        }
                    }
                }
                op.updated_at = now.clone();
                op.clone()
            };
            if new_op_state == OperationState::Completed {
                g.snapshot.blocked_tool_requests.remove(op_id);
            }

            // Update attempt entity
            let att_rec = if let Some(att) = g
                .orchestration
                .attempts
                .iter_mut()
                .find(|a| a.attempt_id == attempt_id)
            {
                att.state = op_rec.state;
                att.stop_confirmed = confirmed_stop;
                att.outcome_summary = op_rec.evidence_summary.clone();
                att.error_detail = error_detail.clone().unwrap_or_default();
                att.ended_at = now.clone();
                Some(att.clone())
            } else {
                None
            };

            // Deactivate TaskAssignment ONLY when operation reached a clean confirmed boundary
            let assign_rec = if confirmed_stop && !op_rec.state.locks_slot_role() {
                if let Some(asg) = g
                    .orchestration
                    .assignments
                    .iter_mut()
                    .find(|a| a.assignment_id == op_rec.assignment_id)
                {
                    asg.active = false;
                    asg.updated_at = now.clone();
                    Some(asg.clone())
                } else {
                    None
                }
            } else {
                None
            };

            // Ownership & ActiveExecutionOwner release vs uncertain hold retention (`KL-P4-06`)
            // V4.0 §4.3: Recompute active execution owner from any remaining in-flight parallel op
            // (preferring write-capable ops) instead of clearing blindly!
            let recompute_owner = |orch: &OrchestrationEngine, finished_op_id: &str| -> (Option<SlotId>, Option<String>) {
                if let Some(wr) = orch.operations.iter().find(|o| {
                    o.operation_id != finished_op_id
                        && o.state.is_in_flight()
                        && o.kind.is_write_capable()
                }) {
                    return (Some(wr.slot_id), Some(wr.operation_id.clone()));
                }
                if let Some(ro) = orch.operations.iter().find(|o| {
                    o.operation_id != finished_op_id && o.state.is_in_flight()
                }) {
                    return (Some(ro.slot_id), Some(ro.operation_id.clone()));
                }
                (None, None)
            };
            if release_owners {
                if g.orchestration.control.active_execution_op_id.as_deref() == Some(op_id) {
                    let (next_owner, next_op) = recompute_owner(&g.orchestration, op_id);
                    g.orchestration.control.active_execution_owner_slot = next_owner;
                    g.orchestration.control.active_execution_op_id = next_op;
                }
                let rel = g.governance.release_slot_ownerships(slot_id);
                updated_ownerships.extend(rel);
            } else {
                // Unconfirmed stop -> suspend/mark Uncertain on active ownership so HG-02 blocks all writes!
                let sus = g.governance.suspend_workspace_ownerships(&ws_path);
                updated_ownerships.extend(sus);
                if g.orchestration.control.active_execution_op_id.as_deref() == Some(op_id) {
                    let (next_owner, next_op) = recompute_owner(&g.orchestration, op_id);
                    g.orchestration.control.active_execution_owner_slot = next_owner;
                    g.orchestration.control.active_execution_op_id = next_op;
                }
                g.snapshot.slot_mut(slot_id).operation_state = SlotOperationState::Unknown;
                g.snapshot.slot_mut(slot_id).connection_state =
                    SlotConnectionState::UnknownOperation;
            }

            // Flexible slot mandatory post-assignment context-clear gate (`X.5`, `II.8`, `C05`)
            if slot_id == SlotId::Flexible && op_rec.state == OperationState::Completed {
                g.orchestration.control.flexible_context_state =
                    FlexibleSlotContextState::PendingClearAfterCompletion;
                g.orchestration.control.flexible_last_task_id = task_id.clone();
            }

            // Update parent OrchestratedTask state truthfully (verdict-aware for IndependentVerification & TechnicalReview!)
            let mut revision_cycle_ops: Vec<RuntimeOperation> = Vec::new();
            let mut created_scope_approval: Option<ApprovalRecord> = None;
            let structured_scope_req = if op_rec.state == OperationState::Completed
                && matches!(
                    op_rec.kind,
                    OperationKind::IndependentVerification | OperationKind::TechnicalReview
                )
            {
                extract_structured_scope_expansion_request(&evidence_summary).filter(|req| {
                    req.task_id
                        .as_deref()
                        .map(|tid| tid.eq_ignore_ascii_case(&task_id))
                        .unwrap_or(true)
                })
            } else {
                None
            };
            let revision_verdict = if op_rec.state == OperationState::Completed
                && matches!(
                    op_rec.kind,
                    OperationKind::IndependentVerification | OperationKind::TechnicalReview
                )
            {
                response_requests_revision(&evidence_summary)
            } else {
                None
            };

            let mut superseded_task_for_store: Option<String> = None;
            let mut artifact_for_store: Option<ArtifactRegistryRecord> = None;

            let reassess_threshold = g.snapshot.app_settings.reassessment_failure_threshold;
            let task_rec = {
                // Priority 1: Structured fenced JSON `bridge-scope-request`
                // Priority 2: Strict legacy-report explicit proposal (ONLY when report explicitly proposes
                //             editing/adding out-of-scope file(s); passive citation paths are NEVER extracted).
                let scope_pause_handled = if let Some(task_snap) = g.orchestration.task(&task_id).cloned() {
                    let existing_norm = normalize_scope_path_list(&task_snap.target_paths);

                    // Build unified candidate payload from Priority 1 (structured) or Priority 2 (legacy explicit)
                    struct PendingScopeSpec {
                        source: String,
                        selection_mode: String,
                        paths: Vec<String>,
                        evidence_refs: Vec<ScopeEvidenceRef>,
                        score_badge: Option<String>,
                        passed_summary: String,
                        failure_reason: String,
                        summary: String,
                        reason: String,
                        evidence_excerpt: String,
                        next_step_note: Option<String>,
                    }

                    let pending_spec: Option<PendingScopeSpec> = if let Some(ref sreq) = structured_scope_req {
                        let raw_paths: Vec<String> = if !sreq.add_paths.is_empty() {
                            sreq.add_paths.clone()
                        } else {
                            sreq.candidate_paths.clone()
                        };
                        let validated_all = validate_scope_expansion_paths(&task_snap.workspace_path, &raw_paths).ok();
                        validated_all.and_then(|all| {
                            let new_only: Vec<String> = all
                                .into_iter()
                                .filter(|p| !existing_norm.iter().any(|e| e.eq_ignore_ascii_case(p)))
                                .collect();
                            if new_only.is_empty() {
                                return None;
                            }
                            let sel_mode = if !sreq.add_paths.is_empty() && sreq.candidate_paths.len() <= 1 {
                                "prefilled".to_string()
                            } else if new_only.len() > 1 {
                                "choose_candidates".to_string()
                            } else {
                                "prefilled".to_string()
                            };
                            let refs: Vec<ScopeEvidenceRef> = if !sreq.evidence_refs.is_empty() {
                                sreq.evidence_refs
                                    .iter()
                                    .filter(|r| new_only.iter().any(|p| p.eq_ignore_ascii_case(&r.path)))
                                    .cloned()
                                    .collect()
                            } else {
                                new_only
                                    .iter()
                                    .map(|p| ScopeEvidenceRef::from_path_and_line(p, None))
                                    .collect()
                            };
                            let passed = sreq.passed_summary.clone().unwrap_or_else(|| {
                                sreq.score_badge
                                    .as_deref()
                                    .map(|b| format!("{} ca kiểm thử đạt.", b))
                                    .unwrap_or_default()
                            });
                            let failure = sreq
                                .failure_reason
                                .clone()
                                .unwrap_or_else(|| sreq.reason.clone());
                            Some(PendingScopeSpec {
                                source: "structured_block".to_string(),
                                selection_mode: sel_mode,
                                paths: new_only,
                                evidence_refs: refs,
                                score_badge: sreq.score_badge.clone(),
                                passed_summary: passed,
                                failure_reason: failure.clone(),
                                summary: sreq.summary.clone().unwrap_or_else(|| failure.clone()),
                                reason: sreq.reason.clone(),
                                evidence_excerpt: sreq
                                    .evidence_excerpt
                                    .clone()
                                    .unwrap_or_else(|| sreq.reason.clone()),
                                next_step_note: sreq.next_step_note.clone(),
                            })
                        })
                    } else if revision_verdict.is_some() {
                        extract_legacy_scope_expansion_proposal(&evidence_summary, &task_snap.target_paths)
                            .and_then(|leg| {
                                // Validate each extracted candidate independently against workspace & forbidden regions
                                let mut valid_new: Vec<String> = Vec::new();
                                for cand in &leg.candidate_paths {
                                    if let Ok(mut ok_vec) = validate_scope_expansion_paths(
                                        &task_snap.workspace_path,
                                        std::slice::from_ref(cand),
                                    ) {
                                        for p in ok_vec.drain(..) {
                                            if !existing_norm.iter().any(|e| e.eq_ignore_ascii_case(&p))
                                                && !valid_new.iter().any(|e| e.eq_ignore_ascii_case(&p))
                                            {
                                                valid_new.push(p);
                                            }
                                        }
                                    }
                                }
                                if valid_new.is_empty() {
                                    return None;
                                }
                                let sel_mode = if valid_new.len() == 1 {
                                    "prefilled".to_string()
                                } else {
                                    "choose_candidates".to_string()
                                };
                                let refs: Vec<ScopeEvidenceRef> = leg
                                    .evidence_refs
                                    .into_iter()
                                    .filter(|r| valid_new.iter().any(|p| p.eq_ignore_ascii_case(&r.path)))
                                    .collect();
                                Some(PendingScopeSpec {
                                    source: "legacy_report_proposal".to_string(),
                                    selection_mode: sel_mode,
                                    paths: valid_new,
                                    evidence_refs: refs,
                                    score_badge: leg.score_badge,
                                    passed_summary: leg.passed_summary,
                                    failure_reason: leg.failure_reason.clone(),
                                    summary: leg.failure_reason,
                                    reason: leg.reason.clone(),
                                    evidence_excerpt: leg.reason,
                                    next_step_note: None,
                                })
                            })
                    } else {
                        None
                    };

                    if let Some(spec) = pending_spec {
                        let new_only = spec.paths;
                        // V4.0 §4.2: Under active goal delegation, Sol auto-grants non-sensitive
                        // in-workspace scope expansions directly via authoritative governance state
                        // instead of blocking the user for a routine DA2/DA3 click.
                        let now_ms_scope = Utc::now().timestamp_millis();
                        let touches_sensitive = new_only.iter().any(|p| {
                            let low = p.to_ascii_lowercase();
                            crate::orchestration::v4_department::is_sensitive_path(p)
                                || low.contains("secret")
                                || low.ends_with(".sqlite")
                                || low.ends_with(".sqlite3")
                        });
                        let active_del_opt = if !touches_sensitive
                            && crate::governance::paths_within_workspace(
                                &task_snap.workspace_path,
                                &new_only,
                            )
                        {
                            g.v4.active_delegation_for_task(&task_snap.task_id, now_ms_scope)
                                .filter(|d| {
                                    d.permits(
                                        crate::orchestration::v4_department::DelegatedActionClass::ExpandTechnicalScope,
                                        now_ms_scope,
                                    )
                                })
                                .map(|d| (d.delegation_id.clone(), d.revision))
                        } else {
                            None
                        };
                        if let Some((del_id, del_rev)) = active_del_opt {
                            v4_router::apply_sol_delegated_grant_locked(
                                &mut g,
                                &self.store,
                                &task_snap.task_id,
                                task_snap.executor_slot,
                                &new_only,
                                &del_id,
                                del_rev,
                                &now,
                            );
                            g.push_event(
                                "V4-SOL-SCOPE",
                                "Delegation",
                                format!(
                                    "Sol tự mở rộng phạm vi {} (+{} tệp) theo ủy quyền {}",
                                    task_snap.task_id,
                                    new_only.len(),
                                    del_id
                                ),
                                "Granted",
                            );
                            None
                        } else {
                        let mut sorted_new = new_only.clone();
                        sorted_new.sort();
                        let already_pending = g.governance.snapshot().approvals.iter().any(|a| {
                            if a.action_kind != "modify_task_target_scope"
                                || a.status != ApprovalStatus::Pending
                                || a.task_id != task_snap.task_id
                            {
                                return false;
                            }
                            let mut cur_paths: Vec<String> = a
                                .conditions
                                .iter()
                                .flat_map(|c| c.allowed_path_prefixes.iter().cloned())
                                .map(|p| p.trim().replace('\\', "/"))
                                .collect();
                            cur_paths.sort();
                            cur_paths.dedup();
                            cur_paths == sorted_new
                        });
                        if !already_pending {
                            let codex_gen = g.snapshot.slot(SlotId::Codex).session_generation;
                            let meta = ScopeExpansionMetadata {
                                source: spec.source,
                                proposer_label: format!(
                                    "{} · lượt kiểm chứng tương ứng",
                                    op_rec.slot_id.display_name()
                                ),
                                detected_step_label: format!(
                                    "{} ({})",
                                    op_rec.kind.label(),
                                    op_rec.slot_id.display_name()
                                ),
                                source_op_id: Some(op_rec.operation_id.clone()),
                                summary: spec.summary,
                                passed_summary: spec.passed_summary,
                                failure_reason: spec.failure_reason,
                                evidence_excerpt: spec.evidence_excerpt,
                                evidence_refs: spec.evidence_refs,
                                candidate_paths: new_only.clone(),
                                selection_mode: spec.selection_mode,
                                score_badge: spec.score_badge,
                                next_step_note: spec.next_step_note.unwrap_or_else(|| {
                                    format!(
                                        "Neon sửa trong phạm vi mới (+{} tệp) → Carbon kiểm chứng độc lập → Codex duyệt kỹ thuật.",
                                        new_only.len()
                                    )
                                }),
                                base_paths: task_snap.target_paths.clone(),
                                saved_paths: Vec::new(),
                                repair_dispatched_op_id: None,
                                replaced_stale_op_id: None,
                                replaced_stale_reason: None,
                            };
                            let cond = ApprovalCondition {
                                condition_id: "scope-expansion".to_string(),
                                description: meta.encode_description(),
                                allowed_path_prefixes: new_only.clone(),
                                requires_independent_verification: true,
                                satisfied: false,
                            };
                            let ap = g.governance.create_approval_request(
                                "modify_task_target_scope",
                                SlotId::Codex,
                                &task_snap.project_id,
                                &task_snap.workspace_path,
                                &task_snap.task_id,
                                codex_gen,
                                ApprovalScope::Task,
                                &spec.reason,
                                vec![cond],
                            );
                            created_scope_approval = Some(ap);
                        }
                        g.supersede_candidate_artifacts_in_memory(&task_id, &now);
                        superseded_task_for_store = Some(task_id.clone());
                        if let Some(task) = g.orchestration.task_mut(&task_id) {
                            task.state = TaskState::Blocked;
                            task.technical_accepted = false;
                            task.verified_digest_json.clear();
                            task.blocker_reason = format!(
                                "Chờ duyệt thêm {} tệp: {}",
                                new_only.len(),
                                spec.reason
                            );
                            task.updated_at = now.clone();
                            Some(task.clone())
                        } else {
                            None
                        }
                        }
                    } else {
                        None
                    }
                } else {
                    None
                };

                if let Some(paused_task) = scope_pause_handled {
                    Some(paused_task)
                } else if let Some(ref verdict_reason) = revision_verdict {
                    let combined_verdict_text = format!("{}\n{}", verdict_reason, evidence_summary);
                    let diag = crate::orchestration::v31_hardening::diagnose_blocker_structured(
                        &combined_verdict_text,
                        false,
                        false,
                        false,
                        false,
                        false,
                        false,
                        false,
                    );
                    let now_ms_v = Utc::now().timestamp_millis();
                    let grants_digest_v =
                        v31_ops::active_grants_digest_for_task_locked(&g, &task_id, now_ms_v);
                    let plan_ver_v = g
                        .snapshot
                        .v31
                        .plan_versions
                        .get(&task_id)
                        .and_then(|v| v.last())
                        .map(|p| p.version)
                        .unwrap_or(1);
                    let rev_error_key = if diag.category
                        == crate::orchestration::v31_hardening::BlockerCategory::Unknown
                        && diag.canonical_error_code == "unknown_blocker"
                    {
                        let slug: String = verdict_reason
                            .to_lowercase()
                            .chars()
                            .filter(|c| c.is_alphanumeric())
                            .take(48)
                            .collect();
                        format!("rev_unknown:{}", slug)
                    } else {
                        diag.canonical_error_code.clone()
                    };
                    let cond_fp = crate::orchestration::v31_hardening::compute_blocker_condition_fingerprint(
                        &task_id,
                        "verify",
                        diag.category,
                        &rev_error_key,
                        &finalized_candidate_json,
                        &grants_digest_v,
                        &rev_error_key,
                        plan_ver_v,
                    );
                    let prev_fp_seen = g
                        .snapshot
                        .v31
                        .failed_fingerprints
                        .get(&task_id)
                        .is_some_and(|fps| fps.contains(&cond_fp));

                    let verdict_blocks_revision = diag.deterministic_stop
                        && (diag.category
                            != crate::orchestration::v31_hardening::BlockerCategory::Unknown
                            || diag.canonical_error_code == "http_404_ambiguous");
                    if verdict_blocks_revision {
                        // Deterministic non-code blocker (e.g. external service incompatible / rejected op,
                        // missing permission, product policy, unknown ambiguity): HALT IMMEDIATELY!
                        // Zero `ReviseImplementation` loops, zero bogus code-fix failure counting!
                        let (cp, prop) = v31_ops::v31_record_step_blocker_checkpoint_locked(
                            &mut g,
                            &task_id,
                            op_id,
                            op_rec.kind,
                            &diag,
                            &finalized_candidate_json,
                            verdict_reason,
                            true,
                        );
                        checkpoint_for_store = Some(cp);
                        proposal_for_store = Some(prop);
                        g.supersede_candidate_artifacts_in_memory(&task_id, &now);
                        superseded_task_for_store = Some(task_id.clone());
                        if let Some(task) = g.orchestration.task_mut(&task_id) {
                            task.state = TaskState::Blocked;
                            task.technical_accepted = false;
                            task.verified_digest_json.clear();
                            task.blocker_reason = diag.cause_vi.clone();
                            task.updated_at = now.clone();
                            Some(task.clone())
                        } else {
                            None
                        }
                    } else if diag.category.allows_bounded_transport_retry() {
                        // Transient network error: bounded retry on SAME operation without fake code-edit revision!
                        let can_retry = op_before.transport_retries_used < op_before.transport_retry_limit;
                        if can_retry {
                            if let Some(op_m) = g.orchestration.operation_mut(op_id) {
                                op_m.transport_retries_used += 1;
                                op_m.state = OperationState::Queued;
                                op_m.blocker_reason = format!(
                                    "Lỗi kết nối tạm thời — tự thử lại ({}/{})",
                                    op_m.transport_retries_used, op_m.transport_retry_limit
                                );
                                op_m.updated_at = now.clone();
                                revision_cycle_ops.push(op_m.clone());
                            }
                            if let Some(task) = g.orchestration.task_mut(&task_id) {
                                task.state = TaskState::InProgress;
                                task.blocker_reason = "Lỗi kết nối tạm thời — đang thử lại có giới hạn.".to_string();
                                task.updated_at = now.clone();
                                Some(task.clone())
                            } else {
                                None
                            }
                        } else {
                            let (cp, prop) = v31_ops::v31_record_step_blocker_checkpoint_locked(
                                &mut g,
                                &task_id,
                                op_id,
                                op_rec.kind,
                                &diag,
                                &finalized_candidate_json,
                                verdict_reason,
                                true,
                            );
                            checkpoint_for_store = Some(cp);
                            proposal_for_store = Some(prop);
                            if let Some(task) = g.orchestration.task_mut(&task_id) {
                                task.state = TaskState::Blocked;
                                task.blocker_reason = format!(
                                    "Đã vượt giới hạn thử lại kết nối ({}/{}).",
                                    op_before.transport_retries_used, op_before.transport_retry_limit
                                );
                                task.updated_at = now.clone();
                                Some(task.clone())
                            } else {
                                None
                            }
                        }
                    } else {
                        let updated_task = g.orchestration.record_revision_failure_with_threshold(
                            &task_id,
                            &format!("{} requested revision: {}", op_rec.kind.short_label(), verdict_reason),
                            reassess_threshold,
                        );
                        // P1-7: Feed real no-progress AttemptMetrics into Auto Mode evaluator and HONOR halted_gate!
                        let rev_metrics = crate::orchestration::v31_hardening::AttemptMetrics {
                            tests_passed: 0,
                            tests_failed: 1,
                            tree_sha: finalized_candidate_json.clone(),
                            error_code: diag.canonical_error_code.clone(),
                        };
                        let auto_outcome = v31_ops::v31_evaluate_auto_mode_locked(
                            &mut g,
                            &task_id,
                            Some(rev_metrics),
                            true,
                            true,
                            "failed",
                        );
                        let halt_no_progress = auto_outcome.action == "stopped_cancelled"
                            || (auto_outcome.action == "halted_gate"
                                && auto_outcome.reason
                                    != crate::orchestration::v31_hardening::BlockerCategory::CodeError)
                            || prev_fp_seen;
                        if halt_no_progress {
                            let mut halt_diag = diag.clone();
                            halt_diag.category =
                                crate::orchestration::v31_hardening::BlockerCategory::NoSubstantiveProgress;
                            halt_diag.cause_vi =
                                "Không có tiến triển thực chất (cùng trạng thái mã nguồn hoặc lỗi lặp lại) — đã dừng vòng sửa tự động."
                                    .to_string();
                            halt_diag.deterministic_stop = true;
                            let (cp, prop) = v31_ops::v31_record_step_blocker_checkpoint_locked(
                                &mut g,
                                &task_id,
                                op_id,
                                op_rec.kind,
                                &halt_diag,
                                &finalized_candidate_json,
                                verdict_reason,
                                true,
                            );
                            checkpoint_for_store = Some(cp);
                            proposal_for_store = Some(prop);
                            g.supersede_candidate_artifacts_in_memory(&task_id, &now);
                            superseded_task_for_store = Some(task_id.clone());
                            if let Some(task) = g.orchestration.task_mut(&task_id) {
                                task.state = TaskState::Blocked;
                                task.technical_accepted = false;
                                task.verified_digest_json.clear();
                                task.blocker_reason = halt_diag.cause_vi.clone();
                                task.updated_at = now.clone();
                                Some(task.clone())
                            } else {
                                updated_task
                            }
                        } else {
                            let fps = g
                                .snapshot
                                .v31
                                .failed_fingerprints
                                .entry(task_id.clone())
                                .or_default();
                            if !fps.contains(&cond_fp) {
                                fps.push(cond_fp);
                            }
                            if let Ok(enqueued) = g
                                .orchestration
                                .enqueue_bounded_revision_cycle(&task_id, op_id)
                            {
                                revision_cycle_ops = enqueued;
                            }
                            g.supersede_candidate_artifacts_in_memory(&task_id, &now);
                            superseded_task_for_store = Some(task_id.clone());
                            if let Some(task) = g.orchestration.task_mut(&task_id) {
                                if !task.reassessment_required {
                                    task.state = TaskState::InProgress;
                                    task.blocker_reason = format!(
                                        "Revision requested by {} ({}) — bounded revision cycle queued.",
                                        op_rec.slot_id.display_name(),
                                        verdict_reason
                                    );
                                }
                                task.technical_accepted = false;
                                task.verified_digest_json.clear();
                                task.updated_at = now.clone();
                                Some(task.clone())
                            } else {
                                updated_task
                            }
                        }
                    }
                } else if op_rec.state == OperationState::Failed
                    && matches!(
                        op_rec.kind,
                        OperationKind::ReviseImplementation | OperationKind::IndependentVerification
                    )
                {
                    let reason = error_detail
                        .clone()
                        .unwrap_or_else(|| "Revision/verification failed".into());
                    let updated_fail = g.orchestration.record_revision_failure_with_threshold(
                        &task_id,
                        &reason,
                        reassess_threshold,
                    );
                    // P1-7: Feed real no-progress AttemptMetrics into Auto Mode evaluator so 3 consecutive
                    // no-progress turns halt Auto Mode deterministically at MAX_NO_PROGRESS_ATTEMPTS = 3!
                    let metrics = crate::orchestration::v31_hardening::AttemptMetrics {
                        tests_passed: 0,
                        tests_failed: 1,
                        tree_sha: finalized_candidate_json.clone(),
                        error_code: reason.clone(),
                    };
                    let _ = v31_ops::v31_evaluate_auto_mode_locked(
                        &mut g,
                        &task_id,
                        Some(metrics),
                        true,
                        true,
                        "failed",
                    );
                    updated_fail
                } else if let Some(task) = g.orchestration.task_mut(&task_id) {
                    match op_rec.state {
                        OperationState::Completed => {
                            match op_rec.kind {
                                OperationKind::ImplementChange
                                | OperationKind::ReviseImplementation => {
                                    task.state = TaskState::WaitingVerification;
                                    // New edits invalidate any prior verified digest until IndependentVerification passes!
                                    task.verified_digest_json.clear();
                                }
                                OperationKind::IndependentVerification => {
                                    task.state = TaskState::WaitingTechnicalAcceptance;
                                    if !finalized_candidate_json.is_empty() {
                                        task.verified_digest_json = finalized_candidate_json.clone();
                                    }
                                }
                                OperationKind::TechnicalReview => {
                                    task.technical_accepted = true;
                                    // Technical Acceptance != User Acceptance; Accepted != Completed!
                                    task.state = TaskState::Accepted;
                                    if !finalized_candidate_json.is_empty() {
                                        task.verified_digest_json = finalized_candidate_json.clone();
                                    }
                                }
                                _ => {
                                    task.state = TaskState::InProgress;
                                }
                            }
                            task.blocker_reason.clear();
                        }
                        OperationState::Waiting
                            if op_rec.waiting_reason == Some(WaitingReason::WaitingQuota) =>
                        {
                            task.state = TaskState::SuspendedQuota;
                            task.blocker_reason = op_rec.blocker_reason.clone();
                        }
                        OperationState::Cancelled => {
                            task.state = TaskState::Cancelled;
                            task.blocker_reason = op_rec.blocker_reason.clone();
                        }
                        OperationState::Failed => {
                            task.state = TaskState::Failed;
                            task.blocker_reason = op_rec.blocker_reason.clone();
                        }
                        OperationState::Unknown | OperationState::Blocked => {
                            task.state = TaskState::Blocked;
                            task.blocker_reason = op_rec.blocker_reason.clone();
                        }
                        _ => {}
                    }
                    task.updated_at = now.clone();
                    Some(task.clone())
                } else {
                    None
                }
            };

            // Persist durable `artifacts_registry` record on completed operation (`X.8`)
            if op_rec.state == OperationState::Completed {
                if let Some(ref t_ref) = task_rec {
                    let (cat, art_type, validity) = match op_rec.kind {
                        OperationKind::FrameTaskPrompt => ("Plan", "plan", "Verified"),
                        OperationKind::SurveyOrResearch => ("Plan", "research", "Verified"),
                        OperationKind::ImplementChange | OperationKind::ReviseImplementation => {
                            ("Implementation", "implementation", "Recorded")
                        }
                        OperationKind::IndependentVerification => (
                            "Verification",
                            "verification",
                            if revision_verdict.is_some() {
                                "Superseded"
                            } else {
                                "Verified"
                            },
                        ),
                        OperationKind::TechnicalReview => (
                            "Verification",
                            "review",
                            if revision_verdict.is_some() {
                                "Superseded"
                            } else {
                                "VCP Verified"
                            },
                        ),
                    };
                    let fingerprint_note = if finalized_candidate_digests.is_empty() {
                        String::new()
                    } else {
                        format!(
                            "\n\nCandidate SHA-256 File Fingerprints:\n{}",
                            format_digest_manifest_summary(&finalized_candidate_digests)
                        )
                    };
                    let summary_md = format!(
                        "Task: {} — {}\nOperation: {} ({})\nProducer: {} ({})\nAssembly Mode: {}\nRouting: {} · Model: {} · Effort: {}\n\nEvidence / Output:\n{}{}",
                        t_ref.task_id,
                        t_ref.title,
                        op_rec.operation_id,
                        op_rec.kind.label(),
                        op_rec.slot_id.display_name(),
                        op_rec.role.label(),
                        if op_rec.assembly_mode.is_empty() { "full" } else { &op_rec.assembly_mode },
                        op_rec.complexity_level,
                        if op_rec.target_model.is_empty() { "native" } else { &op_rec.target_model },
                        if op_rec.target_effort.is_empty() { "native" } else { &op_rec.target_effort },
                        op_rec.evidence_summary,
                        fingerprint_note
                    );
                    let content_hash = if !finalized_candidate_json.is_empty() {
                        sha256_bytes(finalized_candidate_json.as_bytes())
                    } else {
                        sha256_bytes(summary_md.as_bytes())
                    };
                    let art = ArtifactRegistryRecord {
                        artifact_id: format!("art-op-{}", op_rec.operation_id),
                        project_id: t_ref.project_id.clone(),
                        workspace_path: t_ref.workspace_path.clone(),
                        task_id: t_ref.task_id.clone(),
                        operation_id: op_rec.operation_id.clone(),
                        category: cat.to_string(),
                        artifact_type: art_type.to_string(),
                        title: format!("{} — {}", op_rec.kind.short_label(), t_ref.title),
                        producer_slot: op_rec.slot_id.id_str().to_string(),
                        validity_status: validity.to_string(),
                        location_ref: t_ref.workspace_path.clone(),
                        content_hash,
                        summary_md,
                        created_at: now.clone(),
                        updated_at: now.clone(),
                    };
                    g.upsert_artifact_in_memory(art.clone());
                    artifact_for_store = Some(art);
                }
            }

            // Transition truthful intermediate control states (`PauseRequested -> Paused`, `CancelRequested -> Cancelled`)
            if g.orchestration.control.control_state == OrchestrationControlState::PauseRequested {
                g.orchestration.control.control_state = OrchestrationControlState::Paused;
                g.orchestration.control.manual_pause_active = true;
                g.orchestration.control.last_feedback =
                    "Paused (Manual) — active turn finished cleanly; new dispatches remain blocked."
                        .into();
            } else if g.orchestration.control.control_state
                == OrchestrationControlState::CancelRequested
            {
                if confirmed_stop {
                    g.orchestration.control.control_state = OrchestrationControlState::Cancelled;
                    g.orchestration.control.last_feedback =
                        "Cancelled — native turn termination confirmed and ownership safely released."
                            .into();
                } else {
                    // DEF-P5-01 / DEF-P5-03: Preserve CancelRequested while stop_confirmed == false!
                    g.orchestration.control.last_feedback =
                        "Cancel Requested — native stop unconfirmed (Unknown); reconcile before dispatching."
                            .into();
                }
            } else if op_rec.waiting_reason == Some(WaitingReason::WaitingQuota) {
                g.orchestration.control.control_state = OrchestrationControlState::Idle;
                g.orchestration.control.last_feedback = op_rec.blocker_reason.clone();
            } else if op_rec.state == OperationState::Completed {
                if !g.orchestration.control.execution_mode.auto_continues_after_operation() {
                    g.orchestration.control.control_state = OrchestrationControlState::Idle;
                }
                if let Some(ref v_reason) = revision_verdict {
                    g.orchestration.control.last_feedback = format!(
                        "{} ({}) requested revision ({}) — queued Revise -> Verify -> Tech Review.",
                        op_rec.operation_id,
                        slot_id.display_name(),
                        v_reason
                    );
                } else {
                    g.orchestration.control.last_feedback = format!(
                        "Completed {} ({}) on {}.",
                        op_rec.operation_id,
                        op_rec.kind.short_label(),
                        slot_id.display_name()
                    );
                }
            } else if op_rec.state == OperationState::Queued && confirmed_stop {
                // Retryable TransportError within 0..3 per-op limit:
                // keep Running when APM03/APM04 auto-progression will retry after bounded backoff.
                if !g.orchestration.control.execution_mode.auto_continues_after_operation() {
                    g.orchestration.control.control_state = OrchestrationControlState::Idle;
                }
                g.orchestration.control.last_feedback = op_rec.blocker_reason.clone();
            } else {
                g.orchestration.control.control_state = OrchestrationControlState::Idle;
                g.orchestration.control.last_feedback = op_rec.blocker_reason.clone();
            }
            g.orchestration.control.updated_at = now.clone();

            if confirmed_stop && g.snapshot.slot(slot_id).operation_state != SlotOperationState::Unknown {
                let s = g.snapshot.slot_mut(slot_id);
                s.operation_state = SlotOperationState::Idle;
                if slot_id == SlotId::Flexible && op_rec.state == OperationState::Completed {
                    s.current_assignment = "Clear Required Before New Task".into();
                } else {
                    s.current_assignment = format!("Idle (Last: {})", op_rec.kind.short_label());
                }
            }

            // V4.0 §3.1/§3.2 P1: Dynamic Helium sub-survey creation (post-edit allowed, deduplicated, <= 6/op)
            // and strict 1-to-1 `reply_to`/`correlation_id` ResearchResult routing!
            if can_spawn_dynamic_helium {
                let mut spawned_ids: Vec<String> = Vec::new();
                let mut known_gaps: Vec<String> = Vec::new();
                for (req_msg, h_op_id) in &new_research_reqs_to_spawn {
                    let helium_op = RuntimeOperation {
                        operation_id: h_op_id.clone(),
                        task_id: task_id.clone(),
                        assignment_id: String::new(),
                        kind: OperationKind::SurveyOrResearch,
                        slot_id: SlotId::Agent6,
                        role: AgentRole::Researcher,
                        state: OperationState::Queued,
                        waiting_reason: None,
                        depends_on_ops: op_before.depends_on_ops.clone(),
                        sequence_order: op_before.sequence_order,
                        transport_retries_used: 0,
                        transport_retry_limit: 3,
                        quota_reset_at: String::new(),
                        blocker_reason: String::new(),
                        evidence_summary: String::new(),
                        pre_snapshot_json: String::new(),
                        post_snapshot_json: String::new(),
                        stop_confirmed: true,
                        complexity_level: op_before.complexity_level.clone(),
                        target_model: crate::orchestration::v4_department::HELIUM_MODEL_ID.to_string(),
                        target_effort: "low".to_string(),
                        routing_rationale: "V4.0 dynamic Helium survey requested by executor".into(),
                        assembly_mode: format!("helium_req:{}", req_msg.message_id),
                        dispatched_prompt: String::new(),
                        candidate_fingerprint_json: String::new(),
                        step_objective: format!(
                            "Khảo sát bổ sung theo yêu cầu {} của {}: {} — {}",
                            req_msg.message_id,
                            slot_id.display_name(),
                            req_msg.summary,
                            req_msg.body
                        ),
                        created_at: now.clone(),
                        updated_at: now.clone(),
                    };
                    g.orchestration.operations.push(helium_op.clone());
                    revision_cycle_ops.push(helium_op);
                    spawned_ids.push(h_op_id.clone());
                    known_gaps.push(format!("[{}] {}", req_msg.message_id, req_msg.summary));
                    g.push_event(
                        "V4-HELIUM-SPAWN",
                        "Research",
                        format!(
                            "Tự động tạo lượt khảo sát Helium '{}' cho yêu cầu '{}' của {} (giữ nguyên {} tệp đã sửa).",
                            h_op_id,
                            req_msg.message_id,
                            slot_id.display_name(),
                            changed_target_files.len()
                        ),
                        "Queued",
                    );
                }
                if let Some(op_m) = g.orchestration.operation_mut(op_id) {
                    for h_op_id in &spawned_ids {
                        if !op_m.depends_on_ops.contains(h_op_id) {
                            op_m.depends_on_ops.push(h_op_id.clone());
                        }
                    }
                    op_m.blocker_reason = format!(
                        "Đang chờ {} lượt Helium khảo sát bổ sung ({}) trước khi tiếp tục (giữ {} tệp đã sửa).",
                        spawned_ids.len(),
                        spawned_ids.join(", "),
                        changed_target_files.len()
                    );
                    op_m.updated_at = now.clone();
                }
                // Preserve valid in-progress task state and save a StructuredCheckpoint with dirty files!
                if let Some(t_m) = g.orchestration.task_mut(&task_id) {
                    t_m.state = TaskState::InProgress;
                    t_m.updated_at = now.clone();
                }
                let actor_role = v4_router::slot_to_department_role(slot_id);
                let ctx_rev = g.v4.next_context_revision(&task_id).saturating_sub(1).max(1);
                let req_rev = g.v4.latest_requirement_version(&task_id).max(1);
                let plan_rev = g.snapshot.v31.current_plan_version(&task_id);
                let grant_id = g
                    .v4
                    .active_delegation_for_task(&task_id, Utc::now().timestamp_millis())
                    .map(|d| d.delegation_id.clone());
                let cached_head = g
                    .snapshot
                    .v31
                    .latest_git_head_by_project
                    .get(&ws_path)
                    .cloned()
                    .unwrap_or_default();
                let cp_pause = crate::orchestration::v4_department::StructuredCheckpoint {
                    checkpoint_id: format!("CPV4-HREQ-{}-{}", task_id, &Uuid::new_v4().simple().to_string()[..8]),
                    workflow_id: task_id.clone(),
                    step_id: op_id.to_string(),
                    attempt_id: attempt_id.to_string(),
                    actor: actor_role,
                    session_id: finalized_slot_session_id.clone(),
                    context_revision: ctx_rev,
                    plan_revision: plan_rev as u64,
                    requirements_revision: req_rev,
                    repo_head: cached_head,
                    dirty_files: changed_target_files.clone(),
                    grant_id,
                    write_lease_active: false,
                    completed_summary: if changed_target_files.is_empty() {
                        "Tạm dừng chờ khảo sát bổ sung từ Helium.".into()
                    } else {
                        format!(
                            "Đã lưu tiến độ ({} tệp: {}) và tạm dừng chờ Helium khảo sát bổ sung.",
                            changed_target_files.len(),
                            changed_target_files.join(", ")
                        )
                    },
                    known_gaps,
                    blockers: vec![],
                    next_action: "Tiếp tục đúng bước sau khi Helium trả kết quả khảo sát.".into(),
                    updated_at: now.clone(),
                };
                v4_router::save_checkpoint_locked(&mut g, &self.store, cp_pause);
            }
            if confirmed_stop && op_rec.kind == OperationKind::SurveyOrResearch {
                // Strict 1-to-1 correlation via `helium_req:<msg_id>` token in `assembly_mode`.
                // A non-dynamic survey (`None`) NEVER touches unrelated open `ResearchRequest`s!
                if let Some(target_req_id) = op_rec
                    .assembly_mode
                    .split(';')
                    .find_map(|p| p.strip_prefix("helium_req:"))
                {
                    if op_rec.state == OperationState::Completed {
                        let mut matched_req: Option<(String, crate::orchestration::v4_department::DepartmentRole, String, Vec<String>)> = None;
                        for m in &mut g.v4.agent_messages {
                            if m.message_id == target_req_id
                                && m.kind == crate::orchestration::v4_department::AgentMessageKind::ResearchRequest
                                && m.delivery_state != crate::orchestration::v4_department::MessageDeliveryState::Handled
                                && m.delivery_state != crate::orchestration::v4_department::MessageDeliveryState::Stale
                            {
                                m.delivery_state = crate::orchestration::v4_department::MessageDeliveryState::Handled;
                                m.handled_at = now.clone();
                                let clone = m.clone();
                                let _ = self.store.update_v4_agent_message(&clone);
                                matched_req = Some((m.message_id.clone(), m.sender, m.project_id.clone(), m.refs.clone()));
                                break;
                            }
                        }
                        if let Some((req_id, requester_role, proj_id, req_refs)) = matched_req {
                            let body_text = if evidence_summary.trim().is_empty() {
                                "Helium hoàn tất khảo sát bổ sung.".to_string()
                            } else {
                                evidence_summary.clone()
                            };
                            let first_line: String = body_text
                                .lines()
                                .map(|l| l.trim())
                                .find(|l| !l.is_empty())
                                .unwrap_or("Helium hoàn tất khảo sát bổ sung.")
                                .chars()
                                .take(180)
                                .collect();
                            let ctx_rev = g.v4.next_context_revision(&task_id);
                            let res_env = crate::orchestration::v4_department::AgentMessageEnvelope {
                                message_id: format!("MSG-{}", &Uuid::new_v4().simple().to_string()[..12]),
                                idempotency_key: format!("dyn_res_result:{}:{}", req_id, op_rec.operation_id),
                                schema_version: 4,
                                project_id: proj_id,
                                task_id: task_id.clone(),
                                stage_id: String::new(),
                                step_id: op_rec.operation_id.clone(),
                                attempt_id: attempt_id.to_string(),
                                sender: crate::orchestration::v4_department::DepartmentRole::Helium,
                                recipient: requester_role,
                                sender_session_id: finalized_slot_session_id.clone(),
                                thread_id: task_id.clone(),
                                reply_to: req_id.clone(),
                                correlation_id: req_id,
                                kind: crate::orchestration::v4_department::AgentMessageKind::ResearchResult,
                                summary: first_line,
                                body: body_text,
                                refs: req_refs,
                                context_revision: ctx_rev,
                                plan_revision: 1,
                                code_revision: String::new(),
                                grant_id: String::new(),
                                sent_at: now.clone(),
                                delivery_state: crate::orchestration::v4_department::MessageDeliveryState::Handled,
                                received_at: now.clone(),
                                handled_at: now.clone(),
                                priority: 2,
                            };
                            v4_router::record_agent_message_locked(&mut g, &self.store, res_env);
                            g.sync_v4_snapshot();
                        }
                    } else if matches!(
                        op_rec.state,
                        OperationState::Failed | OperationState::Cancelled | OperationState::Interrupted
                    ) {
                        for m in &mut g.v4.agent_messages {
                            if m.message_id == target_req_id
                                && m.kind == crate::orchestration::v4_department::AgentMessageKind::ResearchRequest
                                && m.delivery_state != crate::orchestration::v4_department::MessageDeliveryState::Handled
                                && m.delivery_state != crate::orchestration::v4_department::MessageDeliveryState::Stale
                            {
                                m.delivery_state = crate::orchestration::v4_department::MessageDeliveryState::Failed;
                                m.handled_at = now.clone();
                                let clone = m.clone();
                                let _ = self.store.update_v4_agent_message(&clone);
                                break;
                            }
                        }
                        g.sync_v4_snapshot();
                    }
                }
            }

            // V4.0 §7.4 & §10.1: Persist durable StructuredCheckpoint & VerificationReport on completion.
            if confirmed_stop && op_rec.state == OperationState::Completed {
                let actor_role = v4_router::slot_to_department_role(slot_id);
                let ctx_rev = g.v4.next_context_revision(&task_id).saturating_sub(1).max(1);
                let req_rev = g.v4.latest_requirement_version(&task_id).max(1);
                let plan_rev = g.snapshot.v31.current_plan_version(&task_id);
                let grant_id = g
                    .v4
                    .active_delegation_for_task(&task_id, Utc::now().timestamp_millis())
                    .map(|d| d.delegation_id.clone());
                let cached_head = g
                    .snapshot
                    .v31
                    .latest_git_head_by_project
                    .get(&ws_path)
                    .cloned()
                    .unwrap_or_default();
                let cp_v4 = crate::orchestration::v4_department::StructuredCheckpoint {
                    checkpoint_id: format!("CPV4-{}-{}", task_id, &Uuid::new_v4().simple().to_string()[..8]),
                    workflow_id: task_id.clone(),
                    step_id: op_rec.operation_id.clone(),
                    attempt_id: attempt_id.to_string(),
                    actor: actor_role,
                    session_id: finalized_slot_session_id.clone(),
                    context_revision: ctx_rev,
                    plan_revision: plan_rev as u64,
                    requirements_revision: req_rev,
                    repo_head: cached_head.clone(),
                    dirty_files: changed_target_files.clone(),
                    grant_id,
                    write_lease_active: false,
                    completed_summary: evidence_summary.chars().take(480).collect(),
                    known_gaps: vec![],
                    blockers: vec![],
                    next_action: if revision_verdict.is_some() {
                        "Chạy vòng sửa đổi theo phản hồi kiểm chứng.".into()
                    } else {
                        "Tiếp tục bước kế tiếp trong quy trình.".into()
                    },
                    updated_at: now.clone(),
                };
                v4_router::save_checkpoint_locked(&mut g, &self.store, cp_v4);
                if op_rec.kind == OperationKind::IndependentVerification {
                    // P2-2: Strict structured `VERDICT:` line check (never match bare `"APPROVE"` substring
                    // which could misclassify `"do not approve"` as PASS!).
                    let overall_v = if revision_verdict.is_some() {
                        crate::orchestration::v4_department::StructuredVerdictKind::Fail
                    } else if let Some(parsed_line) = evidence_summary.lines().rev().find_map(|l| {
                        let clean = l
                            .trim()
                            .trim_matches(|c| matches!(c, '*' | '`' | '#' | '-' | '>'))
                            .trim()
                            .to_ascii_uppercase();
                        clean.strip_prefix("VERDICT:").map(|r| r.trim().to_string())
                    }) {
                        if parsed_line.starts_with("FAIL") {
                            crate::orchestration::v4_department::StructuredVerdictKind::Fail
                        } else if parsed_line.starts_with("BLOCKED") {
                            crate::orchestration::v4_department::StructuredVerdictKind::Blocked
                        } else if parsed_line.starts_with("UNVERIFIED") {
                            crate::orchestration::v4_department::StructuredVerdictKind::Unverified
                        } else if parsed_line.starts_with("PASS_WITH_NOTES") {
                            crate::orchestration::v4_department::StructuredVerdictKind::PassWithNotes
                        } else if parsed_line.starts_with("PASS") {
                            crate::orchestration::v4_department::StructuredVerdictKind::Pass
                        } else {
                            crate::orchestration::v4_department::StructuredVerdictKind::Unverified
                        }
                    } else {
                        crate::orchestration::v4_department::StructuredVerdictKind::Unverified
                    };
                    let rep_v4 = crate::orchestration::v4_department::StructuredVerificationReport {
                        report_id: format!("VR-{}-{}", task_id, &Uuid::new_v4().simple().to_string()[..8]),
                        task_id: task_id.clone(),
                        step_id: op_rec.operation_id.clone(),
                        verifier: actor_role,
                        overall_verdict: overall_v,
                        code_revision: cached_head,
                        binary_sha256: String::new(),
                        criteria: vec![],
                        security_findings: vec![],
                        limitations: vec![],
                        created_at: now.clone(),
                    };
                    v4_router::record_verification_report_locked(&mut g, &self.store, rep_v4);
                }
            }

            let ctrl_rec = g.orchestration.control.clone();
            g.push_event(
                "ORCH-END",
                slot_id.display_name(),
                format!(
                    "{} ({}) -> {} (stop_confirmed={})",
                    op_rec.operation_id,
                    op_rec.kind.short_label(),
                    op_rec.state.label(),
                    confirmed_stop
                ),
                op_rec.state.label(),
            );
            let mut op_rec = op_rec;
            if can_spawn_dynamic_helium {
                if let Some(op_m) = g.orchestration.operation(op_id) {
                    op_rec.depends_on_ops = op_m.depends_on_ops.clone();
                    op_rec.blocker_reason = op_m.blocker_reason.clone();
                    op_rec.updated_at = op_m.updated_at.clone();
                }
            }
            (
                op_rec.state,
                ctrl_rec,
                task_rec,
                op_rec,
                att_rec,
                assign_rec,
                updated_ownerships,
                updated_bres,
                updated_budget,
                revision_cycle_ops,
                created_scope_approval,
                superseded_task_for_store,
                artifact_for_store,
                checkpoint_for_store,
                proposal_for_store,
                slot_id,
                ws_path,
            )
        };

        // Persist ALL finalized orchestration & governance rows atomically in ONE persistent-connection `WAL` transaction (`Stage 4B AUD-22`)!
        let slot_persisted_rec = {
            let g = self.inner.lock().unwrap();
            g.snapshot.slot(slot_id_for_persist).to_persisted(&ws_for_persist)
        };
        let _ = self.store.persist_finalized_operation_atomic(
            &ctrl_rec,
            task_rec.as_ref(),
            &op_rec,
            &revision_cycle_ops,
            superseded_task_for_store.as_deref(),
            artifact_for_store.as_ref(),
            att_rec.as_ref(),
            assign_rec.as_ref(),
            &updated_ownerships,
            updated_bres.as_ref(),
            updated_budget.as_ref(),
            &slot_persisted_rec,
        );
        if let Some(ref ap) = created_scope_approval {
            let _ = self.store.upsert_governance_approval(ap);
        }
        if let Some(ref cp) = checkpoint_for_store {
            let _ = self.store.upsert_v31_blocker_checkpoint(cp);
        }
        if let Some(ref prop) = proposal_for_store {
            let _ = self.store.v31_upsert_codex_proposal(prop);
        }
        if final_state == OperationState::Completed || artifact_for_store.is_some() {
            sync_task_bridge_docs_shared(&self.inner, &self.store, &op_rec.task_id, true);
        }
        refresh_cached_workspace_fs_shared(&self.inner);
        {
            let mut g = self.inner.lock().unwrap();
            g.sync_governance_snapshot();
            g.sync_orchestration_snapshot();
        }
        self.emit();
        Ok(final_state)
    }
}

fn sync_task_bridge_docs_shared(
    inner: &Arc<TrackedRuntimeMutex>,
    store: &StateStore,
    task_id: &str,
    rebuild_index: bool,
) {
    let (settings, target_task, all_tasks, all_ops, vcp_map) = {
        let g = inner.lock().unwrap();
        let Some(t) = g.orchestration.task(task_id).cloned() else {
            return;
        };
        let mut vmap = HashMap::new();
        for vr in &g.snapshot.governance.verification_refs {
            if vr.summary.contains("VCP Local Commit ") {
                let tid = vr
                    .candidate_id
                    .strip_prefix("vcp-")
                    .unwrap_or(vr.candidate_id.as_str())
                    .to_string();
                vmap.insert(tid, vr.summary.clone());
            }
        }
        (
            g.snapshot.app_settings.clone(),
            t,
            g.orchestration.tasks.clone(),
            g.orchestration.operations.clone(),
            vmap,
        )
    };

    let Ok(Some(paths)) = bridge_docs::sync_task_bridge_documents_with_options(
        &settings,
        &target_task,
        &all_tasks,
        &all_ops,
        &vcp_map,
        rebuild_index,
    ) else {
        return;
    };

    let updated_arts: Vec<ArtifactRegistryRecord> = {
        let mut g = inner.lock().unwrap();
        let mut changed = Vec::new();
        for art in &mut g.snapshot.artifacts_registry {
            if art.task_id != target_task.task_id {
                continue;
            }
            let new_loc: Option<PathBuf> = match art.artifact_type.as_str() {
                "plan" | "research" => Some(paths.plan_md.clone()),
                "implementation" => paths.impl_md.clone(),
                "verification" => paths.verify_md.clone(),
                "review" => paths.review_vcp_md.clone(),
                // Preserve `"<workspace> (<commit_hash>)"` on `vcp_commit` records so commit SHA provenance stays in `location_ref`!
                _ => None,
            };
            if let Some(p) = new_loc {
                let p_str = p.to_string_lossy().to_string();
                if art.location_ref != p_str {
                    art.location_ref = p_str;
                    changed.push(art.clone());
                }
            }
        }
        changed
    };
    for art in &updated_arts {
        let _ = store.upsert_artifact_registry_record(art);
    }
}

impl RuntimeManager {
    /// Triggers mandatory reassessment after consecutive revision failures (`IV.8`, `5.4.2`, `Stage 4B AUD-22` atomic tx + rollback).
    pub(crate) fn reassess_orchestrated_task(
        &self,
        task_id: &str,
        rationale: &str,
    ) -> Result<OrchestratedTask, String> {
        let (prev_task, prev_budgets, task, bres, budget) = {
            let mut g = self.inner.lock().unwrap();
            let prev_task = g
                .orchestration
                .task(task_id)
                .cloned()
                .ok_or_else(|| format!("Task '{}' not found.", task_id))?;
            let prev_budgets = g.snapshot.budgets.clone();
            let mut budgets = prev_budgets.clone();
            let (task, bres, budget) =
                g.orchestration
                    .perform_task_reassessment(task_id, rationale, &mut budgets)?;
            g.snapshot.budgets = budgets;
            g.sync_orchestration_snapshot();
            (prev_task, prev_budgets, task, bres, budget)
        };
        if let Err(err) = self.store.persist_reassessment_atomic(&task, &bres, &budget) {
            let mut g = self.inner.lock().unwrap();
            if let Some(t) = g.orchestration.task_mut(&prev_task.task_id) {
                *t = prev_task;
            }
            g.orchestration
                .budget_reservations
                .retain(|r| r.reservation_id != bres.reservation_id);
            g.snapshot.budgets = prev_budgets;
            g.sync_orchestration_snapshot();
            return Err(err);
        }
        {
            let mut g = self.inner.lock().unwrap();
            g.push_event(
                "ORCH-REASSESS",
                "Orchestration",
                format!(
                    "Completed mandatory reassessment for {} (Reassessment budget {}/{})",
                    task_id, budget.used, budget.limit
                ),
                "Reassessed",
            );
        }
        self.emit();
        Ok(task)
    }

    pub fn accept_task_technically(&self, task_id: &str) -> Result<OrchestratedTask, String> {
        let (prev_task, task) = {
            let mut g = self.inner.lock().unwrap();
            let prev_task = g
                .orchestration
                .task(task_id)
                .cloned()
                .ok_or_else(|| format!("Task '{}' not found.", task_id))?;
            let t = g.orchestration.record_technical_acceptance(task_id)?;
            g.sync_orchestration_snapshot();
            (prev_task, t)
        };
        if let Err(err) = self.store.upsert_orchestrated_task(&task) {
            let mut g = self.inner.lock().unwrap();
            if let Some(t) = g.orchestration.task_mut(&prev_task.task_id) {
                *t = prev_task;
            }
            g.sync_orchestration_snapshot();
            return Err(err);
        }
        {
            let mut g = self.inner.lock().unwrap();
            g.push_event(
                "ORCH-TECH-ACC",
                "Codex",
                format!(
                    "Codex Technical Acceptance recorded for {} (Accepted; awaiting User Acceptance for Completed).",
                    task_id
                ),
                "Accepted",
            );
        }
        self.sync_task_bridge_docs(&task.task_id);
        self.emit();
        Ok(task)
    }

    fn ensure_task_write_grant_locked(
        g: &mut RuntimeInner,
        task_id: &str,
    ) -> Option<ApprovalRecord> {
        let task = g.orchestration.task(task_id)?.clone();
        let has_grant = g.governance.snapshot().approvals.iter().any(|ap| {
            ap.is_active_grant()
                && ap.action_kind == "write_workspace_source"
                && ap.target_slot_id == task.executor_slot.id_str()
                && (ap.task_id.is_empty() || ap.task_id == task.task_id)
        });
        if has_grant {
            return None;
        }
        let sess_gen = g.snapshot.slot(task.executor_slot).session_generation;
        let cond = ApprovalCondition {
            condition_id: "cond-streamlined-write".into(),
            description: format!(
                "Write access restricted to target paths: {}",
                task.target_paths.join(", ")
            ),
            allowed_path_prefixes: task.target_paths.clone(),
            requires_independent_verification: true,
            satisfied: true,
        };
        let created = g.governance.create_approval_request(
            "write_workspace_source",
            task.executor_slot,
            &task.project_id,
            &task.workspace_path,
            &task.task_id,
            sess_gen,
            ApprovalScope::Task,
            "Cho phép ghi trong phạm vi tệp của bước đã duyệt",
            vec![cond.clone()],
        );
        let approved = g
            .governance
            .decide_approval(
                &created.approval_id,
                ApprovalActor::ProductAuthorityUi,
                ApprovalStatus::Approved,
                Some(vec![cond]),
                "Cấp quyền ghi cho bước được người dùng kích hoạt",
            )
            .ok();
        g.sync_governance_snapshot();
        approved
    }

    fn advance_active_task_to_next_group_step_locked(
        g: &mut RuntimeInner,
        completed_tid: &str,
    ) -> Option<crate::orchestration::OrchestrationControlRecord> {
        if g.orchestration.control.active_task_id != completed_tid {
            return None;
        }
        let cur_task = g.orchestration.task(completed_tid)?;
        let proj_id = cur_task.project_id.clone();
        let proj_refs: Vec<&OrchestratedTask> = g
            .orchestration
            .tasks
            .iter()
            .filter(|t| {
                t.project_id == proj_id
                    && !t.blocker_reason.starts_with("[SUPERSEDED_REPLAN]")
            })
            .collect();
        let anchor = proj_refs
            .iter()
            .copied()
            .find(|t| t.task_id == completed_tid)?;
        let group = crate::mobile_sync::dto::collect_viewed_plan_tasks(&proj_refs, anchor, false);
        let next_tid = group
            .iter()
            .find(|cand| {
                cand.task_id != completed_tid
                    && !matches!(
                        cand.state,
                        TaskState::Completed | TaskState::Accepted | TaskState::Cancelled
                    )
                    && !cand.user_accepted
                    && cand.depends_on.iter().all(|dep_id| {
                        g.orchestration.task(dep_id).is_none_or(|dep| {
                            matches!(dep.state, TaskState::Accepted | TaskState::Completed)
                        })
                    })
            })
            .map(|cand| cand.task_id.clone())?;
        g.orchestration.control.active_task_id = next_tid;
        g.orchestration.control.updated_at = Utc::now().to_rfc3339();
        Some(g.orchestration.control.clone())
    }

    pub fn accept_task_as_user(&self, task_id: &str) -> Result<OrchestratedTask, String> {
        let (prev_task, task, acc_rec, advanced_ctrl) = {
            let mut g = self.inner.lock().unwrap();
            let prev_task = g
                .orchestration
                .task(task_id)
                .cloned()
                .ok_or_else(|| format!("Task '{}' not found.", task_id))?;
            // V3.1 P0-01/P0-03: Block user acceptance if V3.1 open defects or blocking pending requests exist
            let has_open_defects = g
                .snapshot
                .v31
                .open_defects
                .iter()
                .any(|d| d.workflow_id == task_id);
            let has_blocking_pending = g
                .snapshot
                .v31
                .pending_requests
                .iter()
                .any(|p| p.workflow_id == task_id && p.blocking);
            if has_open_defects || has_blocking_pending {
                let host_id = self.v31_host_id();
                if let Err(code) = v31_ops::check_v31_transition_gate(
                    &g.snapshot,
                    task_id,
                    "",
                    "",
                    "accept_workflow",
                    "User",
                    "accept",
                    &[],
                    None,
                    &prev_task.workspace_path,
                    &host_id,
                    "",
                ) {
                    return Err(format!(
                        "V31_ACCEPT_BLOCKED ({}): Còn lỗi mở hoặc yêu cầu cấp quyền chưa xử lý.",
                        code
                    ));
                }
            }
            let t = g.orchestration.record_user_acceptance_and_complete(task_id)?;
            let pv = g.snapshot.v31.current_plan_version(task_id);
            let acc_rec = crate::orchestration::v31_hardening::AcceptanceHistoryRecord {
                acceptance_id: format!(
                    "ACC-{}",
                    &Uuid::new_v4().simple().to_string()[..8].to_uppercase()
                ),
                workflow_id: task_id.to_string(),
                plan_version: pv,
                accepted_at_ms: Utc::now().timestamp_millis(),
                accepted_by: "User (DA3)".to_string(),
                note: format!("Nghiệm thu hoàn tất v{} cho '{}'.", pv, t.title),
            };
            g.snapshot
                .v31
                .acceptance_history
                .entry(task_id.to_string())
                .or_default()
                .push(acc_rec.clone());
            g.snapshot.v31.business_status.insert(
                task_id.to_string(),
                crate::orchestration::v31_hardening::BusinessStatus::Accepted,
            );
            let advanced_ctrl = if !g.orchestration.control.manual_pause_active {
                Self::advance_active_task_to_next_group_step_locked(&mut g, task_id)
            } else {
                None
            };
            g.sync_orchestration_snapshot();
            (prev_task, t, acc_rec, advanced_ctrl)
        };
        let _ = self.store.v31_insert_acceptance_history(&acc_rec);
        if let Err(err) = self.store.upsert_orchestrated_task(&task) {
            let mut g = self.inner.lock().unwrap();
            if let Some(t) = g.orchestration.task_mut(&prev_task.task_id) {
                *t = prev_task;
            }
            g.sync_orchestration_snapshot();
            return Err(err);
        }
        if let Some(ref ctrl) = advanced_ctrl {
            let _ = self.store.save_orchestration_control(ctrl);
            self.ensure_task_executor_write_grant(&ctrl.active_task_id);
        }
        {
            let mut g = self.inner.lock().unwrap();
            g.push_event(
                "ORCH-COMPLETE",
                "Product Authority",
                format!("User Acceptance recorded; {} finalized as Completed.", task_id),
                "Completed",
            );
        }
        self.sync_task_bridge_docs(&task.task_id);
        self.emit();
        Ok(task)
    }

    /// 1-Click Product Authority (`DA3`) Fast-Track Acceptance Override (`Stage 3.9 Deliverable 3`, `GOV-G01` `DA3 > DA2`):
    /// Accepts already-verified work when `IndependentVerification` (`Carbon`) completed with `PASS`,
    /// binds live SHA-256 `verified_digest_json` (`EIC12`), retires unexecuted trailing revision steps,
    /// records a durable `DA3` governance decision + `"DA3-FAST-ACCEPT"` event, and finalizes the task as `Completed`.
    pub fn accept_verified_work_and_skip_queued_revision(
        &self,
        task_id: &str,
    ) -> Result<OrchestratedTask, String> {
        let (ws_path, target_paths, vi) = {
            let g = self.inner.lock().unwrap();
            let vi = g.snapshot.app_settings.language.trim() != "en";
            if g.snapshot.active_operations() > 0
                || g.orchestration.control.active_execution_op_id.is_some()
                || g.orchestration
                    .operations
                    .iter()
                    .any(|o| o.state.is_in_flight())
            {
                return Err(if vi {
                    "Không thể chốt nghiệm thu nhanh khi vẫn đang có lượt thực thi đang chạy.".into()
                } else {
                    "Cannot fast-accept while an operation or turn is still in flight.".into()
                });
            }
            if g.orchestration.operations.iter().any(|o| {
                o.state == OperationState::Unknown
                    || (o.state == OperationState::Interrupting && !o.stop_confirmed)
            }) || g.governance.snapshot().ownerships.iter().any(|own| {
                matches!(
                    own.state,
                    OwnershipState::UncertainReconciliationRequired | OwnershipState::Suspended
                )
            }) {
                return Err(if vi {
                    "Cần đối soát các thao tác Unknown hoặc khóa ghi Uncertain/Suspended trước khi chốt nghiệm thu.".into()
                } else {
                    "Reconcile Unknown operations or Uncertain/Suspended workspace holds before fast-accepting.".into()
                });
            }
            let Some(task) = g.orchestration.task(task_id) else {
                return Err(if vi {
                    format!("Không tìm thấy tác vụ '{}'.", task_id)
                } else {
                    format!("Task '{}' not found.", task_id)
                });
            };
            if matches!(task.state, TaskState::Completed | TaskState::Cancelled) {
                return Err(if vi {
                    format!(
                        "Tác vụ '{}' đang ở trạng thái '{}' nên không cần chốt nhanh.",
                        task_id,
                        task.state.label()
                    )
                } else {
                    format!(
                        "Task '{}' is already '{}' and cannot be fast-accepted.",
                        task_id,
                        task.state.label()
                    )
                });
            }
            let passing_ver_seq = g
                .orchestration
                .operations
                .iter()
                .filter(|o| {
                    o.task_id == task_id
                        && o.kind == OperationKind::IndependentVerification
                        && o.state == OperationState::Completed
                        && crate::orchestration::plan::response_requests_revision(
                            &o.evidence_summary,
                        )
                        .is_none()
                })
                .map(|o| o.sequence_order)
                .min();
            let Some(min_pass_seq) = passing_ver_seq else {
                return Err(if vi {
                    "Chỉ cho phép Chốt Đạt nhanh khi đã có ít nhất 1 bước Kiểm chứng Độc lập hoàn tất Đạt (PASS).".into()
                } else {
                    "Fast-track acceptance requires at least one completed passing IndependentVerification step.".into()
                });
            };
            let has_post_ver_revision_loop = (task.reassessment_required
                && !task.reassessment_completed)
                || g.orchestration.operations.iter().any(|o| {
                    o.task_id == task_id
                        && o.sequence_order > min_pass_seq
                        && matches!(
                            o.kind,
                            OperationKind::ReviseImplementation
                                | OperationKind::IndependentVerification
                                | OperationKind::TechnicalReview
                        )
                        && matches!(
                            o.state,
                            OperationState::Created
                                | OperationState::Queued
                                | OperationState::Ready
                                | OperationState::Waiting
                                | OperationState::Blocked
                        )
                });
            if !has_post_ver_revision_loop {
                return Err(if vi {
                    "Tác vụ không có vòng sửa đổi thừa nào đang chờ sau bước Kiểm chứng Đạt.".into()
                } else {
                    "Task has no queued post-verification revision loop to skip.".into()
                });
            }
            (task.workspace_path.clone(), task.target_paths.clone(), vi)
        };

        if !target_paths.is_empty() {
            verify_all_target_files_exist_non_empty(&ws_path, &target_paths)?;
        }
        let verified_digest_json = if target_paths.is_empty() {
            "{}".to_string()
        } else {
            let manifest = compute_target_files_digest_manifest(&ws_path, &target_paths)?;
            serde_json::to_string(&manifest).unwrap_or_default()
        };

        let (
            task_rec,
            retired_ops,
            deactivated_assigns,
            released_bres,
            dec_rec,
            ctrl_rec,
            audit_title,
            audit_body,
        ) = {
            let mut g = self.inner.lock().unwrap();
            // Re-verify quiet state under lock before mutating
            if g.snapshot.active_operations() > 0
                || g.orchestration.control.active_execution_op_id.is_some()
                || g.orchestration
                    .operations
                    .iter()
                    .any(|o| o.state.is_in_flight())
            {
                return Err(if vi {
                    "Không thể chốt nghiệm thu nhanh khi đang có bước điều phối đang chạy.".into()
                } else {
                    "Cannot fast-accept while an orchestrated operation is in flight.".into()
                });
            }
            let now = Utc::now().to_rfc3339();
            let skip_note = if vi {
                "Bỏ qua bởi Người dùng (DA3): Bước Kiểm chứng Độc lập trước đó đã Đạt (PASS).".to_string()
            } else {
                "Skipped by Product Authority (DA3): Prior IndependentVerification already PASSED.".to_string()
            };

            let mut retired_ops = Vec::new();
            let mut retired_op_ids = Vec::new();
            let mut retired_assign_ids = Vec::new();
            for op in &mut g.orchestration.operations {
                if op.task_id == task_id
                    && !matches!(op.state, OperationState::Completed | OperationState::Cancelled)
                {
                    op.state = OperationState::Cancelled;
                    op.stop_confirmed = true;
                    op.waiting_reason = None;
                    op.blocker_reason.clear();
                    op.evidence_summary = skip_note.clone();
                    op.updated_at = now.clone();
                    retired_op_ids.push(op.operation_id.clone());
                    if !op.assignment_id.is_empty() {
                        retired_assign_ids.push(op.assignment_id.clone());
                    }
                    retired_ops.push(op.clone());
                }
            }
            for oid in &retired_op_ids {
                g.snapshot.blocked_tool_requests.remove(oid);
                g.pending_user_escalation_reasons.remove(oid);
                g.in_turn_da3_escalated_ops.remove(oid);
                g.clear_auto_da2_postblock_attempts(oid);
            }

            let mut deactivated_assigns = Vec::new();
            for asg in &mut g.orchestration.assignments {
                if asg.active
                    && asg.task_id == task_id
                    && (retired_assign_ids.contains(&asg.assignment_id) || !retired_op_ids.is_empty())
                {
                    asg.active = false;
                    asg.updated_at = now.clone();
                    deactivated_assigns.push(asg.clone());
                }
            }

            let mut released_bres = Vec::new();
            let bres_ids: Vec<String> = g
                .orchestration
                .budget_reservations
                .iter()
                .filter(|r| {
                    r.state == crate::orchestration::BudgetReservationState::Reserved
                        && retired_op_ids.contains(&r.operation_id)
                })
                .map(|r| r.reservation_id.clone())
                .collect();
            for rid in bres_ids {
                if let Ok(rel) = g.orchestration.release_budget_reservation(&rid) {
                    released_bres.push(rel);
                }
            }

            let task_rec = {
                let Some(t) = g.orchestration.task_mut(task_id) else {
                    return Err(format!("Task '{}' not found.", task_id));
                };
                t.reassessment_required = false;
                t.reassessment_completed = true;
                t.consecutive_revision_failures = 0;
                t.blocker_reason.clear();
                t.verified_digest_json = verified_digest_json.clone();
                t.technical_accepted = true;
                t.user_accepted = true;
                t.state = TaskState::Completed;
                t.updated_at = now.clone();
                t.clone()
            };

            let eval = PermissionEvaluation {
                outcome: PermissionOutcome::Allowed,
                required_authority: AuthorityTier::Da3ProductAuthority,
                autonomy_class: AutonomyDecisionClass::ProductAuthorityRequired,
                enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                rule_refs: vec!["GOV-G01".into(), "IV.9".into(), "EIC12".into()],
                matched_approval_id: None,
                explanation: format!(
                    "[DA3 Fast-Track Acceptance] Product Authority accepted verified work on '{}' and retired {} redundant revision step(s) after passing IndependentVerification.",
                    task_rec.task_id,
                    retired_ops.len()
                ),
                evaluated_at: now.clone(),
            };
            let dec = g.record_eval_decision(
                task_rec.verifier_slot,
                AgentRole::IndependentReviewer,
                "da3_fast_track_accept_verified_work",
                &task_rec.workspace_path,
                &eval,
            );

            let feedback = if vi {
                format!(
                    "✓ Đã chốt nghiệm thu {} theo kết quả Kiểm chứng Độc lập (PASS) và hủy {} bước sửa đổi thừa.",
                    task_rec.task_id,
                    retired_ops.len()
                )
            } else {
                format!(
                    "✓ Fast-accepted {} based on passing IndependentVerification and retired {} redundant revision step(s).",
                    task_rec.task_id,
                    retired_ops.len()
                )
            };
            if !g.orchestration.control.manual_pause_active {
                g.orchestration.control.control_state = OrchestrationControlState::Idle;
                let _ = Self::advance_active_task_to_next_group_step_locked(&mut g, &task_rec.task_id);
            }
            g.orchestration.control.last_feedback = feedback.clone();
            g.orchestration.control.updated_at = now.clone();
            let ctrl = g.orchestration.control.clone();
            g.sync_governance_snapshot();
            g.sync_orchestration_snapshot();
            g.push_event(
                "DA3-FAST-ACCEPT",
                "Product Authority",
                feedback,
                "Completed",
            );

            let a_title = "DA3 Fast-Track Acceptance (Verified PASS)".to_string();
            let a_body = format!(
                "**[DA3 Fast-Track Acceptance · {}]** ✓ Người dùng (`DA3`) đã chốt nghiệm thu dựa trên báo cáo Kiểm chứng Độc lập (`PASS`) của **{}** và bỏ qua {} bước sửa đổi thừa.\n- Tệp mục tiêu đã khóa SHA-256 (`EIC12`): `{}`",
                task_rec.task_id,
                task_rec.verifier_slot.display_name(),
                retired_ops.len(),
                if task_rec.target_paths.is_empty() {
                    "(read-only / no target files)".to_string()
                } else {
                    task_rec.target_paths.join(", ")
                }
            );
            (
                task_rec,
                retired_ops,
                deactivated_assigns,
                released_bres,
                dec,
                ctrl,
                a_title,
                a_body,
            )
        };

        self.store.persist_fast_accept_atomic(
            &retired_ops,
            &deactivated_assigns,
            &released_bres,
            &dec_rec,
            &task_rec,
            &ctrl_rec,
        )?;
        if ctrl_rec.active_task_id != task_rec.task_id && !ctrl_rec.active_task_id.is_empty() {
            self.ensure_task_executor_write_grant(&ctrl_rec.active_task_id);
        }
        self.orch_ctx()
            .post_codex_da2_audit_card(&task_rec.task_id, &audit_title, &audit_body);
        self.sync_task_bridge_docs(&task_rec.task_id);
        self.emit();
        Ok(task_rec)
    }

    #[allow(dead_code)]
    pub fn enqueue_revision_for_task(
        &self,
        task_id: &str,
        slot_id: SlotId,
        depends_on_op: Option<String>,
    ) -> Result<RuntimeOperation, String> {
        let op = {
            let mut g = self.inner.lock().unwrap();
            let op = g
                .orchestration
                .enqueue_revision_operation(task_id, slot_id, depends_on_op)?;
            g.sync_orchestration_snapshot();
            op
        };
        self.store.upsert_orchestration_operation(&op)?;
        self.emit();
        Ok(op)
    }

    #[allow(dead_code)]
    pub fn enqueue_independent_readonly_op(
        &self,
        task_id: &str,
        slot_id: SlotId,
        kind: OperationKind,
    ) -> Result<RuntimeOperation, String> {
        let op = {
            let mut g = self.inner.lock().unwrap();
            let op = g
                .orchestration
                .enqueue_independent_readonly_operation(task_id, slot_id, kind)?;
            g.sync_orchestration_snapshot();
            op
        };
        self.store.upsert_orchestration_operation(&op)?;
        self.emit();
        Ok(op)
    }

    /// Selects and dispatches the next eligible operation according to the active `ExecutionMode` (`APM01–APM04`).
    /// For live slots, dispatches the prompt onto the connected native adapter and records it into
    /// that slot's durable `conversation_messages` without cross-slot contamination (`5.6.3`).
    #[allow(dead_code)]
    pub fn step_next_orchestration(&self, workspace: &str) -> Result<String, String> {
        self.orch_ctx().step_next_orchestration(workspace)
    }

    #[allow(dead_code)]
    pub fn start_orchestration(&self, workspace: &str) -> Result<String, String> {
        {
            let g = self.inner.lock().unwrap();
            if g.orchestration.control.manual_pause_active
                || g.orchestration.control.control_state == OrchestrationControlState::Paused
            {
                return Err(
                    "Orchestration is manually Paused. Click Resume explicitly before starting.".into(),
                );
            }
        }
        self.orch_ctx().step_next_orchestration(workspace)
    }

    /// Translates `source_text` to Vietnamese on demand via the isolated AGY Sidecar Translator,
    /// or toggles `Show / Hide` in `0ms` (`0` tokens) when an up-to-date SHA-256 cached translation already exists (`Stage 1 Layer 3`).
    pub fn translate_or_toggle_vi(&self, source_key: String, source_text: String) {
        let key = source_key.trim().to_string();
        let trimmed = source_text.trim().to_string();
        if key.is_empty() || trimmed.is_empty() {
            return;
        }
        let hash = translation_source_hash(&trimmed);

        // 1. In-memory SHA-256 cache hit -> toggle show/hide instantaneously (0ms, 0 tokens)!
        {
            let mut g = self.inner.lock().unwrap();
            if g.snapshot.translating_keys.contains(&key) {
                return;
            }
            if let Some(existing) = g.snapshot.translations.get(&key) {
                if existing.source_hash == hash && !existing.translated_vi.trim().is_empty() {
                    if g.snapshot.hidden_translation_keys.contains(&key) {
                        g.snapshot.hidden_translation_keys.remove(&key);
                    } else {
                        g.snapshot.hidden_translation_keys.insert(key);
                    }
                    let snap = g.snapshot.clone();
                    drop(g);
                    (self.on_update)(snap);
                    return;
                }
            }
        }

        // 2. Durable SQLite `message_translations` cache hit -> hydrate & display in 0 tokens!
        if let Ok(Some(cached_vi)) = self.store.get_message_translation(&key, &hash) {
            let mut g = self.inner.lock().unwrap();
            g.snapshot.translations.insert(
                key.clone(),
                MessageTranslationRecord {
                    source_key: key.clone(),
                    source_hash: hash,
                    translated_vi: cached_vi,
                    updated_at: Utc::now().to_rfc3339(),
                },
            );
            g.snapshot.hidden_translation_keys.remove(&key);
            g.snapshot.translation_errors.remove(&key);
            let snap = g.snapshot.clone();
            drop(g);
            (self.on_update)(snap);
            return;
        }

        // 3. Cache miss -> mark `translating_keys` and run isolated SidecarTranslator asynchronously!
        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot.translating_keys.insert(key.clone());
            g.snapshot.translation_errors.remove(&key);
            let snap = g.snapshot.clone();
            drop(g);
            (self.on_update)(snap);
        }

        let translator = self.translator.clone();
        let store = self.store.clone();
        let inner = Arc::clone(&self.inner);
        let on_update = Arc::clone(&self.on_update);

        self.tokio_rt.spawn(async move {
            let key_guard = key.clone();
            let mut tr_guard = Some(ResetOnDrop::new({
                let inner_g = Arc::clone(&inner);
                let upd_g = Arc::clone(&on_update);
                move || {
                    let snap = {
                        let mut g = inner_g.lock().unwrap();
                        g.snapshot.translating_keys.remove(&key_guard);
                        g.snapshot.clone()
                    };
                    (upd_g)(snap);
                }
            }));
            let res = translator.translate_to_vietnamese(&trimmed).await;
            if let Some(mut tg) = tr_guard.take() {
                let _ = tg.0.take();
            }
            match res {
                Ok(vi_text) => {
                    let rec = store
                        .upsert_message_translation(&key, &hash, &vi_text)
                        .unwrap_or(MessageTranslationRecord {
                            source_key: key.clone(),
                            source_hash: hash,
                            translated_vi: vi_text,
                            updated_at: Utc::now().to_rfc3339(),
                        });
                    let snap = {
                        let mut g = inner.lock().unwrap();
                        g.snapshot.translating_keys.remove(&key);
                        g.snapshot.hidden_translation_keys.remove(&key);
                        g.snapshot.translation_errors.remove(&key);
                        g.snapshot.translations.insert(key, rec);
                        g.snapshot.clone()
                    };
                    (on_update)(snap);
                }
                Err(err) => {
                    let snap = {
                        let mut g = inner.lock().unwrap();
                        g.snapshot.translating_keys.remove(&key);
                        g.snapshot.translation_errors.insert(key, err);
                        g.snapshot.clone()
                    };
                    (on_update)(snap);
                }
            }
        });
    }

    /// Safely cleans up finished (`Completed`, `Cancelled`, `Failed`) and (when `include_unstarted_drafts == true`)
    /// unstarted idle draft tasks (`Ready` / `Draft` with zero completed, running, or unknown operations)
    /// along with their closed operations, attempts, released budget reservations, and task-scoped approvals (`Stage 3 Deliverable 3`, `X.16`, `X.18`).
    /// - Allowed **ONLY** when orchestration is completely `Idle` (`active_execution_op_id.is_none()` and zero `Running`/`Unknown`
    ///   operations or `Uncertain`/`Suspended` workspace holds).
    /// - **Strictly preserves:** All 5 Agent Slot session bindings, native conversations, `favorite_sessions`,
    ///   `registered_projects`, `app_settings`, `message_translations`, VCP commit audit records, and
    ///   **NEVER resets consumed `5/5/3/3/2` shared budgets** (`UNI-R042`, `REC-POL18`)!
    pub fn cleanup_finished_and_draft_tasks(
        &self,
        include_unstarted_drafts: bool,
    ) -> Result<usize, String> {
        let (removed_task_ids, removed_op_ids, ctrl_rec, remaining_links) = {
            let mut g = self.inner.lock().unwrap();
            let vi = g
                .snapshot
                .app_settings
                .language
                .trim()
                .eq_ignore_ascii_case("vi");

            if g.snapshot.has_any_orchestration_busy()
                || !g.snapshot.settings_busy_action.is_empty()
                && g.snapshot.settings_busy_action != "cleaning_tasks"
                || matches!(
                    g.orchestration.control.control_state,
                    OrchestrationControlState::PauseRequested
                        | OrchestrationControlState::CancelRequested
                )
            {
                return Err(if vi {
                    "Không thể dọn dẹp khi đang có lượt thực thi hoặc lệnh tạm dừng/hủy đang xử lý. Vui lòng chờ bước hiện tại dừng hẳn.".into()
                } else {
                    "Cannot clean up tasks while an operation or turn is actively in-flight. Wait for the active step to stop.".into()
                });
            }

            let has_unknown_or_hold = g.orchestration.operations.iter().any(|o| {
                o.state.is_in_flight() || o.state == OperationState::Unknown || !o.stop_confirmed
            }) || g.governance.snapshot().ownerships.iter().any(|own| {
                matches!(
                    own.state,
                    OwnershipState::Active
                        | OwnershipState::Suspended
                        | OwnershipState::UncertainReconciliationRequired
                )
            });
            if has_unknown_or_hold {
                return Err(if vi {
                    "Không thể dọn dẹp khi đang có thao tác Chưa xác định (Unknown) hoặc khóa ghi cần đối soát. Vui lòng đối soát an toàn trước.".into()
                } else {
                    "Cannot clean up tasks while Unknown operations or active/uncertain workspace ownership holds exist; reconcile first.".into()
                });
            }

            // Identify candidate tasks eligible for cleanup
            let mut cand_ids: HashSet<String> = HashSet::new();
            for t in &g.orchestration.tasks {
                let is_terminal = matches!(
                    t.state,
                    TaskState::Completed | TaskState::Cancelled | TaskState::Failed
                );
                let is_unstarted_draft = include_unstarted_drafts
                    && matches!(t.state, TaskState::Draft | TaskState::Ready)
                    && !t.reassessment_required
                    && g.orchestration
                        .operations
                        .iter()
                        .filter(|o| o.task_id == t.task_id)
                        .all(|o| {
                            matches!(
                                o.state,
                                OperationState::Created
                                    | OperationState::Queued
                                    | OperationState::Ready
                                    | OperationState::Waiting
                                    | OperationState::Blocked
                            )
                        });
                if is_terminal || is_unstarted_draft {
                    cand_ids.insert(t.task_id.clone());
                }
            }

            // Do not delete a completed upstream task if a kept in-progress/accepted task still depends on it
            loop {
                let mut keep_due_to_dep: Vec<String> = Vec::new();
                for t in &g.orchestration.tasks {
                    if !cand_ids.contains(&t.task_id) {
                        for dep in &t.depends_on {
                            if cand_ids.contains(dep) {
                                keep_due_to_dep.push(dep.clone());
                            }
                        }
                    }
                }
                if keep_due_to_dep.is_empty() {
                    break;
                }
                for dep in keep_due_to_dep {
                    cand_ids.remove(&dep);
                }
            }

            if cand_ids.is_empty() {
                let max_journal = clamp_max_journal_rows(
                    g.snapshot.app_settings.max_retained_journal_rows,
                );
                drop(g);
                let _ = self.store.prune_slot_journal(max_journal);
                return Ok(0);
            }

            let removed_tasks: Vec<String> = cand_ids.iter().cloned().collect();
            let removed_ops: Vec<String> = g
                .orchestration
                .operations
                .iter()
                .filter(|o| cand_ids.contains(&o.task_id))
                .map(|o| o.operation_id.clone())
                .collect();
            let removed_op_set: HashSet<String> = removed_ops.iter().cloned().collect();

            g.orchestration
                .tasks
                .retain(|t| !cand_ids.contains(&t.task_id));
            g.orchestration
                .operations
                .retain(|o| !cand_ids.contains(&o.task_id));
            g.orchestration
                .assignments
                .retain(|a| !cand_ids.contains(&a.task_id));
            g.orchestration
                .participations
                .retain(|p| !cand_ids.contains(&p.task_id));
            g.orchestration
                .attempts
                .retain(|att| !removed_op_set.contains(&att.operation_id));
            g.orchestration
                .budget_reservations
                .retain(|br| !removed_op_set.contains(&br.operation_id));

            // Remove closed task-scoped approvals & released ownerships for cleaned tasks (preserving project/global approvals & budgets!)
            let mut gov_snap = g.governance.snapshot();
            gov_snap
                .approvals
                .retain(|ap| ap.task_id.is_empty() || !cand_ids.contains(&ap.task_id));
            gov_snap.ownerships.retain(|own| {
                own.state != OwnershipState::Released
                    || own.task_id.is_empty()
                    || !cand_ids.contains(&own.task_id)
            });
            g.governance = GovernanceEngine::new(
                gov_snap.rules,
                gov_snap.approvals,
                gov_snap.ownerships,
                gov_snap.recent_decisions,
                gov_snap.verification_refs,
            );

            // Preserve VCP commit records in `artifacts_registry`, remove closed temporary artifacts for cleaned tasks
            g.snapshot.artifacts_registry.retain(|art| {
                art.artifact_type == "vcp_commit"
                    || art.task_id.is_empty()
                    || !cand_ids.contains(&art.task_id)
            });
            g.snapshot
                .plan_task_links
                .retain(|_, tid| !cand_ids.contains(tid));
            for tid in &cand_ids {
                g.task_dynamic_grants.remove(tid);
            }
            for oid in &removed_ops {
                g.snapshot.blocked_tool_requests.remove(oid);
                g.pending_user_escalation_reasons.remove(oid);
                g.in_turn_da3_escalated_ops.remove(oid);
                g.clear_auto_da2_postblock_attempts(oid);
            }

            if cand_ids.contains(&g.orchestration.control.active_task_id) {
                g.orchestration.control.active_task_id = g
                    .orchestration
                    .tasks
                    .first()
                    .map(|t| t.task_id.clone())
                    .unwrap_or_default();
                g.orchestration.last_handover_eval = None;
            }
            if !g.orchestration.control.manual_pause_active {
                g.orchestration.control.control_state = OrchestrationControlState::Idle;
            }
            g.orchestration.control.last_feedback = if vi {
                format!(
                    "Đã dọn sạch {} quy trình/tác vụ cũ an toàn (giữ nguyên phiên kết nối, mục yêu thích và ngân sách 5/5/3/3/2).",
                    removed_tasks.len()
                )
            } else {
                format!(
                    "Safely cleaned up {} finished/draft task(s) (sessions, favorites, and 5/5/3/3/2 budgets preserved).",
                    removed_tasks.len()
                )
            };
            g.orchestration.control.updated_at = Utc::now().to_rfc3339();

            let ctrl = g.orchestration.control.clone();
            let links = g.snapshot.plan_task_links.clone();
            g.sync_governance_snapshot();
            g.sync_orchestration_snapshot();
            g.push_event(
                "ORCH-CLEANUP",
                "Maintenance",
                ctrl.last_feedback.clone(),
                "Cleaned",
            );
            (removed_tasks, removed_ops, ctrl, links)
        };

        self.store.delete_tasks_and_closed_records_atomic(
            &removed_task_ids,
            &removed_op_ids,
            &ctrl_rec,
            &remaining_links,
        )?;
        self.refresh_cached_workspace_fs_info();
        self.emit();
        Ok(removed_task_ids.len())
    }

    pub fn shutdown_all(&self) {
        // Stage 4A (`AUD-16`): Trigger every active cancel token, connect abort, retry timer, and translator cancel
        // BEFORE awaiting async handles, and bound total shutdown to `<= 3 seconds`!
        {
            let mut g = self.inner.lock().unwrap();
            for (_, tx) in g.cancels.drain() {
                let _ = tx.send(());
            }
            for (_, ab) in g.connect_aborts.drain() {
                ab.abort();
            }
            if let Some(btx) = g.retry_backoff_cancel.take() {
                let _ = btx.send(());
            }
            g.codex_da2_active = false;
            g.snapshot.codex_mediating_permission = false;
            g.snapshot.retry_backoff_in_flight = false;
            g.snapshot.orch_busy_action.clear();
            g.snapshot.settings_busy_action.clear();
        }
        self.translator.cancel_active();

        let mut to_close = Vec::new();
        for slot in SlotId::ALL {
            if let Some(h) = self.handles.get(&slot) {
                to_close.push(Arc::clone(h));
            }
        }
        let translator = self.translator.clone();
        self.tokio_rt.block_on(async move {
            let _ = tokio::time::timeout(Duration::from_secs(3), async move {
                translator.shutdown().await;
                for h in to_close {
                    if let Some(conn) = h.lock().await.take() {
                        conn.shutdown().await;
                    }
                }
            })
            .await;
        });
    }

    #[cfg(test)]
    pub fn set_slot_operation_state_for_test(&self, slot_id: SlotId, state: SlotOperationState) {
        let mut g = self.inner.lock().unwrap();
        g.snapshot.slot_mut(slot_id).operation_state = state;
    }

    #[cfg(test)]
    pub fn simulate_inflight_slot_connect_for_test(
        &self,
        slot_id: SlotId,
        session_id: &str,
        generation: i64,
        seed_msg_body: &str,
    ) -> Arc<std::sync::atomic::AtomicBool> {
        let aborted_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let aborted_check = Arc::clone(&aborted_flag);
        let jh = self.tokio_rt.spawn(async move {
            struct MarkAbortedOnDrop(Arc<std::sync::atomic::AtomicBool>);
            impl Drop for MarkAbortedOnDrop {
                fn drop(&mut self) {
                    self.0.store(true, std::sync::atomic::Ordering::SeqCst);
                }
            }
            let _drop_marker = MarkAbortedOnDrop(aborted_check);
            tokio::time::sleep(Duration::from_secs(60)).await;
        });
        let mut g = self.inner.lock().unwrap();
        g.connect_aborts.insert(slot_id, jh.abort_handle());
        let s = g.snapshot.slot_mut(slot_id);
        s.connection_state = SlotConnectionState::Connecting;
        s.selected_session_id = session_id.to_string();
        s.session_generation = generation;
        s.messages = vec![LiveMessage {
            id: 1,
            message_uid: "seed-msg-1".into(),
            native_turn_id: String::new(),
            native_item_id: String::new(),
            slot_id: slot_id.id_str().to_string(),
            sender_kind: "agent".into(),
            author: slot_id.display_name().to_string(),
            model_badge: "Gemini 4".into(),
            meta: "12:00".into(),
            body: seed_msg_body.to_string(),
            provenance: "native".into(),
            status: "completed".into(),
            status_text: String::new(),
            streaming: false,
            seq_order: 1,
            created_at_ms: 1_700_000_000_000,
        }];
        aborted_flag
    }

    #[cfg(test)]
    pub fn register_dummy_active_turn_cancel_for_test(
        &self,
        slot_id: SlotId,
    ) -> tokio::sync::oneshot::Receiver<()> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let mut g = self.inner.lock().unwrap();
        g.cancels.insert(slot_id, tx);
        g.snapshot.slot_mut(slot_id).operation_state = SlotOperationState::Sending;
        rx
    }
}

impl OrchestrationRuntimeCtx {
    fn step_next_orchestration(&self, workspace: &str) -> Result<String, String> {
        self.step_next_orchestration_internal(workspace, false)
    }

    fn step_next_orchestration_internal(
        &self,
        workspace: &str,
        allow_self_orch_busy: bool,
    ) -> Result<String, String> {
        let (op_id, advanced_ctrl_to_save, advanced_grant_to_save) = {
            let mut g = self.inner.lock().unwrap();
            let busy_conflict = if allow_self_orch_busy {
                g.snapshot.codex_mediating_permission || g.snapshot.retry_backoff_in_flight
            } else {
                g.snapshot.codex_mediating_permission
                    || !g.snapshot.orch_busy_action.is_empty()
                    || g.snapshot.retry_backoff_in_flight
            };
            if busy_conflict {
                let vi = g.snapshot.app_settings.language.trim() != "en";
                return Err(if vi {
                    "Không thể phát lệnh bước mới khi Codex (DA2) hoặc tác vụ nền đang chạy.".into()
                } else {
                    "Cannot dispatch while Codex (DA2) arbitration or a background action is in progress.".into()
                });
            }
            if g.orchestration.control.manual_pause_active
                || g.orchestration.control.control_state.blocks_new_dispatch()
            {
                return Err(format!(
                    "Cannot dispatch while orchestration is '{}' (manual pause requires explicit Resume).",
                    g.orchestration.control.control_state.label()
                ));
            }
            let mut ctrl_to_save: Option<crate::orchestration::OrchestrationControlRecord> = None;
            let mut grant_to_save: Option<ApprovalRecord> = None;
            // Multi-task chain auto-advance & independent DAG sibling bypass BEFORE V3.1 gate check
            // so a blocked `active_task_id` does not hide an eligible independent sibling branch!
            if matches!(
                g.orchestration.control.execution_mode,
                ExecutionMode::SelectedTaskExecution | ExecutionMode::ManualTaskExecution
            ) {
                let cur_tid_opt = {
                    let tid = g.orchestration.control.active_task_id.clone();
                    if tid.is_empty() { None } else { Some(tid) }
                };
                if let Some(ref cur_tid) = cur_tid_opt {
                    let cur_finished = g
                        .orchestration
                        .task(cur_tid)
                        .is_some_and(|t| matches!(t.state, TaskState::Accepted | TaskState::Completed));
                    let cur_blocked = g
                        .orchestration
                        .task(cur_tid)
                        .is_some_and(|t| matches!(t.state, TaskState::Blocked | TaskState::Failed));
                    let cur_has_unknown = g.orchestration.operations.iter().any(|o| {
                        o.task_id == *cur_tid
                            && (o.state == OperationState::Unknown
                                || (o.state == OperationState::Interrupting && !o.stop_confirmed))
                    });
                    if cur_blocked && !cur_has_unknown {
                        if let Some(ind_tid) = g
                            .orchestration
                            .select_independent_group_task_when_blocked(cur_tid)
                        {
                            g.orchestration.control.active_task_id = ind_tid.clone();
                            g.orchestration.control.updated_at = Utc::now().to_rfc3339();
                            ctrl_to_save = Some(g.orchestration.control.clone());
                            grant_to_save =
                                RuntimeManager::ensure_task_write_grant_locked(&mut g, &ind_tid);
                        }
                    } else if cur_finished {
                        if let Some(cur_task) = g.orchestration.task(cur_tid) {
                            let proj_id = cur_task.project_id.clone();
                            let proj_refs: Vec<&OrchestratedTask> = g
                                .orchestration
                                .tasks
                                .iter()
                                .filter(|t| {
                                    t.project_id == proj_id
                                        && !t.blocker_reason.starts_with("[SUPERSEDED_REPLAN]")
                                })
                                .collect();
                            let group = proj_refs
                                .iter()
                                .copied()
                                .find(|t| t.task_id == *cur_tid)
                                .map(|anc| {
                                    crate::mobile_sync::dto::collect_viewed_plan_tasks(
                                        &proj_refs, anc, false,
                                    )
                                })
                                .unwrap_or_default();
                            let next_group_tid = group
                                .iter()
                                .find(|dt| {
                                    dt.task_id != *cur_tid
                                        && matches!(dt.state, TaskState::Ready | TaskState::InProgress)
                                        && dt.depends_on.iter().all(|dep_id| {
                                            g.orchestration.task(dep_id).is_none_or(|dep| {
                                                matches!(
                                                    dep.state,
                                                    TaskState::Accepted | TaskState::Completed
                                                )
                                            })
                                        })
                                        && g.orchestration.operations.iter().any(|o| {
                                            o.task_id == dt.task_id && o.state.is_queue_dispatchable()
                                        })
                                })
                                .map(|dt| dt.task_id.clone());
                            if let Some(next_tid) = next_group_tid {
                                g.orchestration.control.active_task_id = next_tid.clone();
                                g.orchestration.control.updated_at = Utc::now().to_rfc3339();
                                ctrl_to_save = Some(g.orchestration.control.clone());
                                // Ensure task-scoped write approval exists BEFORE HG-07 eligibility check.
                                grant_to_save =
                                    RuntimeManager::ensure_task_write_grant_locked(&mut g, &next_tid);
                            }
                        }
                    }
                }
            }
            // V3.1 P0-01/P0-06: Enforce centralized fail-closed `authorize_transition` gate on resolved active task before dispatch
            let active_tid_check = g.orchestration.control.active_task_id.clone();
            if !active_tid_check.is_empty() {
                let is_auto = g
                    .orchestration
                    .control
                    .execution_mode
                    .auto_continues_after_operation();
                let has_blocking_pending = g
                    .snapshot
                    .v31
                    .pending_requests
                    .iter()
                    .any(|p| p.workflow_id == active_tid_check && p.blocking);
                let has_open_defects = g
                    .snapshot
                    .v31
                    .open_defects
                    .iter()
                    .any(|d| d.workflow_id == active_tid_check);
                if has_blocking_pending || has_open_defects {
                    let host_id = std::env::var("COMPUTERNAME")
                        .or_else(|_| std::env::var("HOSTNAME"))
                        .unwrap_or_else(|_| "local-pc".to_string());
                    let step_id = g
                        .snapshot
                        .v31
                        .pending_requests
                        .iter()
                        .find(|p| p.workflow_id == active_tid_check && p.blocking)
                        .map(|p| p.step_id.as_str())
                        .unwrap_or("");
                    if let Err(code) = v31_ops::check_v31_transition_gate(
                        &g.snapshot,
                        &active_tid_check,
                        "",
                        step_id,
                        "dispatch_step",
                        "Runtime",
                        "dispatch",
                        &[],
                        None,
                        workspace,
                        &host_id,
                        "",
                    ) {
                        let err_ctrl = ctrl_to_save;
                        let err_grant = grant_to_save;
                        drop(g);
                        if let Some(ref c) = err_ctrl {
                            let _ = self.store.save_orchestration_control(c);
                        }
                        if let Some(ref ap) = err_grant {
                            let _ = self.store.upsert_governance_approval(ap);
                        }
                        return Err(format!(
                            "V31_GATE_BLOCKED ({}): Cần xử lý yêu cầu đang chờ hoặc lỗi mở trước khi tiếp tục.",
                            code
                        ));
                    }
                }
                if is_auto {
                    let step_status_str = g
                        .orchestration
                        .operations
                        .iter()
                        .filter(|o| o.task_id == active_tid_check)
                        .last()
                        .map(|o| match o.state {
                            OperationState::Running => "running",
                            OperationState::Completed => "completed",
                            OperationState::Failed => "failed",
                            OperationState::Cancelled => "cancelled",
                            _ => "queued",
                        })
                        .unwrap_or("queued");
                    let recovery_ok = !g
                        .snapshot
                        .v31
                        .recovery_sessions
                        .iter()
                        .any(|r| r.workflow_id == active_tid_check && r.status == "interrupted");
                    let outcome = v31_ops::v31_evaluate_auto_mode_locked(
                        &mut g,
                        &active_tid_check,
                        None,
                        true,
                        recovery_ok,
                        step_status_str,
                    );
                    if outcome.action == "stopped_cancelled" || outcome.action == "halted_gate" {
                        let err_ctrl = ctrl_to_save;
                        let err_grant = grant_to_save;
                        drop(g);
                        if let Some(ref c) = err_ctrl {
                            let _ = self.store.save_orchestration_control(c);
                        }
                        if let Some(ref ap) = err_grant {
                            let _ = self.store.upsert_governance_approval(ap);
                        }
                        return Err(format!(
                            "AUTO_MODE_STOPPED ({}): {}",
                            outcome.action,
                            outcome.reason.label_vi()
                        ));
                    }
                }
            }
            let scope_task = match g.orchestration.control.execution_mode {
                ExecutionMode::BoundedAutonomousExecution => None,
                _ => {
                    let tid = g.orchestration.control.active_task_id.clone();
                    if tid.is_empty() {
                        None
                    } else {
                        Some(tid)
                    }
                }
            };
            let slot_states = g.slot_gate_states();
            match g.orchestration.select_next_eligible_operation(
                &g.governance,
                &slot_states,
                &g.snapshot.budgets,
                scope_task.as_deref(),
                true,
            ) {
                Ok(id) => (id, ctrl_to_save, grant_to_save),
                Err(eval) => {
                    let active_accepted = scope_task
                        .as_deref()
                        .and_then(|tid| g.orchestration.task(tid))
                        .map(|t| t.state == TaskState::Accepted && !t.user_accepted)
                        .unwrap_or(false);
                    let reason = if active_accepted {
                        "Awaiting Product Authority User Acceptance (Technical Acceptance complete; explicit User Accept required to reach Completed).".into()
                    } else {
                        eval.first_blocker
                            .clone()
                            .unwrap_or_else(|| "No eligible queued operation found.".into())
                    };
                    g.orchestration.last_handover_eval = Some(eval);
                    g.orchestration.control.last_feedback = reason.clone();
                    g.sync_orchestration_snapshot();
                    let err_ctrl = ctrl_to_save;
                    let err_grant = grant_to_save;
                    drop(g);
                    if let Some(ref c) = err_ctrl {
                        let _ = self.store.save_orchestration_control(c);
                    }
                    if let Some(ref ap) = err_grant {
                        let _ = self.store.upsert_governance_approval(ap);
                    }
                    return Err(reason);
                }
            }
        };
        if let Some(ref c) = advanced_ctrl_to_save {
            let _ = self.store.save_orchestration_control(c);
        }
        if let Some(ref ap) = advanced_grant_to_save {
            let _ = self.store.upsert_governance_approval(ap);
        }

        let handle = self.dispatch_orchestrated_operation_atomic(&op_id, true, false)?;
        let msg = format!(
            "Dispatched {} ({}) to {} [attempt #{}]",
            handle.operation_id,
            handle.kind.short_label(),
            handle.slot_id.display_name(),
            handle.attempt_index
        );
        self.spawn_live_orchestrated_turn(handle, workspace.to_string());
        Ok(msg)
    }

    /// Executes an already-committed orchestrated operation on its target connected slot,
    /// persisting `Running` + `native_turn_id` on `TurnStarted`, delegating ALL post-turn
    /// finalization to `finalize_orchestrated_operation`, and deterministically auto-progressing
    /// under `APM03` (`SelectedTaskExecution`) and `APM04` (`BoundedAutonomousExecution`) (`DEF-P5-01`).
    fn spawn_live_orchestrated_turn(&self, handle: DispatchedOperationHandle, workspace: String) {
        let slot_id = handle.slot_id;
        let op_id = handle.operation_id.clone();
        let attempt_id = handle.attempt_id.clone();
        let bres_id = handle.budget_reservation_id.clone();
        let prompt_clean = handle.prompt_text.clone();

        // Stage 4B (`AUD-08`): Pre-seed sequence number outside `inner.lock()` if not cached yet.
        let pre_orch_seq_seed = {
            let need_lookup = {
                let g = self.inner.lock().unwrap();
                let s = g.snapshot.slot(slot_id);
                let key = (s.provider.as_str().to_string(), s.active_session_id.clone());
                if s.active_session_id.is_empty() || g.next_seq_by_session.contains_key(&key) {
                    None
                } else {
                    Some(key)
                }
            };
            need_lookup.and_then(|(prov, sid)| self.store.next_conversation_seq(&prov, &sid).ok())
        };

        let (
            assistant_id,
            assistant_created_ms,
            assistant_uid,
            assistant_seq,
            dispatched_session_id,
            dispatched_generation,
            cancel_rx,
            provider,
            user_record,
        ) = {
            let mut g = self.inner.lock().unwrap();
            let (provider, session_id, generation, model_badge) = {
                let s = g.snapshot.slot(slot_id);
                (
                    s.provider,
                    s.active_session_id.clone(),
                    s.session_generation,
                    slot_model_badge(s),
                )
            };
            let (cancel_tx, cancel_rx) = oneshot::channel();
            g.cancels.insert(slot_id, cancel_tx);

            let base_seq =
                g.alloc_session_seq(slot_id, provider.as_str(), &session_id, 2, pre_orch_seq_seed);
            let user_seq = base_seq;
            let asst_seq = base_seq + 10;
            let user_uid = format!("orch-u:{}:{}:{}", op_id, attempt_id, user_seq);
            let asst_uid = format!("orch-a:{}:{}:{}", op_id, attempt_id, asst_seq);
            let user_meta = format!(
                "Orchestrated {} ({}) · {}",
                op_id,
                handle.kind.short_label(),
                short_id(&session_id)
            );
            let (_, user_ms) = g.push_message(
                slot_id,
                user_uid.clone(),
                "bridge",
                "Bridge Orchestrator",
                String::new(),
                user_meta.clone(),
                &prompt_clean,
                "bridge_local",
                "completed",
                false,
                user_seq,
            );
            let (asst_id, asst_ms) = g.push_message(
                slot_id,
                asst_uid.clone(),
                "agent",
                slot_id.display_name(),
                model_badge,
                format!("{} · Running...", op_id),
                "",
                "bridge_local",
                "streaming",
                true,
                asst_seq,
            );
            if let Some(m) = g
                .snapshot
                .slot_mut(slot_id)
                .messages
                .iter_mut()
                .find(|m| m.id == asst_id)
            {
                m.status_text = format!(
                    "Dispatching {} ({}) to {}...",
                    op_id,
                    handle.kind.short_label(),
                    slot_id.display_name()
                );
            }
            let user_rec = PersistedMessageRecord {
                provider: provider.as_str().to_string(),
                native_session_id: session_id.clone(),
                slot_id: slot_id.id_str().to_string(),
                message_uid: user_uid,
                native_turn_id: String::new(),
                native_item_id: String::new(),
                operation_id: op_id.clone(),
                role: "bridge".to_string(),
                author: "Bridge Orchestrator".to_string(),
                meta: user_meta,
                content_md: prompt_clean.clone(),
                seq_order: user_seq,
                status: "completed".to_string(),
                provenance: "bridge_local".to_string(),
                created_at: epoch_ms_to_rfc3339(user_ms),
            };
            (
                asst_id,
                asst_ms,
                asst_uid,
                asst_seq,
                session_id,
                generation,
                cancel_rx,
                provider,
                user_rec,
            )
        };
        let _ = self.store.upsert_conversation_message(&user_record);
        self.emit();

        let ctx = self.clone();
        let handle_slot = Arc::clone(self.handles.get(&slot_id).expect("fixed 5 slots"));

        self.tokio_handle.spawn(async move {
            let (ev_tx, mut ev_rx) = mpsc::channel::<TurnEvent>(64);
            let ctx_ev = ctx.clone();
            let ev_op = op_id.clone();
            let ev_att = attempt_id.clone();
            let event_pump = tokio::spawn(async move {
                while let Some(ev) = ev_rx.recv().await {
                    match ev {
                        TurnEvent::TurnStarted { turn_id } => {
                            {
                                let mut g = ctx_ev.inner.lock().unwrap();
                                if let Some(m) = g
                                    .snapshot
                                    .slot_mut(slot_id)
                                    .messages
                                    .iter_mut()
                                    .find(|m| m.id == assistant_id)
                                {
                                    m.native_turn_id = turn_id.clone();
                                    m.meta = format!("{} · Streaming...", ev_op);
                                    m.status_text = format!(
                                        "{} is executing {}...",
                                        slot_id.display_name(),
                                        ev_op
                                    );
                                }
                            }
                            // Persist Running + native_turn_id durably via canonical helper (outside mutex!)
                            let _ = ctx_ev.mark_operation_running(&ev_op, &ev_att, &turn_id);
                        }
                        TurnEvent::TextDelta { text } => {
                            let snap = {
                                let mut g = ctx_ev.inner.lock().unwrap();
                                if let Some(m) = g
                                    .snapshot
                                    .slot_mut(slot_id)
                                    .messages
                                    .iter_mut()
                                    .find(|m| m.id == assistant_id)
                                {
                                    m.body.push_str(&text);
                                }
                                g.snapshot.clone()
                            };
                            (ctx_ev.on_update)(snap);
                        }
                        TurnEvent::QuotaUpdated { snapshot } => {
                            let snap = {
                                let mut g = ctx_ev.inner.lock().unwrap();
                                g.snapshot.codex_env.quota_snapshot = Some(snapshot);
                                g.snapshot.clone()
                            };
                            (ctx_ev.on_update)(snap);
                        }
                        TurnEvent::ToolActivity { summary } => {
                            let snap = {
                                let mut g = ctx_ev.inner.lock().unwrap();
                                if let Some(m) = g
                                    .snapshot
                                    .slot_mut(slot_id)
                                    .messages
                                    .iter_mut()
                                    .find(|m| m.id == assistant_id)
                                {
                                    m.status_text = summary.clone();
                                    if m.body.is_empty() {
                                        m.meta = summary.clone();
                                    }
                                }
                                g.push_event("TOOL", slot_id.display_name(), summary, "Observed");
                                g.snapshot.clone()
                            };
                            (ctx_ev.on_update)(snap);
                        }
                        TurnEvent::ModelReroutedWarning { detail } => {
                            let snap = {
                                let mut g = ctx_ev.inner.lock().unwrap();
                                g.snapshot.slot_mut(slot_id).config_warning = Some(detail);
                                g.snapshot.clone()
                            };
                            (ctx_ev.on_update)(snap);
                        }
                        TurnEvent::ApprovalDeclinedSafely { method, detail } => {
                            let snap = {
                                let mut g = ctx_ev.inner.lock().unwrap();
                                g.record_blocked_tool_request(
                                    &ev_op,
                                    BlockedToolRequestRecord {
                                        request_id: String::new(),
                                        tool_label: method.clone(),
                                        action_class: "declined_tool_request".into(),
                                        command_line: String::new(),
                                        cwd: String::new(),
                                        extracted_paths: vec![],
                                        reason: detail.clone(),
                                        hard_da4: detail.contains("[DA4"),
                                    },
                                );
                                g.push_event(
                                    "SAFE-DECLINE",
                                    "Governance",
                                    format!("{}: {}", method, detail),
                                    "Declined",
                                );
                                g.snapshot.clone()
                            };
                            (ctx_ev.on_update)(snap);
                        }
                    }
                }
            });

            let (
                op_task_id,
                op_cx,
                op_target_model,
                op_target_effort,
                cached_quota,
                orch_permission_policy,
                orch_dyn_grants,
            ) = {
                let mut g = ctx.inner.lock().unwrap();
                let lang_vi = g
                    .snapshot
                    .app_settings
                    .language
                    .trim()
                    .eq_ignore_ascii_case("vi");
                let op_opt = g.orchestration.operation(&op_id).cloned();
                let task_opt = op_opt
                    .as_ref()
                    .and_then(|o| g.orchestration.task(&o.task_id).cloned());
                let tid_str = task_opt
                    .as_ref()
                    .map(|t| t.task_id.clone())
                    .unwrap_or_default();
                let dyn_grants = g.dynamic_grants_for_task(&tid_str);
                let (cx, tm, te) = op_opt
                    .as_ref()
                    .map(|o| {
                        (
                            o.complexity_level.clone(),
                            o.target_model.clone(),
                            o.target_effort.clone(),
                        )
                    })
                    .unwrap_or_else(|| ("CX2".into(), String::new(), String::new()));

                let allow_da2_esc = slot_id != SlotId::Codex && !tid_str.is_empty();

                let base_policy = match (op_opt.as_ref(), task_opt.as_ref()) {
                    (Some(o), Some(t)) if o.kind.is_write_capable() => {
                        // Verify active ExclusiveWriter hold by this slot on `t.workspace_path`!
                        let norm_ws =
                            crate::governance::normalize_workspace_path_canonical(&t.workspace_path);
                        let holds_writer = g.governance.snapshot().ownerships.iter().any(|own| {
                            own.state == OwnershipState::Active
                                && own.mode == OwnershipMode::ExclusiveWriter
                                && own.holder_slot == slot_id.id_str()
                                && crate::governance::normalize_workspace_path_canonical(
                                    &own.workspace_path,
                                ) == norm_ws
                        });
                        if holds_writer {
                            NativeTurnPermissionPolicy::authorized_scoped_write(
                                &t.workspace_path,
                                t.target_paths.clone(),
                                &format!("{} · {}", t.task_id, o.operation_id),
                                lang_vi,
                            )
                        } else {
                            NativeTurnPermissionPolicy::read_only_in_workspace(
                                &t.workspace_path,
                                &format!("{} · {} (no write lock)", t.task_id, o.operation_id),
                                lang_vi,
                            )
                        }
                    }
                    (Some(o), Some(t)) => NativeTurnPermissionPolicy::read_only_in_workspace(
                        &t.workspace_path,
                        &format!("{} · {} (read-only)", t.task_id, o.operation_id),
                        lang_vi,
                    ),
                    _ => NativeTurnPermissionPolicy::read_only_in_workspace(
                        &workspace,
                        &op_id,
                        lang_vi,
                    ),
                };
                let policy = base_policy.with_orchestrated_escalation(
                    &tid_str,
                    &op_id,
                    allow_da2_esc,
                    Arc::clone(&dyn_grants),
                );

                (
                    tid_str,
                    cx,
                    tm,
                    te,
                    g.snapshot.codex_env.quota_snapshot.clone(),
                    policy,
                    dyn_grants,
                )
            };

            let (esc_tx, mut esc_rx) = mpsc::channel::<LivePermissionEscalationMsg>(16);
            let ctx_esc = ctx.clone();
            let esc_task_id = op_task_id.clone();
            let esc_op_id = op_id.clone();
            let esc_dyn = Arc::clone(&orch_dyn_grants);
            let escalation_pump = tokio::spawn(async move {
                while let Some(msg) = esc_rx.recv().await {
                    let res = ctx_esc
                        .mediate_live_permission_with_codex(
                            slot_id,
                            &esc_task_id,
                            &esc_op_id,
                            &msg.candidate,
                            &esc_dyn,
                        )
                        .await;
                    let _ = msg.reply_tx.send(res);
                }
            });

            #[cfg(test)]
            let test_fn = ctx.test_live_turn_fn.lock().unwrap().clone();

            let outcome = {
                #[cfg(test)]
                let maybe_test_outcome = test_fn.map(|f| {
                    let _ = &cancel_rx;
                    f(slot_id, &op_id, &prompt_clean, ev_tx.clone())
                });
                #[cfg(not(test))]
                let maybe_test_outcome: Option<TurnOutcome> = None;

                if let Some(o) = maybe_test_outcome {
                    drop(esc_tx);
                    drop(ev_tx);
                    o
                } else {
                    let (orch_codex_imgs, orch_agy_imgs, orch_codex_model, orch_codex_effort) = {
                        let g = ctx.inner.lock().unwrap();
                        let imgs = v4_router::resolve_task_image_attachments_locked(&g, &op_task_id);
                        let c_paths: Vec<String> = imgs
                            .iter()
                            .take(crate::runtime::chat_images::MAX_CHAT_IMAGES_PER_MESSAGE)
                            .map(crate::runtime::chat_images::resolve_preferred_host_image_path)
                            .collect();
                        let a_pairs: Vec<(String, String)> = imgs
                            .iter()
                            .take(crate::runtime::chat_images::MAX_CHAT_IMAGES_PER_MESSAGE)
                            .map(|i| {
                                (
                                    i.mime_type.clone(),
                                    crate::runtime::chat_images::resolve_preferred_host_image_path(i),
                                )
                            })
                            .collect();
                        let s = g.snapshot.slot(SlotId::Codex);
                        let rm = Some(crate::orchestration::v4_department::SOL_MODEL_ID.to_string());
                        let re = if !op_target_effort.trim().is_empty() {
                            Some(op_target_effort.trim().to_string())
                        } else if !s.requested_effort.trim().is_empty() {
                            Some(s.requested_effort.trim().to_string())
                        } else {
                            Some(crate::orchestration::v4_department::SOL_DEFAULT_EFFORT.to_string())
                        };
                        (c_paths, a_pairs, rm, re)
                    };
                    let mut guard = handle_slot.lock().await;
                    match guard.as_mut() {
                        Some(SlotHandle::Codex(conn)) => {
                            drop(esc_tx);
                            let expected_sol = crate::orchestration::v4_department::SOL_MODEL_ID;
                            let obs_model = conn.model_observed().unwrap_or("").trim().to_string();
                            if !obs_model.eq_ignore_ascii_case(expected_sol) {
                                drop(ev_tx);
                                TurnOutcome {
                                    turn_id: String::new(),
                                    end_kind: TurnEndKind::Failed,
                                    final_text: String::new(),
                                    model_observed: if obs_model.is_empty() { None } else { Some(obs_model.clone()) },
                                    effort_observed: conn.effort_observed().map(ToString::to_string),
                                    quota_snapshot: cached_quota.clone(),
                                    error_detail: Some(format!(
                                        "Coordinator session mismatch: observed '{}' (expected '{}', zero fallback).",
                                        obs_model, expected_sol
                                    )),
                                    uncertain_dispatch: false,
                                    process_exited: false,
                                    reused_connection: false,
                                }
                            } else {
                                // V4.0 §2 P0 & §15.1: Enforce `gpt-6.2-sol` (low default) & forward task images!
                                conn.send_message_with_images(
                                    &prompt_clean,
                                    &orch_codex_imgs,
                                    orch_codex_model.as_deref(),
                                    orch_codex_effort.as_deref(),
                                    cached_quota.as_ref(),
                                    ev_tx,
                                    cancel_rx,
                                )
                                .await
                            }
                        }
                        Some(SlotHandle::Agy(conn)) => {
                            // AAH-C04 + Stage 3.4 §2.1: Resolve strict fixed Gemini 4 model (`Hydrogen/Neon/Carbon`)
                            // or `Flexible` non-orchestrator Gemini 4 model, plus Minimum Sufficient Effort!
                            let mut resolved_model = resolve_agy_model_capability(
                                slot_id,
                                &op_target_model,
                                &op_cx,
                                conn.available_models(),
                            );
                            if resolved_model.is_none()
                                && conn
                                    .model_observed()
                                    .is_some_and(is_prohibited_agy_orchestrator_model)
                            {
                                resolved_model = Some(
                                    slot_id
                                        .expected_fixed_model()
                                        .unwrap_or("gemini-4-neon")
                                        .to_string(),
                                );
                            }
                            if let Some(ref mid) = resolved_model {
                                if !conn
                                    .model_observed()
                                    .is_some_and(|obs| obs.eq_ignore_ascii_case(mid))
                                {
                                    let _ = conn.apply_model(mid).await;
                                }
                            }
                            let resolved_eff = resolve_agy_effort_capability(
                                &op_target_effort,
                                conn.available_efforts(),
                            );
                            let eff_for_send = match resolved_eff.as_deref() {
                                Some(eff) if conn.effort_observed() != Some(eff) => {
                                    if conn.apply_effort(eff).await.is_ok() {
                                        None
                                    } else {
                                        Some(eff.to_string())
                                    }
                                }
                                _ => None,
                            };
                            let obs_m = conn.model_observed().map(ToString::to_string);
                            let obs_e = conn.effort_observed().map(ToString::to_string);
                            let avail_e = conn.available_efforts().to_vec();
                            let cfg_warn = conn.config_warning().map(ToString::to_string);
                            {
                                let mut g = ctx.inner.lock().unwrap();
                                let s = g.snapshot.slot_mut(slot_id);
                                if obs_m.is_some() {
                                    s.observed_model = obs_m;
                                }
                                if obs_e.is_some() {
                                    s.observed_effort = obs_e;
                                }
                                if !avail_e.is_empty() {
                                    s.available_efforts = avail_e;
                                }
                                s.config_warning = cfg_warn;
                            }
                            conn.send_message_with_images(
                                &prompt_clean,
                                &orch_agy_imgs,
                                eff_for_send.as_deref(),
                                &orch_permission_policy,
                                Some(esc_tx),
                                ev_tx,
                                cancel_rx,
                            )
                            .await
                        }
                        None => {
                            drop(esc_tx);
                            drop(ev_tx);
                            TurnOutcome {
                                turn_id: String::new(),
                                end_kind: TurnEndKind::TransportError { retryable: true },
                                final_text: String::new(),
                                model_observed: None,
                                effort_observed: None,
                                quota_snapshot: None,
                                error_detail: Some(format!(
                                    "{} handle disconnected.",
                                    slot_id.display_name()
                                )),
                                uncertain_dispatch: false,
                                process_exited: true,
                                reused_connection: false,
                            }
                        }
                    }
                }
            };

            let _ = escalation_pump.await;
            let _ = event_pump.await;

            let confirmed_stop = !outcome.uncertain_dispatch;
            let quota_reset = outcome
                .quota_snapshot
                .as_ref()
                .and_then(|q| q.reset_summary());

            let final_body = {
                let mut g = ctx.inner.lock().unwrap();
                g.cancels.remove(&slot_id);
                let mut body = outcome.final_text.clone();
                if let Some(m) = g
                    .snapshot
                    .slot_mut(slot_id)
                    .messages
                    .iter_mut()
                    .find(|m| m.id == assistant_id)
                {
                    m.streaming = false;
                    m.status_text.clear();
                    m.native_turn_id = outcome.turn_id.clone();
                    if !outcome.final_text.trim().is_empty() {
                        m.body = outcome.final_text.clone();
                    }
                    body = m.body.clone();
                    m.status = match outcome.end_kind {
                        TurnEndKind::Completed => "completed",
                        TurnEndKind::Cancelled => "cancelled",
                        TurnEndKind::Interrupted => "interrupted",
                        _ => "failed",
                    }
                    .into();
                    m.meta = format!("{} · {:?}", op_id, outcome.end_kind);
                }
                let _ = dispatched_generation;
                body
            };

            let asst_rec = PersistedMessageRecord {
                provider: provider.as_str().to_string(),
                native_session_id: dispatched_session_id,
                slot_id: slot_id.id_str().to_string(),
                message_uid: assistant_uid,
                native_turn_id: outcome.turn_id.clone(),
                native_item_id: String::new(),
                operation_id: op_id.clone(),
                role: "agent".to_string(),
                author: slot_id.display_name().to_string(),
                meta: format!("{} · {:?}", op_id, outcome.end_kind),
                content_md: final_body.clone(),
                seq_order: assistant_seq,
                status: if outcome.end_kind == TurnEndKind::Completed {
                    "completed"
                } else {
                    "failed"
                }
                .into(),
                provenance: "bridge_local".to_string(),
                created_at: epoch_ms_to_rfc3339(assistant_created_ms),
            };
            if !asst_rec.content_md.trim().is_empty() {
                let _ = ctx.store.upsert_conversation_message(&asst_rec);
            }

            let max_ev_bytes = ctx
                .inner
                .lock()
                .unwrap()
                .snapshot
                .app_settings
                .evidence_handover_max_bytes;
            let summary = build_structured_operation_evidence_summary_with_cap(
                &final_body,
                &op_id,
                outcome.end_kind,
                max_ev_bytes,
            );

            // DEF-P5-01: Delegate ALL post-turn orchestration finalization to the single canonical
            // `finalize_orchestrated_operation` (persists ExecutionAttempt, TaskAssignment,
            // OrchestratedTask state & 2-failure reassessment gate, FlexibleSlotContextState,
            // ownerships, budget reservations, workspace snapshot diff, and !confirmed_stop).
            let enforce_live_zero_change_gate = {
                #[cfg(test)]
                {
                    ctx.test_live_turn_fn.lock().unwrap().is_none()
                        || ctx
                            .test_enforce_live_zero_change_gate
                            .load(std::sync::atomic::Ordering::SeqCst)
                }
                #[cfg(not(test))]
                {
                    true
                }
            };
            let _auto_transition_guard = {
                let mut g = ctx.inner.lock().unwrap();
                let will_auto_chain = confirmed_stop
                    && g.orchestration
                        .control
                        .execution_mode
                        .auto_continues_after_operation()
                    && !g.orchestration.control.manual_pause_active
                    && !g.orchestration.control.control_state.blocks_new_dispatch();
                if will_auto_chain {
                    g.snapshot.auto_transition_in_flight = true;
                }
                let inner_t = Arc::clone(&ctx.inner);
                let upd_t = Arc::clone(&ctx.on_update);
                ResetOnDrop::new(move || {
                    let snap_opt = {
                        let mut g = inner_t.lock().unwrap();
                        if g.snapshot.auto_transition_in_flight {
                            g.snapshot.auto_transition_in_flight = false;
                            Some(g.snapshot.clone())
                        } else {
                            None
                        }
                    };
                    if let Some(snap) = snap_opt {
                        (upd_t)(snap);
                    }
                })
            };

            let final_state = ctx.finalize_orchestrated_operation(
                &op_id,
                &attempt_id,
                outcome.end_kind,
                summary,
                outcome.error_detail.clone(),
                quota_reset,
                confirmed_stop,
                bres_id.as_deref(),
                enforce_live_zero_change_gate,
            );

            // Detached zero-latency post-turn quota refresh for orchestrated turns (`Stage 3.2 §3.2`)
            #[cfg(not(test))]
            if matches!(
                outcome.end_kind,
                TurnEndKind::Completed | TurnEndKind::QuotaExhausted
            ) {
                let need_codex = provider == ProviderKind::Codex && outcome.quota_snapshot.is_none();
                let need_agy = provider == ProviderKind::Agy;
                if (need_codex || need_agy)
                    && ctx
                        .quota_refresh_lock
                        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                        .is_ok()
                {
                    let q_cwd = resolve_safe_cwd(&workspace);
                    let q_inner = Arc::clone(&ctx.inner);
                    let q_update = Arc::clone(&ctx.on_update);
                    let q_lock = Arc::clone(&ctx.quota_refresh_lock);
                    tokio::spawn(async move {
                        let codex_q = if need_codex {
                            probe_codex_quota_only(&q_cwd).await
                        } else {
                            None
                        };
                        let agy_q = if need_agy {
                            read_agy_usage_quota().await
                        } else {
                            None
                        };
                        q_lock.store(false, Ordering::SeqCst);
                        if codex_q.is_some() || agy_q.is_some() {
                            let snap = {
                                let mut g = q_inner.lock().unwrap();
                                if codex_q.is_some() {
                                    g.snapshot.codex_env.quota_snapshot = codex_q;
                                }
                                if agy_q.is_some() {
                                    g.snapshot.agy_env.quota_snapshot = agy_q;
                                }
                                g.snapshot.clone()
                            };
                            (q_update)(snap);
                        }
                    });
                }
            }
            #[cfg(test)]
            let _ = &ctx.quota_refresh_lock;

            // DEF-P5-01 + Stage 3.7 §2.2: Deterministic post-turn auto-progression for APM03
            // (SelectedTaskExecution, scoped strictly to active_task_id) and APM04
            // (BoundedAutonomousExecution), PLUS automatic post-turn `Codex (DA2)` arbitration
            // when a completed turn hits `OperationState::Blocked` (`Zero-Change Gate` or non-DA4
            // pre-Codex tool block), bounded strictly to `<= 1` auto-arbitration per `operation_id`!
            if let Ok(st) = final_state {
                if st == OperationState::Blocked {
                    let auto_arb_target: Option<(OrchestratedTask, RuntimeOperation)> = {
                        let mut g = ctx.inner.lock().unwrap();
                        let was_in_turn_da3_parked = g.in_turn_da3_escalated_ops.remove(&op_id);
                        let reqs = g
                            .snapshot
                            .blocked_tool_requests
                            .get(&op_id)
                            .cloned()
                            .unwrap_or_default();
                        let only_hard_da4 = !reqs.is_empty() && reqs.iter().all(|r| r.hard_da4);
                        let op_tid_for_da2 = g
                            .orchestration
                            .operation(&op_id)
                            .map(|o| o.task_id.clone())
                            .unwrap_or_default();
                        let active_cp_for_da2 = g.snapshot.v31.checkpoints.get(&op_tid_for_da2);
                        let cp_is_deterministic_non_perm = active_cp_for_da2.is_some_and(|cp| {
                            cp.halted_immediately
                                && matches!(
                                    cp.blocker_category,
                                    Some(
                                        crate::orchestration::v31_hardening::BlockerCategory::ExternalServiceIncompatible
                                            | crate::orchestration::v31_hardening::BlockerCategory::ProductPolicy
                                            | crate::orchestration::v31_hardening::BlockerCategory::Disconnected
                                            | crate::orchestration::v31_hardening::BlockerCategory::NoSubstantiveProgress
                                            | crate::orchestration::v31_hardening::BlockerCategory::Unknown
                                    )
                                )
                        });
                        let is_zero_change_only = !reqs.is_empty()
                            && reqs.iter().all(|r| r.action_class == "zero_change_gate");
                        let arb_key = if let Some(cp) = active_cp_for_da2.filter(|c| !c.condition_fingerprint.is_empty()) {
                            format!("{}:cp:{}", op_tid_for_da2, cp.condition_fingerprint)
                        } else if is_zero_change_only {
                            format!("{}:zero_change", op_id)
                        } else {
                            op_id.clone()
                        };
                        let prior_attempts = g
                            .auto_da2_postblock_attempts
                            .get(&arb_key)
                            .copied()
                            .unwrap_or(0);
                        #[cfg(not(test))]
                        let has_mock = false;
                        #[cfg(test)]
                        let has_mock = ctx.test_codex_da2_fn.lock().unwrap().is_some();
                        let coord_slot_id = g.snapshot.active_coordinator_slot();
                        let coord_slot = g.snapshot.slot(coord_slot_id);
                        let coord_ready = has_mock
                            || (coord_slot.connection_state == SlotConnectionState::Connected
                                && coord_slot.operation_state == SlotOperationState::Idle);
                        let mode_auto = g
                            .orchestration
                            .control
                            .execution_mode
                            .auto_continues_after_operation()
                            && !g.orchestration.control.manual_pause_active
                            && !g.orchestration.control.control_state.blocks_new_dispatch();
                        if confirmed_stop
                            && outcome.end_kind == TurnEndKind::Completed
                            && mode_auto
                            && !was_in_turn_da3_parked
                            && !only_hard_da4
                            && !cp_is_deterministic_non_perm
                            && prior_attempts < 1
                            && coord_ready
                        {
                            let pair = g.orchestration.operation(&op_id).cloned().and_then(|o| {
                                g.orchestration.task(&o.task_id).cloned().map(|t| (t, o))
                            });
                            if let Some((ref t, _)) = pair {
                                if !(t.reassessment_required && !t.reassessment_completed) {
                                    g.auto_da2_postblock_attempts
                                        .insert(arb_key, prior_attempts + 1);
                                }
                            }
                            pair.filter(|(t, _)| !(t.reassessment_required && !t.reassessment_completed))
                        } else {
                            None
                        }
                    };
                    if let Some((arb_task, arb_op)) = auto_arb_target {
                        let _ = ctx
                            .arbitrate_post_block_step_with_codex(&arb_task, &arb_op, &workspace, true)
                            .await;
                    } else if confirmed_stop {
                        // Even when this task parked deterministically, allow independent eligible
                        // sibling DAG branches to continue while keeping all direct & transitive dependents held!
                        let maybe_ind_ws = {
                            let g = ctx.inner.lock().unwrap();
                            let op_tid = g
                                .orchestration
                                .operation(&op_id)
                                .map(|o| o.task_id.clone())
                                .unwrap_or_default();
                            let can_auto = g
                                .orchestration
                                .control
                                .execution_mode
                                .auto_continues_after_operation()
                                && !g.orchestration.control.manual_pause_active
                                && !g.orchestration.control.control_state.blocks_new_dispatch();
                            let has_unknown = g.orchestration.operations.iter().any(|o| {
                                o.task_id == op_tid
                                    && (o.state == OperationState::Unknown
                                        || (o.state == OperationState::Interrupting
                                            && !o.stop_confirmed))
                            });
                            if can_auto && !has_unknown && !op_tid.is_empty() {
                                g.orchestration
                                    .select_independent_group_task_when_blocked(&op_tid)
                                    .map(|_| workspace.clone())
                            } else {
                                None
                            }
                        };
                        if let Some(ind_ws) = maybe_ind_ws {
                            let _ = ctx.step_next_orchestration(&ind_ws);
                        }
                    }
                    return;
                }

                // Streamlined 2-Stage Live Step Loop + Ring 1 Safe Companion Auto-Scope:
                // 1) If a live verification turn paused ONLY for safe Ring-1 companion files (`.test.*`, `.spec.*`, `.d.ts`,
                //    or same-feature-subfolder sibling files), auto-approve & expand scope immediately so the user isn't bothered!
                // 2) If Carbon `IndependentVerification` PASSED cleanly (`WaitingTechnicalAcceptance`), auto-complete any
                //    redundant trailing `TechnicalReview` op so each step completes cleanly in 2 stages (`Neon -> Carbon`)
                //    and `step_next_orchestration` immediately advances to the next step!
                if enforce_live_zero_change_gate && st == OperationState::Completed {
                    let ring1_auto_scope: Option<(String, String, Vec<String>)> = {
                        let g = ctx.inner.lock().unwrap();
                        let op_tid = g
                            .orchestration
                            .operation(&op_id)
                            .map(|o| o.task_id.clone())
                            .unwrap_or_default();
                        if !op_tid.is_empty()
                            && g.orchestration.control.execution_mode.auto_continues_after_operation()
                            && !g.orchestration.control.manual_pause_active
                        {
                            let task_opt = g.orchestration.task(&op_tid).cloned();
                            let pending_ap = g.governance.snapshot().approvals.into_iter().find(|a| {
                                a.action_kind == "modify_task_target_scope"
                                    && a.task_id == op_tid
                                    && a.status == ApprovalStatus::Pending
                            });
                            if let (Some(t), Some(ap)) = (task_opt, pending_ap) {
                                let add_paths: Vec<String> = ap
                                    .conditions
                                    .iter()
                                    .flat_map(|c| c.allowed_path_prefixes.iter().cloned())
                                    .collect();
                                if streamlined_wf::is_safe_companion_scope_addition(
                                    &t.workspace_path,
                                    &t.target_paths,
                                    &add_paths,
                                ) {
                                    Some((op_tid, ap.approval_id, add_paths))
                                } else {
                                    None
                                }
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    };
                    if let Some((auto_tid, auto_ap_id, auto_paths)) = ring1_auto_scope {
                        let (retired_for_store, new_ops_for_store, task_for_store, ap_for_store) = {
                            let mut g = ctx.inner.lock().unwrap();
                            let now_auto = Utc::now().to_rfc3339();
                            let del_id_opt = g
                                .v4
                                .active_delegation_for_task(&auto_tid, Utc::now().timestamp_millis())
                                .map(|d| (d.delegation_id.clone(), d.revision));
                            let (del_id_str, del_rev_u64) = del_id_opt
                                .as_ref()
                                .map(|(id, r)| (id.as_str(), *r))
                                .unwrap_or(("delegated-ring1", 1));
                            let ap_res = g
                                .governance
                                .decide_approval(
                                    &auto_ap_id,
                                    ApprovalActor::SolDelegatedPolicy,
                                    ApprovalStatus::Approved,
                                    None,
                                    &format!(
                                        "Sol tự cấp mở rộng tệp phụ an toàn theo ủy quyền {}: [{}]",
                                        del_id_str,
                                        auto_paths.join(", ")
                                    ),
                                )
                                .ok();
                            let exec_slot = g
                                .orchestration
                                .task(&auto_tid)
                                .map(|t| t.executor_slot)
                                .unwrap_or(SlotId::Neon);
                            v4_router::apply_sol_delegated_grant_locked(
                                &mut g,
                                &ctx.store,
                                &auto_tid,
                                exec_slot,
                                &auto_paths,
                                del_id_str,
                                del_rev_u64,
                                &now_auto,
                            );
                            let t_upd = if let Some(t) = g.orchestration.task_mut(&auto_tid) {
                                t.state = TaskState::InProgress;
                                t.blocker_reason.clear();
                                t.updated_at = now_auto.clone();
                                Some(t.clone())
                            } else {
                                None
                            };
                            let mut retired = Vec::new();
                            let has_queued_write = g.orchestration.operations.iter().any(|o| {
                                o.task_id == auto_tid
                                    && o.kind.is_write_capable()
                                    && o.state.is_queue_dispatchable()
                            });
                            let new_ops = if !has_queued_write {
                                g.orchestration
                                    .enqueue_bounded_revision_cycle(&auto_tid, &op_id)
                                    .unwrap_or_default()
                            } else {
                                Vec::new()
                            };
                            for op in &mut g.orchestration.operations {
                                if op.task_id == auto_tid && op.state == OperationState::Blocked {
                                    op.state = OperationState::Queued;
                                    op.blocker_reason.clear();
                                    op.updated_at = now_auto.clone();
                                    retired.push(op.clone());
                                }
                            }
                            g.sync_governance_snapshot();
                            g.sync_orchestration_snapshot();
                            (retired, new_ops, t_upd, ap_res)
                        };
                        if let Some(ref ap) = ap_for_store {
                            let _ = ctx.store.upsert_governance_approval(ap);
                        }
                        if let Some(ref t) = task_for_store {
                            let _ = ctx.store.upsert_orchestrated_task(t);
                        }
                        for op in &retired_for_store {
                            let _ = ctx.store.upsert_orchestration_operation(op);
                        }
                        for op in &new_ops_for_store {
                            let _ = ctx.store.upsert_orchestration_operation(op);
                        }
                        ctx.emit();
                    }

                    // Auto-complete redundant trailing `TechnicalReview` right after Carbon `IndependentVerification` PASS!
                    let auto_completed_step: Option<(
                        OrchestratedTask,
                        Vec<RuntimeOperation>,
                        Option<crate::orchestration::OrchestrationControlRecord>,
                        Option<ApprovalRecord>,
                    )> = {
                        let mut g = ctx.inner.lock().unwrap();
                        let just_finished_ver = g.orchestration.operation(&op_id).and_then(|o| {
                            if o.kind == OperationKind::IndependentVerification
                                && o.state == OperationState::Completed
                            {
                                Some(o.task_id.clone())
                            } else {
                                None
                            }
                        });
                        if let Some(v_tid) = just_finished_ver {
                            let waiting_tech = g
                                .orchestration
                                .task(&v_tid)
                                .is_some_and(|t| t.state == TaskState::WaitingTechnicalAcceptance);
                            if waiting_tech {
                                let now_tr = Utc::now().to_rfc3339();
                                let mut retired_trs = Vec::new();
                                for op in &mut g.orchestration.operations {
                                    if op.task_id == v_tid
                                        && op.kind == OperationKind::TechnicalReview
                                        && !matches!(
                                            op.state,
                                            OperationState::Completed | OperationState::Cancelled
                                        )
                                    {
                                        op.state = OperationState::Completed;
                                        op.stop_confirmed = true;
                                        op.waiting_reason = None;
                                        op.blocker_reason.clear();
                                        op.evidence_summary =
                                            "Tự động hoàn tất bước sau khi Carbon kiểm chứng độc lập ĐẠT.\nVERDICT: APPROVE"
                                                .into();
                                        op.updated_at = now_tr.clone();
                                        retired_trs.push(op.clone());
                                    }
                                }
                                let t_saved = if let Some(t) = g.orchestration.task_mut(&v_tid) {
                                    t.technical_accepted = true;
                                    t.state = TaskState::Accepted;
                                    t.blocker_reason.clear();
                                    t.updated_at = now_tr;
                                    Some(t.clone())
                                } else {
                                    None
                                };
                                let (adv_ctrl, adv_grant) = if t_saved.is_some()
                                    && !g.orchestration.control.manual_pause_active
                                    && !g.orchestration
                                        .control
                                        .execution_mode
                                        .auto_continues_after_operation()
                                {
                                    let ctrl_opt =
                                        RuntimeManager::advance_active_task_to_next_group_step_locked(
                                            &mut g, &v_tid,
                                        );
                                    let ap_opt = ctrl_opt.as_ref().and_then(|c| {
                                        RuntimeManager::ensure_task_write_grant_locked(
                                            &mut g,
                                            &c.active_task_id,
                                        )
                                    });
                                    (ctrl_opt, ap_opt)
                                } else {
                                    (None, None)
                                };
                                g.sync_orchestration_snapshot();
                                t_saved.map(|t| (t, retired_trs, adv_ctrl, adv_grant))
                            } else {
                                None
                            }
                        } else {
                            None
                        }
                    };
                    if let Some((ref t_done, ref tr_ops, ref adv_ctrl, ref adv_grant)) =
                        auto_completed_step
                    {
                        let _ = ctx.store.upsert_orchestrated_task(t_done);
                        for op in tr_ops {
                            let _ = ctx.store.upsert_orchestration_operation(op);
                        }
                        if let Some(ref c) = adv_ctrl {
                            let _ = ctx.store.save_orchestration_control(c);
                        }
                        if let Some(ref ap) = adv_grant {
                            let _ = ctx.store.upsert_governance_approval(ap);
                        }
                        streamlined_wf::invalidate_commit_probe_cache();
                        ctx.emit();
                    }
                }

                let should_auto_continue = {
                    let g = ctx.inner.lock().unwrap();
                    let op_tid = g
                        .orchestration
                        .operation(&op_id)
                        .map(|o| o.task_id.as_str())
                        .unwrap_or("");
                    let has_ind_branch = st == OperationState::Blocked
                        && confirmed_stop
                        && !op_tid.is_empty()
                        && g.orchestration
                            .select_independent_group_task_when_blocked(op_tid)
                            .is_some();
                    confirmed_stop
                        && (matches!(st, OperationState::Completed | OperationState::Queued)
                            || has_ind_branch)
                        && g.orchestration
                            .control
                            .execution_mode
                            .auto_continues_after_operation()
                        && !g.orchestration.control.manual_pause_active
                        && !g.orchestration.control.control_state.blocks_new_dispatch()
                        && (has_ind_branch
                            || !OrchestrationEngine::has_pending_scope_expansion_approval(
                                &g.governance,
                                op_tid,
                            ))
                };
                if should_auto_continue {
                    if st == OperationState::Queued {
                        #[cfg(test)]
                        let backoff = std::time::Duration::from_millis(35);
                        #[cfg(not(test))]
                        let backoff = std::time::Duration::from_millis(400);
                        let (backoff_tx, backoff_rx) = oneshot::channel::<()>();
                        {
                            let mut g = ctx.inner.lock().unwrap();
                            g.snapshot.auto_transition_in_flight = false;
                            g.snapshot.retry_backoff_in_flight = true;
                            g.retry_backoff_cancel = Some(backoff_tx);
                        }
                        ctx.emit();
                        let _backoff_guard = ResetOnDrop::new({
                            let inner_b = Arc::clone(&ctx.inner);
                            let upd_b = Arc::clone(&ctx.on_update);
                            move || {
                                let snap = {
                                    let mut g = inner_b.lock().unwrap();
                                    g.snapshot.retry_backoff_in_flight = false;
                                    g.retry_backoff_cancel = None;
                                    g.snapshot.clone()
                                };
                                (upd_b)(snap);
                            }
                        });
                        let cancelled_during_backoff = tokio::select! {
                            _ = tokio::time::sleep(backoff) => false,
                            _ = backoff_rx => true,
                        };
                        drop(_backoff_guard);
                        if cancelled_during_backoff {
                            return;
                        }
                        let still_allowed = {
                            let g = ctx.inner.lock().unwrap();
                            g.orchestration
                                .control
                                .execution_mode
                                .auto_continues_after_operation()
                                && !g.orchestration.control.manual_pause_active
                                && !g.orchestration.control.control_state.blocks_new_dispatch()
                        };
                        if !still_allowed {
                            return;
                        }
                    }
                    if let Err(halt_reason) = ctx.step_next_orchestration(&workspace) {
                        let ctrl_opt = {
                            let mut g = ctx.inner.lock().unwrap();
                            g.snapshot.auto_transition_in_flight = false;
                            if !g.orchestration.control.manual_pause_active
                                && !g.orchestration.control.control_state.blocks_new_dispatch()
                            {
                                g.orchestration.control.control_state =
                                    OrchestrationControlState::Idle;
                                g.orchestration.control.last_feedback = halt_reason;
                                g.orchestration.control.updated_at = Utc::now().to_rfc3339();
                                g.sync_orchestration_snapshot();
                                Some(g.orchestration.control.clone())
                            } else {
                                None
                            }
                        };
                        if let Some(ctrl) = ctrl_opt {
                            let _ = ctx.store.save_orchestration_control(&ctrl);
                            ctx.emit();
                        }
                    }
                }
            }
        });
    }

    fn post_codex_da2_audit_card(&self, task_id: &str, title: &str, body_md: &str) {
        let pre_codex_seq_seed = {
            let need_lookup = {
                let g = self.inner.lock().unwrap();
                let s = g.snapshot.slot(SlotId::Codex);
                let sid = if !s.active_session_id.is_empty() {
                    s.active_session_id.clone()
                } else {
                    s.selected_session_id.clone()
                };
                let key = ("codex".to_string(), sid.clone());
                if sid.trim().is_empty() || g.next_seq_by_session.contains_key(&key) {
                    None
                } else {
                    Some(key)
                }
            };
            need_lookup.and_then(|(prov, sid)| self.store.next_conversation_seq(&prov, &sid).ok())
        };
        let maybe_rec = {
            let mut g = self.inner.lock().unwrap();
            let (sid, badge) = {
                let s = g.snapshot.slot(SlotId::Codex);
                let sid = if !s.active_session_id.is_empty() {
                    s.active_session_id.clone()
                } else {
                    s.selected_session_id.clone()
                };
                (sid, slot_model_badge(s))
            };
            if sid.trim().is_empty() {
                None
            } else {
                let seq =
                    g.alloc_session_seq(SlotId::Codex, "codex", &sid, 1, pre_codex_seq_seed);
                let uid = format!("da2-audit:{}:{}", task_id, Uuid::new_v4().simple());
                let meta = format!("DA2 Permission Audit · {} · {}", task_id, title);
                let (_, ms) = g.push_message(
                    SlotId::Codex,
                    uid.clone(),
                    "agent",
                    "Codex",
                    badge,
                    meta.clone(),
                    body_md,
                    "bridge_local",
                    "completed",
                    false,
                    seq,
                );
                Some(PersistedMessageRecord {
                    provider: "codex".to_string(),
                    native_session_id: sid,
                    slot_id: "codex".to_string(),
                    message_uid: uid,
                    native_turn_id: String::new(),
                    native_item_id: String::new(),
                    operation_id: String::new(),
                    role: "agent".to_string(),
                    author: "Codex".to_string(),
                    meta,
                    content_md: body_md.to_string(),
                    seq_order: seq,
                    status: "completed".to_string(),
                    provenance: "bridge_local".to_string(),
                    created_at: epoch_ms_to_rfc3339(ms),
                })
            }
        };
        if let Some(rec) = maybe_rec {
            let _ = self.store.upsert_conversation_message(&rec);
        }
    }

    pub(super) async fn query_codex_da2_readonly(&self, prompt: &str) -> Result<String, String> {
        #[cfg(test)]
        let maybe_mock = self.test_codex_da2_fn.lock().unwrap().clone();
        #[cfg(not(test))]
        let has_mock = false;
        #[cfg(test)]
        let has_mock = maybe_mock.is_some();

        #[allow(unused_mut)]
        let (coord_slot, workspace_ro, lang_vi_ro, cached_quota, mut cancel_rx) = {
            let mut g = self.inner.lock().unwrap();
            let coord_slot = g.snapshot.active_coordinator_slot();
            let coord_name = coord_slot.display_name();
            let s = g.snapshot.slot(coord_slot);
            if s.operation_state == SlotOperationState::Cancelling {
                return Err(format!("DA2_CANCELLED_BY_USER: {} (DA2) arbitration cancelled.", coord_name));
            }
            let prelatched_by_caller = g.codex_da2_active
                && s.current_assignment.contains("(DA2)")
                && s.operation_state == SlotOperationState::Sending;
            if prelatched_by_caller && !g.snapshot.codex_mediating_permission {
                return Err(format!("DA2_CANCELLED_BY_USER: {} (DA2) arbitration cancelled.", coord_name));
            }
            if !has_mock {
                if s.connection_state != SlotConnectionState::Connected {
                    return Err(format!("{} is not Connected & Idle.", coord_name));
                }
                if s.operation_state != SlotOperationState::Idle && !prelatched_by_caller {
                    return Err(format!("{} is not Connected & Idle.", coord_name));
                }
                if coord_slot == SlotId::Codex && g.snapshot.codex_quota_exhausted() {
                    return Err("Slot 1 · Codex quota is exhausted.".into());
                }
            } else if s.operation_state != SlotOperationState::Idle && !prelatched_by_caller {
                return Err(format!("{} is currently busy.", coord_name));
            }

            let ws_ro = g
                .snapshot
                .registered_projects
                .iter()
                .find(|p| p.is_selected)
                .map(|p| p.workspace_path.clone())
                .filter(|w| !w.trim().is_empty())
                .unwrap_or_else(|| g.snapshot.app_settings.default_workspace_path.clone());
            let vi_ro = g.snapshot.app_settings.language.trim() != "en";
            let quota = g.snapshot.codex_env.quota_snapshot.clone();
            let (cancel_tx, cancel_rx) = oneshot::channel::<()>();
            g.cancels.insert(coord_slot, cancel_tx);
            g.codex_da2_active = true;
            let c_mut = g.snapshot.slot_mut(coord_slot);
            c_mut.operation_state = SlotOperationState::Sending;
            c_mut.current_assignment = format!("{} (DA2) Permission Arbitration", coord_name);
            (coord_slot, ws_ro, vi_ro, quota, cancel_rx)
        };
        self.emit();

        let mut codex_slot_guard = Some(ResetOnDrop::new({
            let inner_g = Arc::clone(&self.inner);
            let upd_g = Arc::clone(&self.on_update);
            move || {
                let snap = {
                    let mut g = inner_g.lock().unwrap();
                    g.codex_da2_active = false;
                    g.cancels.remove(&coord_slot);
                    let c_mut = g.snapshot.slot_mut(coord_slot);
                    if matches!(
                        c_mut.operation_state,
                        SlotOperationState::Sending | SlotOperationState::Cancelling
                    ) {
                        c_mut.operation_state = SlotOperationState::Idle;
                    }
                    if c_mut.current_assignment.contains("(DA2)") {
                        c_mut.current_assignment = if coord_slot == SlotId::Codex {
                            "Idle (Chief Supervisor)".into()
                        } else {
                            "Idle".into()
                        };
                    }
                    g.snapshot.clone()
                };
                (upd_g)(snap);
            }
        }));

        #[cfg(test)]
        if let Some(mock) = maybe_mock {
            let prompt_owned = prompt.to_string();
            let mock_jh = tokio::task::spawn_blocking(move || mock(&prompt_owned));
            let res = tokio::select! {
                _ = &mut cancel_rx => Err("DA2_CANCELLED_BY_USER: Codex (DA2) arbitration cancelled.".into()),
                _ = tokio::time::sleep(Duration::from_secs(60)) => Err("Codex (DA2) arbitration timed out (60s).".into()),
                join_res = mock_jh => match join_res {
                    Ok(r) => r,
                    Err(e) => Err(format!("Codex DA2 test mock panicked: {}", e)),
                },
            };
            drop(codex_slot_guard.take());
            return res;
        }

        let Some(coord_arc) = self.handles.get(&coord_slot) else {
            return Err(format!("{} slot handle missing.", coord_slot.display_name()));
        };
        let Ok(mut guard) = coord_arc.try_lock() else {
            return Err(format!("{} handle is currently busy.", coord_slot.display_name()));
        };

        let (ev_tx, mut ev_rx) = mpsc::channel::<TurnEvent>(32);
        let drain = tokio::spawn(async move {
            while ev_rx.recv().await.is_some() {}
        });
        let inner_timeout = Arc::clone(&self.inner);
        let timeout_jh = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(60)).await;
            let tx_opt = inner_timeout.lock().unwrap().cancels.remove(&coord_slot);
            if let Some(tx) = tx_opt {
                let _ = tx.send(());
            }
        });
        let outcome = match guard.as_mut() {
            Some(SlotHandle::Codex(conn)) => {
                conn.send_message(prompt, None, None, cached_quota.as_ref(), ev_tx, cancel_rx)
                    .await
            }
            Some(SlotHandle::Agy(conn)) => {
                let ro_policy = NativeTurnPermissionPolicy::read_only_in_workspace(
                    &workspace_ro,
                    "CarbonCoordinatorDA2ReadOnly",
                    lang_vi_ro,
                );
                let eff = resolve_agy_effort_capability("high", conn.available_efforts());
                conn.send_message(
                    prompt,
                    eff.as_deref(),
                    &ro_policy,
                    None,
                    ev_tx,
                    cancel_rx,
                )
                .await
            }
            None => {
                timeout_jh.abort();
                drop(ev_tx);
                let _ = drain.await;
                return Err(format!(
                    "{} native handle is not open.",
                    coord_slot.display_name()
                ));
            }
        };
        timeout_jh.abort();
        let _ = drain.await;

        if coord_slot == SlotId::Codex {
            if let Some(q) = outcome.quota_snapshot {
                let mut g = self.inner.lock().unwrap();
                g.snapshot.codex_env.quota_snapshot = Some(q);
            }
        }

        drop(codex_slot_guard.take());

        match outcome.end_kind {
            TurnEndKind::Completed if !outcome.final_text.trim().is_empty() => {
                Ok(outcome.final_text)
            }
            TurnEndKind::Cancelled => {
                Err(format!(
                    "DA2_CANCELLED_BY_USER: {} (DA2) arbitration cancelled or timed out (60s).",
                    coord_slot.display_name()
                ))
            }
            _ => Err(outcome.error_detail.unwrap_or_else(|| {
                format!(
                    "{} DA2 returned an empty or non-completed response.",
                    coord_slot.display_name()
                )
            })),
        }
    }

    /// Tier 2 (`Codex DA2`) Live In-Turn Permission Mediation (`Stage 3.6 §2.2`, `APO-R15`, `APO-R49–54`, `SDC-R27–29`):
    /// - Keeps `ExclusiveWriter` lock intact on the suspended AGY slot and consumes **zero** `Implementation Revision` budget!
    /// - Re-verifies `check_hard_da4_prohibition` and live `BSD07` referenced file SHA-256 digests in Rust before granting.
    async fn mediate_live_permission_with_codex(
        &self,
        acting_slot: SlotId,
        task_id: &str,
        op_id: &str,
        candidate: &LivePermissionEscalationCandidate,
        dyn_grants: &Arc<Mutex<DynamicTurnGrants>>,
    ) -> LiveEscalationResolution {
        let (vi, task_opt, codex_ready) = {
            let g = self.inner.lock().unwrap();
            let vi = g.snapshot.app_settings.language.trim() != "en";
            let t = g.orchestration.task(task_id).cloned();
            let coord_slot = g.snapshot.active_coordinator_slot();
            // Self-lock safeguard: if Carbon is both coordinator and the currently running verifier,
            // do not recursively lock Carbon's own handle — park cleanly for User DA3 on Flowcard!
            let ready = if coord_slot == acting_slot {
                false
            } else {
                let c_slot = g.snapshot.slot(coord_slot);
                let quota_exhausted =
                    coord_slot == SlotId::Codex && g.snapshot.codex_quota_exhausted();
                c_slot.connection_state == SlotConnectionState::Connected
                    && c_slot.operation_state == SlotOperationState::Idle
                    && !quota_exhausted
            };
            (vi, t, ready)
        };

        let Some(task) = task_opt else {
            return LiveEscalationResolution::RejectOrEscalateUser {
                reason: if vi {
                    format!("Không tìm thấy tác vụ '{}' khi thẩm định quyền.", task_id)
                } else {
                    format!("Task '{}' not found during permission mediation.", task_id)
                },
                park_for_user: false,
            };
        };

        // 1. Deterministic Rust Pre-Check (`0` tokens): non-overridable DA4 guard!
        if let Some(da4_err) = check_hard_da4_prohibition(
            &task.workspace_path,
            &candidate.extracted_paths,
            &candidate.command_line,
            &candidate.cwd,
            vi,
        ) {
            return LiveEscalationResolution::RejectOrEscalateUser {
                reason: da4_err,
                park_for_user: false,
            };
        }

        // 1b. Single-file deletion ALWAYS requires explicit User (DA3) confirmation on the Flowcard
        //     with automatic `.bridge/trash/<task_id>/` backup — Codex (DA2) never auto-approves deletion!
        if candidate.action_class == "delete_workspace_file" {
            let file_list = candidate.extracted_paths.join(", ");
            let reason = if vi {
                format!(
                    "[Chờ Người dùng DA3] {} xin phép xóa tệp lẻ: {}. Bản gốc sẽ được sao lưu tự động vào .bridge/trash/{}/ trước khi xóa.",
                    acting_slot.display_name(),
                    file_list,
                    task.task_id
                )
            } else {
                format!(
                    "[Awaiting User DA3] {} requested deleting single file(s): {}. Original file(s) will be backed up to .bridge/trash/{}/ before deletion.",
                    acting_slot.display_name(),
                    file_list,
                    task.task_id
                )
            };
            self.record_parked_user_escalation(acting_slot, &task, op_id, candidate, &reason);
            self.emit();
            return LiveEscalationResolution::RejectOrEscalateUser {
                reason,
                park_for_user: true,
            };
        }

        // 1c. V4.0 Goal-Based Delegation Broker: if the task has an active delegation and this is a
        //     non-sensitive, workspace-contained file/build action by an executor, Sol auto-grants
        //     atomically across `task.target_paths`, `task_dynamic_grants`, `governance_approvals`,
        //     and `v4_agent_messages` — zero DA2/DA3 popup needed!
        {
            let now_ms = Utc::now().timestamp_millis();
            let role = v4_router::slot_to_department_role(acting_slot);
            let del_opt = {
                let g = self.inner.lock().unwrap();
                g.v4.active_delegation_for_task(&task.task_id, now_ms).cloned()
            };
            if let Some(del) = del_opt {
                let action_class = match candidate.action_class.as_str() {
                    "write_auxiliary_workspace_path" | "write_file" | "edit_file" | "write_out_of_scope" => {
                        crate::orchestration::v4_department::DelegatedActionClass::ExpandTechnicalScope
                    }
                    "execute_command" | "run_command" | "build" | "test" => {
                        v4_router::classify_command_for_v4_delegation(&candidate.command_line)
                    }
                    "read_file" | "read_workspace" | "read_authorized_source" => {
                        crate::orchestration::v4_department::DelegatedActionClass::ReadAuthorizedSource
                    }
                    "delete_workspace_file" => {
                        crate::orchestration::v4_department::DelegatedActionClass::DestructiveOrSecrets
                    }
                    _ => crate::orchestration::v4_department::DelegatedActionClass::ExternalNetworkOrDeploy,
                };
                let can_auto_grant_v4 = match action_class {
                    crate::orchestration::v4_department::DelegatedActionClass::ExpandTechnicalScope
                    | crate::orchestration::v4_department::DelegatedActionClass::ReadAuthorizedSource => {
                        !candidate.extracted_paths.is_empty()
                    }
                    crate::orchestration::v4_department::DelegatedActionClass::RunBuildAndTests
                    | crate::orchestration::v4_department::DelegatedActionClass::ManageProjectDependencies => {
                        !candidate.command_line.trim().is_empty()
                    }
                    _ => false,
                };
                if can_auto_grant_v4 {
                    let ireq = crate::orchestration::v4_department::InternalPermissionRequest {
                        request_id: format!("LIVE-{}-{}", op_id, now_ms),
                        actor: role,
                        session_id: String::new(),
                        attempt_id: op_id.to_string(),
                        task_id: task.task_id.clone(),
                        canonical_workspace: task.workspace_path.clone(),
                        current_grant_id: Some(del.delegation_id.clone()),
                        action_class,
                        requested_paths: candidate.extracted_paths.clone(),
                        reason: format!("Live tool request: {}", candidate.tool_label),
                        impact_summary: if candidate.extracted_paths.is_empty() {
                            candidate.command_line.clone()
                        } else {
                            candidate.extracted_paths.join(", ")
                        },
                        touches_sensitive_data: false,
                        context_revision: 1,
                        requested_ttl_ms: None,
                        untrusted_source: false,
                    };
                    let idec = v4_router::evaluate_internal_permission_shared(
                        &self.inner,
                        &self.store,
                        &self.on_update,
                        ireq,
                    );
                    if idec.decision == crate::orchestration::v4_department::PermissionDecisionKind::Allow {
                        let summary = if vi {
                            format!(
                                "[Sol V4.0 Tự cấp trong ủy quyền] Đã mở quyền cho {} ({}): {}",
                                acting_slot.display_name(),
                                candidate.tool_label,
                                if idec.granted_paths.is_empty() {
                                    candidate.command_line.clone()
                                } else {
                                    idec.granted_paths.join(", ")
                                }
                            )
                        } else {
                            format!(
                                "[Sol V4.0 Delegated] Authorized {} ({}): {}",
                                acting_slot.display_name(),
                                candidate.tool_label,
                                if idec.granted_paths.is_empty() {
                                    candidate.command_line.clone()
                                } else {
                                    idec.granted_paths.join(", ")
                                }
                            )
                        };
                        return LiveEscalationResolution::AllowOnce { summary };
                    }
                }
            }
        }

        // 2. If Codex is disconnected / busy / quota-exhausted, fall back cleanly to Tier 3 `ASK_USER`!
        if !codex_ready {
            let fallback_reason = if vi {
                format!(
                    "[Chờ Người dùng DA3] {} cần quyền '{}' ({}) nhưng Slot 1 · Codex chưa kết nối hoặc đang bận — đã tạm dừng an toàn để bạn duyệt.",
                    acting_slot.display_name(),
                    candidate.tool_label,
                    if !candidate.command_line.is_empty() {
                        candidate.command_line.clone()
                    } else {
                        candidate.extracted_paths.join(", ")
                    }
                )
            } else {
                format!(
                    "[Awaiting User DA3] {} requested '{}' ({}) while Slot 1 · Codex is disconnected/busy — parked safely for your review.",
                    acting_slot.display_name(),
                    candidate.tool_label,
                    if !candidate.command_line.is_empty() {
                        candidate.command_line.clone()
                    } else {
                        candidate.extracted_paths.join(", ")
                    }
                )
            };
            self.record_parked_user_escalation(
                acting_slot,
                &task,
                op_id,
                candidate,
                &fallback_reason,
            );
            return LiveEscalationResolution::RejectOrEscalateUser {
                reason: fallback_reason,
                park_for_user: true,
            };
        }

        // 3. Set live UI status (`Image 22`) while retaining `ExclusiveWriter` lock and `0` budget burn!
        {
            let mut g = self.inner.lock().unwrap();
            let banner_msg = if vi {
                format!(
                    "⏳ Codex (DA2) đang thẩm định quyền kỹ thuật '{}' cho {} trong phạm vi dự án (không tốn ngân sách Sửa đổi 5/5)...",
                    candidate.tool_label,
                    acting_slot.display_name()
                )
            } else {
                format!(
                    "⏳ Codex (DA2) evaluating technical permission '{}' for {} (zero 5/5 Revision budget burn)...",
                    candidate.tool_label,
                    acting_slot.display_name()
                )
            };
            g.snapshot.codex_mediating_permission = true;
            g.snapshot.codex_mediating_banner_text = banner_msg.clone();
            if let Some(op_m) = g.orchestration.operation_mut(op_id) {
                op_m.waiting_reason = Some(WaitingReason::WaitingApproval);
            }
            g.orchestration.control.last_feedback = banner_msg;
            g.sync_orchestration_snapshot();
        }
        self.emit();

        // 4. Build compact schema-bound `PAM02` Minimal Decision Packet for `Slot 1 · Codex`
        let prompt = serde_json::json!({
            "request_id": candidate.request_id,
            "task_id": task.task_id,
            "operation_id": op_id,
            "acting_slot": acting_slot.display_name(),
            "workspace_path": task.workspace_path,
            "approved_target_paths": task.target_paths,
            "task_objective": task.objective,
            "requested_action_class": candidate.action_class,
            "tool_label": candidate.tool_label,
            "command_line": candidate.command_line,
            "cwd": candidate.cwd,
            "extracted_paths": candidate.extracted_paths,
            "referenced_file_sha256": candidate.referenced_file_sha256,
            "fingerprint": candidate.fingerprint,
        });
        let full_codex_prompt = format!(
            "[Bridge V2 · Tier 2 Codex (DA2) Live Permission Arbitration — READ-ONLY]\n\
You are Codex (`DA2` Technical Supervisor). Do NOT call any file-writing or git-mutating tools.\n\
Evaluate the suspended in-turn ACP permission request packet below:\n\
```json\n{}\n```\n\n\
Strict `DA2` Authority Rules:\n\
1. Return `\"approve_scoped\"` ONLY for bounded technical read/build/test/verification commands inside `workspace_path` or directly required in-workspace technical file writes strictly serving `task_objective`.\n\
2. Return `\"reject\"` if the request is unsafe, destructive, touches secrets/.git, or is unrelated to the task.\n\
3. Return `\"ask_user\"` (`DA3` Product Authority) if the request expands scope beyond `task_objective`, installs external dependencies/packages, modifies protected/verified code outside task scope, or carries material risk.\n\
4. Choose `\"scope\": \"task\"` when the same bounded command/path may legitimately run again within this task, or `\"once\"` for single execution.\n\n\
Respond with ONLY a single fenced `json` block matching this exact schema:\n\
```json\n{{\n  \"bridge_permission_verdict_v1\": true,\n  \"request_id\": \"{}\",\n  \"task_id\": \"{}\",\n  \"decision\": \"approve_scoped\",\n  \"scope\": \"task\",\n  \"reason_vi\": \"<1-2 câu giải thích ngắn gọn bằng Tiếng Việt>\"\n}}\n```",
            serde_json::to_string_pretty(&prompt).unwrap_or_default(),
            candidate.request_id,
            task.task_id
        );

        let mut live_med_guard = Some(ResetOnDrop::new({
            let inner_g = Arc::clone(&self.inner);
            let upd_g = Arc::clone(&self.on_update);
            let op_id_owned = op_id.to_string();
            move || {
                let snap = {
                    let mut g = inner_g.lock().unwrap();
                    g.snapshot.codex_mediating_permission = false;
                    g.snapshot.codex_mediating_banner_text.clear();
                    if let Some(op_m) = g.orchestration.operation_mut(&op_id_owned) {
                        if op_m.state == OperationState::Running
                            || op_m.state == OperationState::Dispatching
                        {
                            op_m.waiting_reason = None;
                        }
                    }
                    g.sync_orchestration_snapshot();
                    g.snapshot.clone()
                };
                (upd_g)(snap);
            }
        }));

        let codex_raw_res = self.query_codex_da2_readonly(&full_codex_prompt).await;

        // Clear live mediating banner flag & temporary waiting_reason
        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot.codex_mediating_permission = false;
            g.snapshot.codex_mediating_banner_text.clear();
            if let Some(op_m) = g.orchestration.operation_mut(op_id) {
                if op_m.state == OperationState::Running || op_m.state == OperationState::Dispatching {
                    op_m.waiting_reason = None;
                }
            }
            g.sync_orchestration_snapshot();
        }
        if let Some(mut lg) = live_med_guard.take() {
            let _ = lg.0.take();
        }

        let codex_text = match codex_raw_res {
            Ok(txt) => txt,
            Err(err) => {
                let fallback_reason = if vi {
                    format!(
                        "[Chờ Người dùng DA3] Không thể hoàn tất thẩm định Codex (DA2) cho '{}': {} — đã chuyển sang chờ bạn duyệt.",
                        candidate.tool_label, err
                    )
                } else {
                    format!(
                        "[Awaiting User DA3] Codex (DA2) mediation unavailable for '{}': {} — escalated to your review.",
                        candidate.tool_label, err
                    )
                };
                self.record_parked_user_escalation(
                    acting_slot,
                    &task,
                    op_id,
                    candidate,
                    &fallback_reason,
                );
                self.emit();
                return LiveEscalationResolution::RejectOrEscalateUser {
                    reason: fallback_reason,
                    park_for_user: true,
                };
            }
        };

        // 5. Deterministic Rust Post-Validation (`SDC-R27–29`, `BSD07`)
        let Some(parsed) = extract_json_object_from_markdown(&codex_text) else {
            let reason = if vi {
                format!(
                    "[Chờ Người dùng DA3] Phản hồi Codex (DA2) cho '{}' không đúng định dạng JSON schema — cần bạn xác nhận.",
                    candidate.tool_label
                )
            } else {
                format!(
                    "[Awaiting User DA3] Codex (DA2) response for '{}' failed JSON schema parse — escalated to User.",
                    candidate.tool_label
                )
            };
            self.record_parked_user_escalation(acting_slot, &task, op_id, candidate, &reason);
            self.emit();
            return LiveEscalationResolution::RejectOrEscalateUser {
                reason,
                park_for_user: true,
            };
        };

        let v1_ok = parsed
            .get("bridge_permission_verdict_v1")
            .and_then(Value::as_bool)
            == Some(true);
        let req_match = parsed.get("request_id").and_then(Value::as_str)
            == Some(candidate.request_id.as_str());
        let task_match =
            parsed.get("task_id").and_then(Value::as_str) == Some(task.task_id.as_str());
        let decision = parsed
            .get("decision")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let scope_str = parsed
            .get("scope")
            .and_then(Value::as_str)
            .unwrap_or("once")
            .trim()
            .to_ascii_lowercase();
        let reason_vi = parsed
            .get("reason_vi")
            .or_else(|| parsed.get("reason"))
            .and_then(Value::as_str)
            .unwrap_or("Đã thẩm định theo phạm vi kỹ thuật của tác vụ.")
            .trim()
            .to_string();

        if !v1_ok || !req_match || !task_match || !matches!(scope_str.as_str(), "once" | "task") {
            let reason = if vi {
                format!(
                    "[Chờ Người dùng DA3] Phản hồi Codex (DA2) không khớp mã yêu cầu/tác vụ ('{}') — chuyển sang chờ Người dùng.",
                    candidate.request_id
                )
            } else {
                format!(
                    "[Awaiting User DA3] Codex (DA2) verdict mismatched request/task ID ('{}') — escalated to User.",
                    candidate.request_id
                )
            };
            self.record_parked_user_escalation(acting_slot, &task, op_id, candidate, &reason);
            self.emit();
            return LiveEscalationResolution::RejectOrEscalateUser {
                reason,
                park_for_user: true,
            };
        }

        // Re-verify DA4 + live BSD07 SHA-256 script pinning BEFORE honoring `"approve_scoped"`!
        if decision == "approve_scoped" {
            if let Some(da4_err) = check_hard_da4_prohibition(
                &task.workspace_path,
                &candidate.extracted_paths,
                &candidate.command_line,
                &candidate.cwd,
                vi,
            ) {
                self.emit();
                return LiveEscalationResolution::RejectOrEscalateUser {
                    reason: da4_err,
                    park_for_user: false,
                };
            }
            let live_hashes = compute_referenced_workspace_file_sha256(
                &task.workspace_path,
                &candidate.extracted_paths,
                &candidate.command_line,
            );
            let sha_tampered = candidate
                .referenced_file_sha256
                .iter()
                .any(|(k, expected)| live_hashes.get(k) != Some(expected));
            if sha_tampered {
                let tamper_msg = if vi {
                    format!(
                        "[BSD07 Fail-Closed] Tệp/script tham chiếu của '{}' đã bị thay đổi SHA-256 trên đĩa trong lúc thẩm định — đã chặn an toàn.",
                        candidate.tool_label
                    )
                } else {
                    format!(
                        "[BSD07 Fail-Closed] Referenced file/script SHA-256 changed on disk during '{}' mediation — blocked safely.",
                        candidate.tool_label
                    )
                };
                self.emit();
                return LiveEscalationResolution::RejectOrEscalateUser {
                    reason: tamper_msg,
                    park_for_user: false,
                };
            }

            // Record dynamic turn/task grant for 0-token reuse (`PDR01–08`)
            if let Ok(mut dg) = dyn_grants.lock() {
                if candidate.action_class == "write_auxiliary_workspace_path" {
                    for p in &candidate.extracted_paths {
                        if !is_protected_da4_path(p)
                            && crate::governance::paths_within_workspace(
                                &task.workspace_path,
                                std::slice::from_ref(p),
                            )
                            && !dg.extra_approved_write_paths.contains(p)
                        {
                            dg.extra_approved_write_paths.push(p.clone());
                        }
                    }
                } else if !candidate.command_line.trim().is_empty() && scope_str == "task" {
                    let norm_cmd = normalize_command_fingerprint(&candidate.command_line);
                    if !dg
                        .approved_command_patterns
                        .iter()
                        .any(|g| g.normalized_command == norm_cmd)
                    {
                        dg.approved_command_patterns.push(ApprovedCommandGrant {
                            normalized_command: norm_cmd,
                            referenced_file_sha256: live_hashes,
                            consume_once: false,
                            granted_by: "Codex DA2".into(),
                        });
                    }
                }
            }

            // Persist durable `governance_approvals` + `governance_decisions` (`ApprovalActor::CodexBoundedMediation`)
            let approval_scope = if scope_str == "task" {
                ApprovalScope::Task
            } else {
                ApprovalScope::Once
            };
            let action_target = if !candidate.command_line.is_empty() {
                candidate.command_line.clone()
            } else {
                candidate.extracted_paths.join(", ")
            };
            let (approved_rec, dec_rec) = {
                let mut g = self.inner.lock().unwrap();
                let gen = g.snapshot.slot(acting_slot).session_generation;
                let req_rec = g.governance.create_approval_request(
                    &candidate.action_class,
                    acting_slot,
                    &task.project_id,
                    &task.workspace_path,
                    &task.task_id,
                    gen,
                    approval_scope,
                    &format!("{} -> {}", candidate.tool_label, action_target),
                    Vec::new(),
                );
                let approved = g
                    .governance
                    .decide_approval(
                        &req_rec.approval_id,
                        ApprovalActor::CodexBoundedMediation,
                        ApprovalStatus::Approved,
                        None,
                        &reason_vi,
                    )
                    .unwrap_or(req_rec);
                let eval = PermissionEvaluation {
                    outcome: PermissionOutcome::Allowed,
                    required_authority: AuthorityTier::Da2CodexSupervisor,
                    autonomy_class: AutonomyDecisionClass::CodexSupervisorRequired,
                    enforcement_boundary: EnforcementBoundary::DispatchGatedNativeAdvisory,
                    rule_refs: vec!["APO-R49".into(), "SDC-R27".into(), "BSD07".into()],
                    matched_approval_id: Some(approved.approval_id.clone()),
                    explanation: format!(
                        "[Codex DA2 Approved ({})] {}: {}",
                        scope_str, action_target, reason_vi
                    ),
                    evaluated_at: Utc::now().to_rfc3339(),
                };
                let role = g.snapshot.slot(acting_slot).assigned_role;
                let dec = g.record_eval_decision(
                    acting_slot,
                    role,
                    &candidate.action_class,
                    &task.workspace_path,
                    &eval,
                );
                g.push_event(
                    "DA2-ALLOW",
                    "Codex DA2",
                    format!(
                        "Approved {} ({}) for {} on {}: {}",
                        candidate.tool_label,
                        scope_str,
                        acting_slot.display_name(),
                        task.task_id,
                        reason_vi
                    ),
                    "Approved",
                );
                (approved, dec)
            };
            let _ = self.store.upsert_governance_approval(&approved_rec);
            let _ = self.store.append_governance_decision(&dec_rec);
            self.post_codex_da2_audit_card(
                &task.task_id,
                "Approved Scoped Permission",
                &format!(
                    "**[DA2 Permission Review · {}]** ✓ Đã cấp quyền phạm vi `{}` cho **{}**\n- Công cụ: `{}` (`{}`)\n- Lý do: {}",
                    task.task_id,
                    scope_str,
                    acting_slot.display_name(),
                    candidate.tool_label,
                    action_target,
                    reason_vi
                ),
            );
            self.emit();

            let summary = if vi {
                format!(
                    "✓ Codex (DA2) đã cấp quyền ({}) cho `{}`: {}",
                    scope_str, candidate.tool_label, reason_vi
                )
            } else {
                format!(
                    "✓ Codex (DA2) approved ({}) `{}`: {}",
                    scope_str, candidate.tool_label, reason_vi
                )
            };
            return LiveEscalationResolution::AllowOnce { summary };
        }

        if decision == "reject" {
            let dec_rec = {
                let mut g = self.inner.lock().unwrap();
                let eval = PermissionEvaluation {
                    outcome: PermissionOutcome::Denied,
                    required_authority: AuthorityTier::Da2CodexSupervisor,
                    autonomy_class: AutonomyDecisionClass::CodexSupervisorRequired,
                    enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                    rule_refs: vec!["APO-R52".into(), "SDC-R28".into()],
                    matched_approval_id: None,
                    explanation: format!("[Codex DA2 Rejected] {}: {}", candidate.tool_label, reason_vi),
                    evaluated_at: Utc::now().to_rfc3339(),
                };
                let role = g.snapshot.slot(acting_slot).assigned_role;
                g.record_eval_decision(
                    acting_slot,
                    role,
                    &candidate.action_class,
                    &task.workspace_path,
                    &eval,
                )
            };
            let _ = self.store.append_governance_decision(&dec_rec);
            self.post_codex_da2_audit_card(
                &task.task_id,
                "Rejected Tool Request",
                &format!(
                    "**[DA2 Permission Review · {}]** ✕ Từ chối yêu cầu `{}` của **{}**\n- Lý do: {}",
                    task.task_id,
                    candidate.tool_label,
                    acting_slot.display_name(),
                    reason_vi
                ),
            );
            self.emit();
            return LiveEscalationResolution::RejectOrEscalateUser {
                reason: format!("[Codex DA2 Từ chối] {}", reason_vi),
                park_for_user: false,
            };
        }

        // Default / `"ask_user"` -> Create Pending `ApprovalRecord` + park for Tier 3 Product Authority (`DA3`)!
        let ask_msg = format!(
            "[Codex DA2 -> Chờ Người dùng DA3] {} (Công cụ: `{}`)",
            reason_vi, candidate.tool_label
        );
        {
            let mut g = self.inner.lock().unwrap();
            g.in_turn_da3_escalated_ops.insert(op_id.to_string());
        }
        self.record_parked_user_escalation(acting_slot, &task, op_id, candidate, &ask_msg);
        self.post_codex_da2_audit_card(
            &task.task_id,
            "Escalated to Product Authority (DA3)",
            &format!(
                "**[DA2 Permission Review · {}]** ⚠ Chuyển lên Người dùng (`DA3`) quyết định cho **{}**\n- Công cụ: `{}`\n- Ghi chú Codex: {}",
                task.task_id,
                acting_slot.display_name(),
                candidate.tool_label,
                reason_vi
            ),
        );
        self.emit();
        LiveEscalationResolution::RejectOrEscalateUser {
            reason: ask_msg,
            park_for_user: true,
        }
    }

    fn record_parked_user_escalation(
        &self,
        acting_slot: SlotId,
        task: &OrchestratedTask,
        op_id: &str,
        candidate: &LivePermissionEscalationCandidate,
        reason: &str,
    ) {
        let pending_rec = {
            let mut g = self.inner.lock().unwrap();
            g.record_blocked_tool_request(
                op_id,
                BlockedToolRequestRecord {
                    request_id: candidate.request_id.clone(),
                    tool_label: candidate.tool_label.clone(),
                    action_class: candidate.action_class.clone(),
                    command_line: candidate.command_line.clone(),
                    cwd: candidate.cwd.clone(),
                    extracted_paths: candidate.extracted_paths.clone(),
                    reason: reason.to_string(),
                    hard_da4: false,
                },
            );
            g.pending_user_escalation_reasons
                .insert(op_id.to_string(), reason.to_string());
            g.in_turn_da3_escalated_ops.insert(op_id.to_string());
            let gen = g.snapshot.slot(acting_slot).session_generation;
            let conditions = if !candidate.extracted_paths.is_empty()
                || !candidate.command_line.is_empty()
            {
                vec![ApprovalCondition {
                    condition_id: format!("cond-{}", &Uuid::new_v4().simple().to_string()[..8]),
                    description: candidate.command_line.clone(),
                    allowed_path_prefixes: candidate.extracted_paths.clone(),
                    requires_independent_verification: true,
                    satisfied: false,
                }]
            } else {
                Vec::new()
            };
            let rec = g.governance.create_approval_request(
                &candidate.action_class,
                acting_slot,
                &task.project_id,
                &task.workspace_path,
                &task.task_id,
                gen,
                ApprovalScope::Task,
                reason,
                conditions,
            );
            g.sync_governance_snapshot();
            rec
        };
        let _ = self.store.upsert_governance_approval(&pending_rec);
    }

    fn evaluate_handover_for_operation(
        &self,
        op_id: &str,
        require_live_connection: bool,
    ) -> HandoverEvaluation {
        let eval = {
            let mut g = self.inner.lock().unwrap();
            // Dynamically route queued read-only FrameTaskPrompt / TechnicalReview ops to the
            // user-configured primary coordinator (`Codex` or `Carbon`), never violating AGY
            // `ChiefSupervisor` governance invariant.
            let active_coord = g.snapshot.active_coordinator_slot();
            if let Some(op_mut) = g.orchestration.operations.iter_mut().find(|o| o.operation_id == op_id) {
                if op_mut.state == OperationState::Queued
                    && matches!(
                        op_mut.kind,
                        OperationKind::FrameTaskPrompt | OperationKind::TechnicalReview
                    )
                    && matches!(op_mut.slot_id, SlotId::Codex | SlotId::Carbon)
                    && op_mut.slot_id != active_coord
                {
                    op_mut.slot_id = active_coord;
                    op_mut.role = if active_coord == SlotId::Carbon {
                        if op_mut.kind == OperationKind::FrameTaskPrompt {
                            AgentRole::Planner
                        } else {
                            AgentRole::IndependentReviewer
                        }
                    } else {
                        AgentRole::ChiefSupervisor
                    };
                    g.sync_orchestration_snapshot();
                }
            }
            let slot_states = g.slot_gate_states();
            let Some(op) = g.orchestration.operation(op_id).cloned() else {
                return HandoverEvaluation {
                    operation_id: op_id.to_string(),
                    all_passed: false,
                    gates: vec![],
                    first_blocker: Some(format!("Operation '{}' not found.", op_id)),
                };
            };
            let (_, op_state, connected, role, sid, gen) = slot_states
                .iter()
                .find(|(s, ..)| *s == op.slot_id)
                .cloned()
                .unwrap_or((
                    op.slot_id,
                    SlotOperationState::Idle,
                    false,
                    op.role,
                    String::new(),
                    0,
                ));
            let any_slot_busy = g.any_slot_turn_active();
            let eval = g.orchestration.evaluate_handover_gates(
                op_id,
                &g.governance,
                op_state,
                connected,
                role,
                &sid,
                gen,
                &g.snapshot.budgets,
                require_live_connection,
                any_slot_busy,
            );
            g.orchestration.last_handover_eval = Some(eval.clone());
            g.sync_orchestration_snapshot();
            eval
        };
        self.emit();
        eval
    }

    #[allow(dead_code)]
    fn start_orchestration(&self, workspace: &str) -> Result<String, String> {
        self.start_orchestration_internal(workspace, false)
    }

    fn start_orchestration_internal(
        &self,
        workspace: &str,
        allow_self_orch_busy: bool,
    ) -> Result<String, String> {
        {
            let g = self.inner.lock().unwrap();
            if g.orchestration.control.manual_pause_active
                || g.orchestration.control.control_state == OrchestrationControlState::Paused
            {
                return Err(
                    "Orchestration is manually Paused. Click Resume explicitly before starting."
                        .into(),
                );
            }
        }
        self.step_next_orchestration_internal(workspace, allow_self_orch_busy)
    }

    #[allow(dead_code)]
    fn retry_recoverable_operation(
        &self,
        task_id: &str,
        specific_op_id: Option<&str>,
    ) -> Result<RuntimeOperation, String> {
        self.retry_recoverable_operation_internal(task_id, specific_op_id, false)
    }

    fn retry_recoverable_operation_internal(
        &self,
        task_id: &str,
        specific_op_id: Option<&str>,
        allow_self_orch_busy: bool,
    ) -> Result<RuntimeOperation, String> {
        let (op_rec, task_rec, ctrl_rec) = {
            let mut g = self.inner.lock().unwrap();
            let vi = g.snapshot.app_settings.language.trim() != "en";

            if let Some(busy_slot) = g.any_slot_turn_active() {
                return Err(if vi {
                    format!(
                        "Không thể chạy lại khi {} đang thực thi lượt hiện tại. Vui lòng chờ lượt kết thúc.",
                        busy_slot.display_name()
                    )
                } else {
                    format!(
                        "Cannot retry step while {} has an active turn running.",
                        busy_slot.display_name()
                    )
                });
            }
            let busy_conflict = if allow_self_orch_busy {
                g.snapshot.codex_mediating_permission || g.snapshot.retry_backoff_in_flight
            } else {
                g.snapshot.codex_mediating_permission
                    || !g.snapshot.orch_busy_action.is_empty()
                    || g.snapshot.retry_backoff_in_flight
            };
            if busy_conflict
                || g.orchestration.control.active_execution_op_id.is_some()
                || g.orchestration
                    .operations
                    .iter()
                    .any(|o| o.state.is_in_flight())
            {
                return Err(if vi {
                    "Không thể chạy lại khi vẫn còn bước điều phối hoặc thẩm định Codex (DA2) đang chạy.".into()
                } else {
                    "Cannot retry step while an orchestrated operation or Codex (DA2) arbitration is still in flight.".into()
                });
            }

            if g.orchestration.operations.iter().any(|o| {
                o.state == OperationState::Unknown
                    || (o.state == OperationState::Interrupting && !o.stop_confirmed)
            }) || SlotId::ALL
                .iter()
                .any(|&s| g.governance.has_reconcilable_ownership_for_slot(s))
            {
                return Err(if vi {
                    "Cần đối soát trước khi chạy lại (vẫn còn bước Unknown hoặc khóa ghi Uncertain/Suspended chưa xác nhận)."
                        .into()
                } else {
                    "Reconcile first before retrying (unresolved Unknown operation or Uncertain/Suspended workspace ownership hold remains)."
                        .into()
                });
            }

            let target_tid = if task_id.trim().is_empty() {
                g.orchestration.control.active_task_id.clone()
            } else {
                task_id.trim().to_string()
            };
            let Some(task_snap) = g.orchestration.task(&target_tid).cloned() else {
                return Err(if vi {
                    format!("Không tìm thấy tác vụ '{}'.", target_tid)
                } else {
                    format!("Task '{}' not found.", target_tid)
                });
            };

            if task_snap.reassessment_required && !task_snap.reassessment_completed {
                return Err(if vi {
                    format!(
                        "Tác vụ '{}' đang yêu cầu Ghi nhận tái đánh giá (sau 2 lần thất bại liên tiếp) trước khi chạy lại bước.",
                        target_tid
                    )
                } else {
                    format!(
                        "Task '{}' requires explicit Reassessment acknowledgement (2-failure gate) before retrying.",
                        target_tid
                    )
                });
            }

            let target_op_id = match specific_op_id.map(str::trim).filter(|s| !s.is_empty()) {
                Some(oid) => {
                    let Some(op) = g.orchestration.operation(oid) else {
                        return Err(if vi {
                            format!("Không tìm thấy bước '{}'.", oid)
                        } else {
                            format!("Operation '{}' not found.", oid)
                        });
                    };
                    if op.task_id != target_tid {
                        return Err(if vi {
                            format!("Bước '{}' không thuộc tác vụ '{}'.", oid, target_tid)
                        } else {
                            format!(
                                "Operation '{}' does not belong to task '{}'.",
                                oid, target_tid
                            )
                        });
                    }
                    if !matches!(
                        op.state,
                        OperationState::Failed
                            | OperationState::Interrupted
                            | OperationState::Blocked
                            | OperationState::Cancelled
                    ) {
                        return Err(if vi {
                            format!(
                                "Bước '{}' đang ở trạng thái '{}' nên không cần khôi phục chạy lại.",
                                oid,
                                op.state.label()
                            )
                        } else {
                            format!(
                                "Operation '{}' is in state '{}' and is not in a halted retryable state.",
                                oid,
                                op.state.label()
                            )
                        });
                    }
                    oid.to_string()
                }
                None => {
                    let mut candidates: Vec<&RuntimeOperation> = g
                        .orchestration
                        .operations
                        .iter()
                        .filter(|o| {
                            o.task_id == target_tid
                                && matches!(
                                    o.state,
                                    OperationState::Failed
                                        | OperationState::Interrupted
                                        | OperationState::Blocked
                                        | OperationState::Cancelled
                                )
                        })
                        .collect();
                    candidates.sort_by_key(|o| o.sequence_order);
                    candidates
                        .into_iter()
                        .find(|cand| {
                            cand.depends_on_ops.iter().all(|dep_id| {
                                g.orchestration
                                    .operation(dep_id)
                                    .is_some_and(|p| p.state == OperationState::Completed)
                            })
                        })
                        .map(|o| o.operation_id.clone())
                        .ok_or_else(|| {
                            if vi {
                                format!(
                                    "Tác vụ '{}' không có bước dừng/lỗi nào đủ điều kiện chạy lại.",
                                    target_tid
                                )
                            } else {
                                format!(
                                    "Task '{}' has no halted operation eligible for retry.",
                                    target_tid
                                )
                            }
                        })?
                }
            };

            let target_op_snap = g.orchestration.operation(&target_op_id).cloned().unwrap();
            if !target_op_snap.stop_confirmed {
                return Err(if vi {
                    format!(
                        "Bước '{}' chưa xác nhận dừng an toàn (stop_confirmed = false); cần đối soát trước khi chạy lại.",
                        target_op_id
                    )
                } else {
                    format!(
                        "Operation '{}' has unconfirmed stop (stop_confirmed = false); reconcile first.",
                        target_op_id
                    )
                });
            }

            for dep_id in &target_op_snap.depends_on_ops {
                match g.orchestration.operation(dep_id) {
                    Some(prev) if prev.state == OperationState::Completed => {}
                    Some(prev) => {
                        return Err(if vi {
                            format!(
                                "Không thể chạy bước '{}' khi bước tiền nhiệm '{}' vẫn đang '{}' (phải hoàn tất bước trước theo đúng thứ tự).",
                                target_op_id,
                                dep_id,
                                prev.state.label()
                            )
                        } else {
                            format!(
                                "Cannot retry '{}' while predecessor '{}' is '{}' (predecessors must be Completed).",
                                target_op_id,
                                dep_id,
                                prev.state.label()
                            )
                        });
                    }
                    None => {
                        return Err(if vi {
                            format!("Thiếu bước tiền nhiệm '{}' của '{}'.", dep_id, target_op_id)
                        } else {
                            format!("Missing predecessor '{}' for '{}'.", dep_id, target_op_id)
                        });
                    }
                }
            }

            if target_op_snap.kind == OperationKind::ReviseImplementation {
                if let Some(budget_err) = g
                    .orchestration
                    .check_budget_available("implementation_revision", &g.snapshot.budgets)
                {
                    return Err(budget_err);
                }
            }

            let now = Utc::now().to_rfc3339();
            let op_rec = {
                let op = g.orchestration.operation_mut(&target_op_id).unwrap();
                op.state = OperationState::Queued;
                op.waiting_reason = None;
                op.blocker_reason.clear();
                op.transport_retries_used = 0;
                op.updated_at = now.clone();
                op.clone()
            };
            let has_completed_prior = g
                .orchestration
                .operations
                .iter()
                .any(|o| o.task_id == target_tid && o.state == OperationState::Completed);
            let task_rec = {
                let task = g.orchestration.task_mut(&target_tid).unwrap();
                task.state = if has_completed_prior {
                    TaskState::InProgress
                } else {
                    TaskState::Ready
                };
                task.blocker_reason.clear();
                task.updated_at = now.clone();
                task.clone()
            };
            if g.orchestration.control.active_task_id.is_empty() {
                g.orchestration.control.active_task_id = target_tid.clone();
            }
            if !g.orchestration.control.manual_pause_active
                && g.orchestration.control.control_state == OrchestrationControlState::Cancelled
            {
                g.orchestration.control.control_state = OrchestrationControlState::Idle;
            }
            g.orchestration.control.last_feedback = if vi {
                format!(
                    "Đã xếp hàng chạy lại {} ({} · {}) — giữ nguyên các bước đã hoàn tất trước đó.",
                    op_rec.operation_id,
                    op_rec.kind.short_label(),
                    op_rec.slot_id.display_name()
                )
            } else {
                format!(
                    "Queued retry for {} ({} · {}) on same operation_id — completed prior steps preserved.",
                    op_rec.operation_id,
                    op_rec.kind.short_label(),
                    op_rec.slot_id.display_name()
                )
            };
            g.orchestration.control.updated_at = now.clone();
            let ctrl_rec = g.orchestration.control.clone();
            g.sync_orchestration_snapshot();
            g.push_event(
                "OP-RETRY-QUEUED",
                op_rec.slot_id.display_name(),
                ctrl_rec.last_feedback.clone(),
                "Queued",
            );
            (op_rec, task_rec, ctrl_rec)
        };

        let journal_msg = format!(
            "Operator queued retry for {} ({}) on task {} (same operation_id, completed predecessors preserved).",
            op_rec.operation_id,
            op_rec.kind.short_label(),
            task_rec.task_id
        );
        self.store.persist_requeue_or_retry_atomic(
            &op_rec,
            &task_rec,
            &ctrl_rec,
            Some((op_rec.slot_id.id_str(), "OP-RETRY-QUEUED", &journal_msg)),
        )?;
        sync_task_bridge_docs_shared(&self.inner, &self.store, &task_rec.task_id, true);
        refresh_cached_workspace_fs_shared(&self.inner);
        self.emit();
        Ok(op_rec)
    }

    fn retry_and_dispatch_recoverable_operation(
        &self,
        task_id: &str,
        specific_op_id: Option<&str>,
        workspace: &str,
    ) -> Result<String, String> {
        self.retry_and_dispatch_recoverable_operation_internal(
            task_id,
            specific_op_id,
            workspace,
            false,
        )
    }

    fn retry_and_dispatch_recoverable_operation_internal(
        &self,
        task_id: &str,
        specific_op_id: Option<&str>,
        workspace: &str,
        allow_self_orch_busy: bool,
    ) -> Result<String, String> {
        let op_rec = self.retry_recoverable_operation_internal(
            task_id,
            specific_op_id,
            allow_self_orch_busy,
        )?;
        let (manual_paused, mode, vi) = {
            let g = self.inner.lock().unwrap();
            (
                g.orchestration.control.manual_pause_active,
                g.orchestration.control.execution_mode,
                g.snapshot.app_settings.language.trim() != "en",
            )
        };
        if manual_paused {
            return Ok(if vi {
                format!(
                    "Đã đưa {} trở lại hàng đợi (Quy trình đang Tạm dừng thủ công — bấm Tiếp tục khi sẵn sàng).",
                    op_rec.operation_id
                )
            } else {
                format!(
                    "Re-queued {} (Orchestration is manually Paused — click Resume when ready).",
                    op_rec.operation_id
                )
            });
        }
        match mode {
            ExecutionMode::ReviewOnly => Ok(if vi {
                format!(
                    "Đã đưa {} trở lại hàng đợi (chế độ APM01 · Chỉ xem kế hoạch không tự động phát lệnh thực thi).",
                    op_rec.operation_id
                )
            } else {
                format!(
                    "Re-queued {} (APM01 · Review Only mode keeps operation queued without auto-dispatch).",
                    op_rec.operation_id
                )
            }),
            ExecutionMode::SelectedTaskExecution | ExecutionMode::BoundedAutonomousExecution => {
                self.start_orchestration_internal(workspace, allow_self_orch_busy)
            }
            ExecutionMode::ManualTaskExecution => {
                self.step_next_orchestration_internal(workspace, allow_self_orch_busy)
            }
        }
    }

    fn approve_or_grant_active_task_write(&self, task_id: &str) -> Result<ApprovalRecord, String> {
        let (executor_slot, project_id, workspace_path, task_title, existing_pending_id, existing_active_opt) = {
            let mut g = self.inner.lock().unwrap();
            let task = g
                .orchestration
                .task(task_id)
                .ok_or_else(|| format!("Task '{}' was not found.", task_id))?
                .clone();
            let cur_gen = g.snapshot.slot(task.executor_slot).session_generation;
            let mut active_updated: Option<ApprovalRecord> = None;
            if task.executor_slot != SlotId::Flexible {
                if let Some(active) = g
                    .snapshot
                    .governance
                    .approvals
                    .iter()
                    .find(|a| {
                        a.is_active_grant()
                            && a.action_kind == "write_workspace_source"
                            && a.target_slot_id == task.executor_slot.id_str()
                            && a.task_id == task.task_id
                            && ApprovalActor::from_str(&a.granted_by).is_product_authority()
                    })
                    .cloned()
                {
                    let mut synced = active;
                    synced.session_generation = cur_gen;
                    let norm_ws = crate::governance::normalize_workspace_path(&task.workspace_path);
                    for c in &mut synced.conditions {
                        if !c.allowed_path_prefixes.is_empty()
                            && !crate::governance::paths_match_prefixes(
                                &task.workspace_path,
                                &norm_ws,
                                &task.target_paths,
                                &c.allowed_path_prefixes,
                            )
                        {
                            c.allowed_path_prefixes = task.target_paths.clone();
                            c.description = format!(
                                "Write access restricted to target paths: {}",
                                task.target_paths.join(", ")
                            );
                        }
                    }
                    let mut snap_gov = g.governance.snapshot();
                    if let Some(in_eng) = snap_gov
                        .approvals
                        .iter_mut()
                        .find(|x| x.approval_id == synced.approval_id)
                    {
                        in_eng.session_generation = cur_gen;
                        in_eng.conditions = synced.conditions.clone();
                    }
                    g.governance = GovernanceEngine::new(
                        snap_gov.rules,
                        snap_gov.approvals,
                        snap_gov.ownerships,
                        snap_gov.recent_decisions,
                        snap_gov.verification_refs,
                    );
                    g.sync_governance_snapshot();
                    active_updated = Some(synced);
                }
            }
            let existing = g
                .snapshot
                .governance
                .approvals
                .iter()
                .find(|a| {
                    a.status == ApprovalStatus::Pending
                        && a.action_kind == "write_workspace_source"
                        && a.target_slot_id == task.executor_slot.id_str()
                        && a.task_id == task.task_id
                        && (task.executor_slot != SlotId::Flexible
                            || a.session_generation == cur_gen)
                })
                .map(|a| a.approval_id.clone());
            (
                task.executor_slot,
                task.project_id.clone(),
                task.workspace_path.clone(),
                task.title.clone(),
                existing,
                active_updated,
            )
        };

        if let Some(already_active) = existing_active_opt {
            let _ = self.store.upsert_governance_approval(&already_active);
            let next_op_id = {
                let g = self.inner.lock().unwrap();
                g.orchestration
                    .operations
                    .iter()
                    .find(|o| {
                        o.task_id == task_id
                            && o.kind.is_write_capable()
                            && !matches!(
                                o.state,
                                OperationState::Completed | OperationState::Cancelled
                            )
                    })
                    .map(|o| o.operation_id.clone())
            };
            if let Some(op_id) = next_op_id {
                let _ = self.evaluate_handover_for_operation(&op_id, false);
            }
            self.emit();
            return Ok(already_active);
        }

        let (approved, pending_opt) = {
            let mut g = self.inner.lock().unwrap();
            let gen = g.snapshot.slot(executor_slot).session_generation;
            let (aid, created_pending) = match existing_pending_id {
                Some(id) => (id, None),
                None => {
                    let req = g.governance.create_approval_request(
                        "write_workspace_source",
                        executor_slot,
                        &project_id,
                        &workspace_path,
                        task_id,
                        gen,
                        ApprovalScope::Task,
                        &format!("Workspace write permission for {} ({})", task_id, task_title),
                        Vec::new(),
                    );
                    (req.approval_id.clone(), Some(req))
                }
            };
            let approved = g.governance.decide_approval(
                &aid,
                ApprovalActor::ProductAuthorityUi,
                ApprovalStatus::Approved,
                None,
                "Approved inline by Product Authority",
            )?;
            g.sync_governance_snapshot();
            g.push_event(
                "GOV-DECIDE",
                &approved.target_slot_id,
                format!("Approval {} -> Approved by ProductAuthorityUi", approved.approval_id),
                "Approved",
            );
            (approved, created_pending)
        };
        if let Some(ref p) = pending_opt {
            let _ = self.store.upsert_governance_approval(p);
        }
        self.store.upsert_governance_approval(&approved)?;
        let next_op_id = {
            let g = self.inner.lock().unwrap();
            g.orchestration
                .operations
                .iter()
                .find(|o| {
                    o.task_id == task_id
                        && o.kind.is_write_capable()
                        && !matches!(o.state, OperationState::Completed | OperationState::Cancelled)
                })
                .or_else(|| {
                    g.orchestration.operations.iter().find(|o| {
                        o.task_id == task_id
                            && (o.state.is_queue_dispatchable() || o.state == OperationState::Waiting)
                    })
                })
                .map(|o| o.operation_id.clone())
        };
        if let Some(op_id) = next_op_id {
            let _ = self.evaluate_handover_for_operation(&op_id, false);
        }
        self.emit();
        Ok(approved)
    }

    fn ensure_codex_or_user_task_write_grant(
        &self,
        task: &OrchestratedTask,
        target_slot: SlotId,
        actor: ApprovalActor,
        note: &str,
    ) -> Result<(), String> {
        if target_slot == SlotId::Codex && !actor.is_product_authority() {
            return Ok(());
        }
        if actor.is_product_authority() && target_slot == task.executor_slot {
            let _ = self.approve_or_grant_active_task_write(&task.task_id)?;
            return Ok(());
        }
        let maybe_rec = {
            let mut g = self.inner.lock().unwrap();
            let cur_gen = g.snapshot.slot(target_slot).session_generation;
            let already = g.snapshot.governance.approvals.iter().any(|a| {
                a.is_active_grant()
                    && a.action_kind == "write_workspace_source"
                    && a.target_slot_id == target_slot.id_str()
                    && a.task_id == task.task_id
                    && (target_slot != SlotId::Flexible || a.session_generation == cur_gen)
            });
            if already {
                None
            } else {
                let req = g.governance.create_approval_request(
                    "write_workspace_source",
                    target_slot,
                    &task.project_id,
                    &task.workspace_path,
                    &task.task_id,
                    cur_gen,
                    ApprovalScope::Task,
                    &format!("Scoped write permission for {} ({})", task.task_id, task.title),
                    Vec::new(),
                );
                let approved = g.governance.decide_approval(
                    &req.approval_id,
                    actor,
                    ApprovalStatus::Approved,
                    None,
                    note,
                )?;
                g.sync_governance_snapshot();
                Some(approved)
            }
        };
        if let Some(rec) = maybe_rec {
            self.store.upsert_governance_approval(&rec)?;
        }
        Ok(())
    }

    fn complete_halted_implement_step_as_no_change(
        &self,
        task_id: &str,
        op_id: &str,
        actor: ApprovalActor,
        provenance_summary: &str,
        workspace: &str,
    ) -> Result<String, String> {
        self.complete_halted_implement_step_as_no_change_internal(
            task_id,
            op_id,
            actor,
            provenance_summary,
            workspace,
            false,
        )
    }

    fn complete_halted_implement_step_as_no_change_internal(
        &self,
        task_id: &str,
        op_id: &str,
        actor: ApprovalActor,
        provenance_summary: &str,
        workspace: &str,
        allow_self_orch_busy: bool,
    ) -> Result<String, String> {
        let (ws_path, target_paths, vi) = {
            let g = self.inner.lock().unwrap();
            let vi = g.snapshot.app_settings.language.trim() != "en";
            let Some(task) = g.orchestration.task(task_id) else {
                return Err(format!("Task '{}' not found.", task_id));
            };
            let Some(op) = g.orchestration.operation(op_id) else {
                return Err(format!("Operation '{}' not found.", op_id));
            };
            if !matches!(
                op.kind,
                OperationKind::ImplementChange | OperationKind::ReviseImplementation
            ) {
                return Err(if vi {
                    "Chỉ áp dụng Giữ tệp hiện có (NO_CHANGE) cho bước Thực thi hoặc Sửa đổi.".into()
                } else {
                    "NO_CHANGE acceptance applies only to ImplementChange or ReviseImplementation steps.".into()
                });
            }
            (task.workspace_path.clone(), task.target_paths.clone(), vi)
        };

        // Sanitize target paths and require at least one existing non-empty target path on disk
        // (so optional uncreated files or previously poisoned tokens cannot falsely block SDO17).
        let present_target_paths =
            verify_no_change_targets_safe_and_present(&ws_path, &target_paths)?;
        let manifest = compute_target_files_digest_manifest(&ws_path, &present_target_paths)?;
        let manifest_json = serde_json::to_string(&manifest).unwrap_or_default();
        let post_snap = capture_workspace_snapshot(&ws_path, &present_target_paths);
        let post_json = serde_json::to_string(&post_snap).unwrap_or_default();

        let (op_rec, task_rec, ctrl_rec, dec_rec, art_rec, auto_continue, manual_paused) = {
            let mut g = self.inner.lock().unwrap();
            let now = Utc::now().to_rfc3339();
            let op_rec = {
                let op = g.orchestration.operation_mut(op_id).unwrap();
                op.state = OperationState::Completed;
                op.waiting_reason = None;
                op.stop_confirmed = true;
                op.blocker_reason.clear();
                op.post_snapshot_json = post_json;
                op.candidate_fingerprint_json = manifest_json.clone();
                op.evidence_summary = provenance_summary.to_string();
                op.updated_at = now.clone();
                op.clone()
            };
            g.snapshot.blocked_tool_requests.remove(op_id);
            g.pending_user_escalation_reasons.remove(op_id);
            g.in_turn_da3_escalated_ops.remove(op_id);

            let task_rec = {
                let t = g.orchestration.task_mut(task_id).unwrap();
                t.state = TaskState::WaitingVerification;
                t.blocker_reason.clear();
                t.verified_digest_json.clear();
                t.updated_at = now.clone();
                t.clone()
            };

            let req_tier = if actor.is_product_authority() {
                AuthorityTier::Da3ProductAuthority
            } else {
                AuthorityTier::Da2CodexSupervisor
            };
            let auto_cls = if actor.is_product_authority() {
                AutonomyDecisionClass::ProductAuthorityRequired
            } else {
                AutonomyDecisionClass::CodexSupervisorRequired
            };
            let eval = PermissionEvaluation {
                outcome: PermissionOutcome::Allowed,
                required_authority: req_tier,
                autonomy_class: auto_cls,
                enforcement_boundary: EnforcementBoundary::DispatchGatedNativeAdvisory,
                rule_refs: vec!["SDO17".into(), "VAR06".into()],
                matched_approval_id: None,
                explanation: provenance_summary.to_string(),
                evaluated_at: now.clone(),
            };
            let dec = g.record_eval_decision(
                op_rec.slot_id,
                op_rec.role,
                "accept_no_change_existing_targets",
                &task_rec.workspace_path,
                &eval,
            );

            let summary_md = format!(
                "Task: {} — {}\nOperation: {} ({})\nProducer: {} ({})\nResolution: NO_CHANGE_ALREADY_SATISFIED ({})\n\nSummary:\n{}\n\nCandidate SHA-256 File Fingerprints:\n{}",
                task_rec.task_id,
                task_rec.title,
                op_rec.operation_id,
                op_rec.kind.label(),
                op_rec.slot_id.display_name(),
                op_rec.role.label(),
                actor.as_str(),
                provenance_summary,
                format_digest_manifest_summary(&manifest)
            );
            let art = ArtifactRegistryRecord {
                artifact_id: format!("art-op-{}", op_rec.operation_id),
                project_id: task_rec.project_id.clone(),
                workspace_path: task_rec.workspace_path.clone(),
                task_id: task_rec.task_id.clone(),
                operation_id: op_rec.operation_id.clone(),
                category: "Implementation".into(),
                artifact_type: "implementation".into(),
                title: format!("{} — {}", op_rec.kind.short_label(), task_rec.title),
                producer_slot: op_rec.slot_id.id_str().to_string(),
                validity_status: "Recorded".into(),
                location_ref: task_rec.workspace_path.clone(),
                content_hash: sha256_bytes(manifest_json.as_bytes()),
                summary_md,
                created_at: now.clone(),
                updated_at: now.clone(),
            };
            g.upsert_artifact_in_memory(art.clone());

            let auto_cont = g
                .orchestration
                .control
                .execution_mode
                .auto_continues_after_operation()
                && !g.orchestration.control.control_state.blocks_new_dispatch();
            let paused = g.orchestration.control.manual_pause_active;
            if !paused
                && g.orchestration.control.control_state == OrchestrationControlState::Cancelled
            {
                g.orchestration.control.control_state = OrchestrationControlState::Idle;
            }
            g.orchestration.control.last_feedback = provenance_summary.to_string();
            g.orchestration.control.updated_at = now.clone();
            let ctrl = g.orchestration.control.clone();
            g.sync_governance_snapshot();
            g.sync_orchestration_snapshot();
            g.push_event(
                "SDO17-NOCHANGE",
                op_rec.slot_id.display_name(),
                provenance_summary.to_string(),
                "Completed",
            );
            (op_rec, task_rec, ctrl, dec, art, auto_cont, paused)
        };

        self.store.persist_no_change_step_completion_atomic(
            &op_rec,
            &task_rec,
            &ctrl_rec,
            &dec_rec,
            &art_rec,
        )?;
        sync_task_bridge_docs_shared(&self.inner, &self.store, &task_rec.task_id, true);
        refresh_cached_workspace_fs_shared(&self.inner);
        self.emit();

        let eff_ws = if workspace.trim().is_empty() {
            task_rec.workspace_path.as_str()
        } else {
            workspace
        };

        if auto_continue && !manual_paused {
            match self.start_orchestration_internal(eff_ws, allow_self_orch_busy) {
                Ok(dispatch_msg) => Ok(if vi {
                    format!(
                        "{} -> Đã chuyển tự động sang bước Kiểm chứng ({})",
                        provenance_summary, dispatch_msg
                    )
                } else {
                    format!(
                        "{} -> Auto-dispatched Verification ({})",
                        provenance_summary, dispatch_msg
                    )
                }),
                Err(_) => Ok(provenance_summary.to_string()),
            }
        } else {
            let next_op_id = {
                let g = self.inner.lock().unwrap();
                let mut ops: Vec<&RuntimeOperation> = g
                    .orchestration
                    .operations
                    .iter()
                    .filter(|o| o.task_id == task_rec.task_id && o.state.is_queue_dispatchable())
                    .collect();
                ops.sort_by_key(|o| o.sequence_order);
                ops.first().map(|o| o.operation_id.clone())
            };
            if let Some(nid) = next_op_id {
                let _ = self.evaluate_handover_for_operation(&nid, false);
            }
            Ok(provenance_summary.to_string())
        }
    }

    async fn arbitrate_post_block_step_with_codex(
        &self,
        task: &OrchestratedTask,
        head_op: &RuntimeOperation,
        workspace: &str,
        auto_triggered: bool,
    ) -> Result<String, String> {
        let (vi, blocked_reqs, last_slot_msg_body) = {
            let g = self.inner.lock().unwrap();
            let vi = g.snapshot.app_settings.language.trim() != "en";
            let coord_slot = g.snapshot.active_coordinator_slot();
            let coord_name = coord_slot.display_name();
            let c_slot = g.snapshot.slot(coord_slot);
            let prelatched_by_caller = g.codex_da2_active
                && c_slot.current_assignment.contains("(DA2)")
                && c_slot.operation_state == SlotOperationState::Sending;
            #[cfg(not(test))]
            let has_mock = false;
            #[cfg(test)]
            let has_mock = self.test_codex_da2_fn.lock().unwrap().is_some();
            if !has_mock
                && (c_slot.connection_state != SlotConnectionState::Connected
                    || (c_slot.operation_state != SlotOperationState::Idle && !prelatched_by_caller))
            {
                return Err(if vi {
                    format!("{} chưa kết nối hoặc đang bận. Vui lòng kết nối {} trước hoặc dùng nút 'Tôi Cấp quyền & Chạy lại Bước'.", coord_name, coord_name)
                } else {
                    format!("{} is not Connected & Idle. Connect {} first or use 'Grant Scope & Retry'.", coord_name, coord_name)
                });
            }
            let reqs = g
                .snapshot
                .blocked_tool_requests
                .get(&head_op.operation_id)
                .cloned()
                .unwrap_or_default();
            let op_meta_prefix = format!("{} ·", head_op.operation_id);
            let last_msg = g
                .snapshot
                .slot(head_op.slot_id)
                .messages
                .iter()
                .rev()
                .find(|m| {
                    m.sender_kind == "agent"
                        && !m.body.trim().is_empty()
                        && (m.meta == head_op.operation_id || m.meta.starts_with(&op_meta_prefix))
                })
                .map(|m| truncate_utf8_safe(m.body.trim(), 3200))
                .unwrap_or_else(|| {
                    let ev = head_op.evidence_summary.trim();
                    if !ev.is_empty() && ev != head_op.blocker_reason.trim() {
                        truncate_utf8_safe(ev, 3200)
                    } else {
                        String::new()
                    }
                });
            (vi, reqs, last_msg)
        };

        // Single-file deletion requests MUST stay parked for User DA3 confirmation on the Flowcard!
        let pending_delete_paths: Vec<String> = blocked_reqs
            .iter()
            .filter(|r| r.action_class == "delete_workspace_file" && !r.hard_da4)
            .flat_map(|r| r.extracted_paths.iter().cloned())
            .collect();
        if !pending_delete_paths.is_empty() {
            let mut created_rec: Option<ApprovalRecord> = None;
            {
                let mut g = self.inner.lock().unwrap();
                let already_pending = g.snapshot.governance.approvals.iter().any(|a| {
                    a.action_kind == "delete_workspace_file"
                        && a.task_id == task.task_id
                        && a.status == ApprovalStatus::Pending
                });
                let msg = if vi {
                    format!(
                        "[Chờ Người dùng DA3] Bước {} xin phép xóa tệp lẻ: {}. Bản gốc sẽ tự động sao lưu vào .bridge/trash/{}/ trước khi xóa.",
                        task.task_id,
                        pending_delete_paths.join(", "),
                        task.task_id
                    )
                } else {
                    format!(
                        "[Awaiting User DA3] Step {} requested deleting single file(s): {}. Backed up to .bridge/trash/{}/ first.",
                        task.task_id,
                        pending_delete_paths.join(", "),
                        task.task_id
                    )
                };
                if !already_pending {
                    let gen = g.snapshot.slot(head_op.slot_id).session_generation;
                    let rec = g.governance.create_approval_request(
                        "delete_workspace_file",
                        head_op.slot_id,
                        &task.project_id,
                        &task.workspace_path,
                        &task.task_id,
                        gen,
                        ApprovalScope::Task,
                        &msg,
                        vec![ApprovalCondition {
                            condition_id: format!(
                                "cond-{}",
                                &Uuid::new_v4().simple().to_string()[..8]
                            ),
                            description: String::new(),
                            allowed_path_prefixes: pending_delete_paths.clone(),
                            requires_independent_verification: true,
                            satisfied: false,
                        }],
                    );
                    g.sync_governance_snapshot();
                    created_rec = Some(rec);
                }
                g.orchestration.control.last_feedback = msg.clone();
                g.sync_orchestration_snapshot();
            }
            if let Some(rec) = created_rec {
                let _ = self.store.upsert_governance_approval(&rec);
            }
            self.emit();
            return Ok("Đã giữ yêu cầu xóa tệp lẻ chờ bạn duyệt (DA3) ngay trên Flowcard.".into());
        }

        let clean_targets =
            crate::orchestration::plan::sanitize_workspace_target_paths(&task.target_paths);
        let target_disk_reports =
            inspect_target_files_on_disk_for_da2(&task.workspace_path, &clean_targets);
        let existing_valid_target_files_ready =
            verify_no_change_targets_safe_and_present(&task.workspace_path, &clean_targets).is_ok();
        let all_targets_exist_non_empty =
            verify_all_target_files_exist_non_empty(&task.workspace_path, &clean_targets).is_ok();
        let req_id = format!("postblk-{}", &Uuid::new_v4().simple().to_string()[..8]);

        {
            let mut g = self.inner.lock().unwrap();
            let msg = if vi {
                if auto_triggered {
                    format!(
                        "⏳ Codex (DA2) đang tự động thẩm định kết quả bước {} ({}) để chuyển sang Kiểm chứng hoặc cấp quyền chạy lại (không tốn ngân sách Sửa đổi 5/5)...",
                        head_op.operation_id,
                        head_op.slot_id.display_name()
                    )
                } else {
                    format!(
                        "⏳ Codex (DA2) đang đánh giá bước dừng {} ({}) trong phạm vi dự án (không tốn ngân sách Sửa đổi 5/5)...",
                        head_op.operation_id,
                        head_op.slot_id.display_name()
                    )
                }
            } else {
                format!(
                    "⏳ Codex (DA2) evaluating halted step {} ({}) (zero 5/5 Revision budget burn)...",
                    head_op.operation_id,
                    head_op.slot_id.display_name()
                )
            };
            g.snapshot.codex_mediating_permission = true;
            g.snapshot.auto_transition_in_flight = true;
            g.snapshot.codex_mediating_banner_text = msg.clone();
            g.orchestration.control.last_feedback = msg;
            g.sync_orchestration_snapshot();
        }
        self.emit();

        let packet = serde_json::json!({
            "request_id": req_id,
            "task_id": task.task_id,
            "operation_id": head_op.operation_id,
            "operation_kind": head_op.kind.short_label(),
            "acting_slot": head_op.slot_id.display_name(),
            "workspace_path": task.workspace_path,
            "approved_target_paths": clean_targets,
            "task_objective": task.objective,
            "step_objective": head_op.step_objective,
            "blocker_reason": head_op.blocker_reason,
            "evidence_summary": head_op.evidence_summary,
            "recorded_blocked_tool_requests": blocked_reqs,
            "last_agent_message_excerpt": last_slot_msg_body,
            "all_target_files_exist_and_non_empty": all_targets_exist_non_empty,
            "existing_valid_target_files_ready": existing_valid_target_files_ready,
            "on_disk_target_files": target_disk_reports,
        });
        let prompt = format!(
            "[Bridge V2 · Tier 2 Coordinator (DA2) Post-Block Resolution & Arbitration — READ-ONLY]\n\
You are the active Coordinator (`DA2` Technical Supervisor). Do NOT call any file-writing or git-mutating tools.\n\
Inspect the halted workflow step packet below:\n\
```json\n{}\n```\n\n\
Choose ONE deterministic resolution:\n\
1. `\"approve_and_rerun\"`: When the step needs task write authorization, bounded auxiliary in-workspace file write paths (`extra_write_paths`), and/or bounded in-workspace technical commands (`allow_commands`, e.g. `python ...`, `cargo check`, `cargo test`) to complete `task_objective`.\n\
2. `\"no_change_already_satisfied\"` (`SDO17`): Allowed when `operation_kind` is `Implement` or `Revise`, `existing_valid_target_files_ready == true`, AND current-turn evidence strictly for THIS `task_id` & `operation_id` (`evidence_summary` / `last_agent_message_excerpt` / `on_disk_target_files`) proves the step's deliverable is genuinely satisfied without editing target source files (including packaging/installer builds with exit code 0 + artifact/SHA-256, completed read-only diagnostic reproduction, or target source already implementing the objective). NEVER choose this when required live/runtime verification evidence for this `task_id` is still missing!\n\
3. `\"ask_user\"` or `\"reject\"`: When current-turn findings show an external/live deployment or environment blocker (e.g. stale Vercel deployment, unverified Supabase RPC, missing credentials, DA4-restricted command, product decision needed) OR insufficient evidence where re-running unchanged would loop. Provide a concrete `reason_vi` summarizing what was verified and what DA3 action or plan adjustment is needed next.\n\n\
Respond with ONLY a single fenced `json` block matching this exact schema:\n\
```json\n{{\n  \"bridge_post_block_verdict_v1\": true,\n  \"request_id\": \"{}\",\n  \"task_id\": \"{}\",\n  \"decision\": \"approve_and_rerun\",\n  \"extra_write_paths\": [],\n  \"allow_commands\": [],\n  \"reason_vi\": \"<1-2 câu giải thích rõ ràng bằng Tiếng Việt>\"\n}}\n```",
            serde_json::to_string_pretty(&packet).unwrap_or_default(),
            req_id,
            task.task_id
        );

        let mut postblock_guard = Some(ResetOnDrop::new({
            let inner_g = Arc::clone(&self.inner);
            let upd_g = Arc::clone(&self.on_update);
            move || {
                let snap = {
                    let mut g = inner_g.lock().unwrap();
                    g.snapshot.codex_mediating_permission = false;
                    g.snapshot.auto_transition_in_flight = false;
                    g.snapshot.codex_mediating_banner_text.clear();
                    g.snapshot.clone()
                };
                (upd_g)(snap);
            }
        }));

        // Keep `auto_transition_in_flight = true` continuously latched through decision parsing
        // and state mutation so NotificationTracker NEVER observes a transient `Blocked` frame when
        // DA2 resolves the step via `approve_and_rerun` or `no_change_already_satisfied`, while
        // clearing `codex_mediating_permission = false` (without emitting!) after the DA2 query
        // returns so `retry_and_dispatch_recoverable_operation` can acquire dispatch cleanly.
        let codex_res = self.query_codex_da2_readonly(&prompt).await;
        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot.codex_mediating_permission = false;
            g.snapshot.codex_mediating_banner_text.clear();
        }
        let raw_txt = codex_res?;
        let parsed = extract_json_object_from_markdown(&raw_txt).ok_or_else(|| {
            if vi {
                "Phản hồi của Codex (DA2) không đúng định dạng JSON chuẩn.".to_string()
            } else {
                "Codex (DA2) post-block response did not contain a valid JSON object.".to_string()
            }
        })?;

        let v1_ok = parsed
            .get("bridge_post_block_verdict_v1")
            .and_then(Value::as_bool)
            == Some(true)
            || parsed
                .get("bridge_permission_verdict_v1")
                .and_then(Value::as_bool)
                == Some(true);
        let req_ok = parsed.get("request_id").and_then(Value::as_str) == Some(req_id.as_str());
        let task_ok =
            parsed.get("task_id").and_then(Value::as_str) == Some(task.task_id.as_str());
        if !v1_ok || !req_ok || !task_ok {
            return Err(if vi {
                "Phản hồi JSON của Codex (DA2) không khớp mã yêu cầu / mã tác vụ.".into()
            } else {
                "Codex (DA2) JSON verdict mismatched request_id or task_id.".into()
            });
        }

        let decision = parsed
            .get("decision")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let reason_vi = parsed
            .get("reason_vi")
            .or_else(|| parsed.get("reason"))
            .and_then(Value::as_str)
            .unwrap_or("Đã đánh giá bước dừng theo phạm vi kỹ thuật của tác vụ.")
            .trim()
            .to_string();

        match decision.as_str() {
            "approve_and_rerun" | "approve_scoped" => {
                let extra_paths: Vec<String> = parsed
                    .get("extra_write_paths")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();
                let allow_cmds: Vec<String> = parsed
                    .get("allow_commands")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();

                // Deterministic DA4 & workspace containment validation on every path and command!
                if !extra_paths.is_empty() {
                    if let Some(da4_err) = check_hard_da4_prohibition(
                        &task.workspace_path,
                        &extra_paths,
                        "",
                        "",
                        vi,
                    ) {
                        return Err(da4_err);
                    }
                    if !crate::governance::paths_within_workspace(&task.workspace_path, &extra_paths)
                    {
                        return Err(if vi {
                            format!(
                                "Từ chối cấp quyền đường dẫn ngoài thư mục dự án: {:?}.",
                                extra_paths
                            )
                        } else {
                            format!(
                                "Rejected extra_write_paths outside workspace: {:?}.",
                                extra_paths
                            )
                        });
                    }
                }
                for cmd in &allow_cmds {
                    if let Some(da4_err) =
                        check_hard_da4_prohibition(&task.workspace_path, &[], cmd, "", vi)
                    {
                        return Err(da4_err);
                    }
                }

                let grants_digest_before = {
                    let g = self.inner.lock().unwrap();
                    v31_ops::active_grants_digest_for_task_locked(
                        &g,
                        &task.task_id,
                        Utc::now().timestamp_millis(),
                    )
                };

                // Ensure task-scoped `write_workspace_source` grant exists for `head_op.slot_id` (via CodexBoundedMediation if none exists)
                self.ensure_codex_or_user_task_write_grant(
                    task,
                    head_op.slot_id,
                    ApprovalActor::CodexBoundedMediation,
                    &reason_vi,
                )?;

                // Stage 4B (`AUD-09`): Pre-compute 16 MB disk SHA-256 hashes OUTSIDE `self.inner.lock()` and `dyn_arc.lock()`!
                let mut precomputed_cmd_grants: Vec<ApprovedCommandGrant> = Vec::new();
                for cmd in &allow_cmds {
                    let norm = normalize_command_fingerprint(cmd);
                    if !norm.is_empty()
                        && !precomputed_cmd_grants
                            .iter()
                            .any(|x| x.normalized_command == norm)
                    {
                        let hashes = compute_referenced_workspace_file_sha256(
                            &task.workspace_path,
                            &extra_paths,
                            cmd,
                        );
                        precomputed_cmd_grants.push(ApprovedCommandGrant {
                            normalized_command: norm,
                            referenced_file_sha256: hashes,
                            consume_once: false,
                            granted_by: "Codex DA2".into(),
                        });
                    }
                }

                // Register `DynamicTurnGrants` (`extra_approved_write_paths` & SHA-256-pinned `approved_command_patterns`)
                let dyn_arc = {
                    let mut g = self.inner.lock().unwrap();
                    g.snapshot
                        .blocked_tool_requests
                        .remove(&head_op.operation_id);
                    g.dynamic_grants_for_task(&task.task_id)
                };
                if let Ok(mut dg) = dyn_arc.lock() {
                    for p in &extra_paths {
                        if !dg.extra_approved_write_paths.contains(p) {
                            dg.extra_approved_write_paths.push(p.clone());
                        }
                    }
                    for cg in precomputed_cmd_grants {
                        if !dg
                            .approved_command_patterns
                            .iter()
                            .any(|x| x.normalized_command == cg.normalized_command)
                        {
                            dg.approved_command_patterns.push(cg);
                        }
                    }
                }

                let grants_digest_after = {
                    let g = self.inner.lock().unwrap();
                    v31_ops::active_grants_digest_for_task_locked(
                        &g,
                        &task.task_id,
                        Utc::now().timestamp_millis(),
                    )
                };
                // Anti-loop guard: if a deterministic halted checkpoint is active, OR this operation
                // already executed >= 2 attempts with ZERO new grants/paths/commands, DO NOT re-dispatch!
                let (prior_attempts_for_op, has_halted_cp) = {
                    let g = self.inner.lock().unwrap();
                    let atts = g
                        .orchestration
                        .attempts
                        .iter()
                        .filter(|a| a.operation_id == head_op.operation_id)
                        .count();
                    let hcp = g
                        .snapshot
                        .v31
                        .checkpoints
                        .get(&task.task_id)
                        .is_some_and(|c| c.halted_immediately);
                    (atts, hcp)
                };
                if grants_digest_before == grants_digest_after
                    && extra_paths.is_empty()
                    && allow_cmds.is_empty()
                    && (has_halted_cp || prior_attempts_for_op >= 2)
                {
                    let diag = crate::orchestration::v31_hardening::diagnose_blocker_structured(
                        &reason_vi,
                        false,
                        false,
                        false,
                        false,
                        false,
                        false,
                        false,
                    );
                    let (cp_saved, prop_saved) = {
                        let mut g = self.inner.lock().unwrap();
                        let pair = v31_ops::v31_record_step_blocker_checkpoint_locked(
                            &mut g,
                            &task.task_id,
                            &head_op.operation_id,
                            head_op.kind,
                            &diag,
                            "",
                            &reason_vi,
                            true,
                        );
                        g.sync_orchestration_snapshot();
                        pair
                    };
                    let _ = self.store.upsert_v31_blocker_checkpoint(&cp_saved);
                    let _ = self.store.v31_upsert_codex_proposal(&prop_saved);
                    self.emit();
                    return Ok(format!(
                        "Dừng lặp: điều kiện/quyền của '{}' không thay đổi sau đề xuất chạy lại ({}).",
                        head_op.operation_id, reason_vi
                    ));
                }

                self.post_codex_da2_audit_card(
                    &task.task_id,
                    if auto_triggered {
                        "Auto Post-Block Approved & Rerun"
                    } else {
                        "Post-Block Approved & Auto-Rerun"
                    },
                    &format!(
                        "**[DA2 Post-Block Resolution · {}]** ✓ Đã cấp quyền phạm vi tác vụ & tự động chạy lại `{}` (**{}**)\n- Lý do: {}",
                        task.task_id,
                        head_op.operation_id,
                        head_op.slot_id.display_name(),
                        reason_vi
                    ),
                );

                let eff_ws = if workspace.trim().is_empty() {
                    task.workspace_path.as_str()
                } else {
                    workspace
                };
                let dispatch_msg = self.retry_and_dispatch_recoverable_operation(
                    &task.task_id,
                    Some(&head_op.operation_id),
                    eff_ws,
                )?;
                Ok(format!("✓ Codex (DA2): {} — {}", reason_vi, dispatch_msg))
            }

            "no_change_already_satisfied" => {
                if !matches!(
                    head_op.kind,
                    OperationKind::ImplementChange | OperationKind::ReviseImplementation
                ) {
                    return Err(if vi {
                        "Codex trả về NO_CHANGE nhưng bước hiện tại không phải bước Thực thi/Sửa đổi.".into()
                    } else {
                        "Codex returned no_change_already_satisfied on a non-Implement/Revise operation.".into()
                    });
                }
                let summary = if auto_triggered {
                    format!(
                        "[DA2 SDO17 · Tự động xác nhận tệp hiện có đạt yêu cầu] {}",
                        reason_vi
                    )
                } else {
                    format!("[DA2 SDO17 · Giữ tệp hiện có đã đạt yêu cầu] {}", reason_vi)
                };
                self.post_codex_da2_audit_card(
                    &task.task_id,
                    if auto_triggered {
                        "Auto SDO17 No-Change Target Verified"
                    } else {
                        "SDO17 No-Change Target Verified"
                    },
                    &format!(
                        "**[DA2 Post-Block Resolution · {}]** ↷ Xác nhận tệp mục tiêu trên đĩa đã thỏa mãn yêu cầu (`SDO17`) -> Chuyển sang Kiểm chứng Độc lập\n- Tệp mục tiêu: `{}`\n- Lý do: {}",
                        task.task_id,
                        task.target_paths.join(", "),
                        reason_vi
                    ),
                );
                self.complete_halted_implement_step_as_no_change(
                    &task.task_id,
                    &head_op.operation_id,
                    ApprovalActor::CodexBoundedMediation,
                    &summary,
                    workspace,
                )
            }

            _ => {
                let note = format!("[DA2 Đánh giá] {}", reason_vi);
                let (op_rec, task_rec, ctrl_rec) = {
                    let mut g = self.inner.lock().unwrap();
                    let now = Utc::now().to_rfc3339();
                    // Drop synthetic zero_change_gate records once DA2 has produced an honest DA3 diagnostic reason
                    if let Some(list) = g.snapshot.blocked_tool_requests.get_mut(&head_op.operation_id) {
                        list.retain(|r| {
                            r.action_class != "zero_change_gate"
                                && !r.tool_label.eq_ignore_ascii_case("zero_change_gate")
                        });
                        if list.is_empty() {
                            g.snapshot.blocked_tool_requests.remove(&head_op.operation_id);
                        }
                    }
                    let op_rec = {
                        let op = g
                            .orchestration
                            .operation_mut(&head_op.operation_id)
                            .unwrap();
                        op.blocker_reason = note.clone();
                        op.updated_at = now.clone();
                        op.clone()
                    };
                    let task_rec = g.orchestration.task_mut(&task.task_id).map(|t| {
                        t.blocker_reason = note.clone();
                        t.updated_at = now.clone();
                        t.clone()
                    });
                    g.orchestration.control.last_feedback = note.clone();
                    g.orchestration.control.updated_at = now.clone();
                    g.snapshot.codex_mediating_permission = false;
                    g.snapshot.auto_transition_in_flight = false;
                    g.snapshot.codex_mediating_banner_text.clear();
                    let ctrl = g.orchestration.control.clone();
                    g.sync_orchestration_snapshot();
                    (op_rec, task_rec, ctrl)
                };
                if let Some(mut pg) = postblock_guard.take() {
                    let _ = pg.0.take();
                }
                let _ = self.store.upsert_orchestration_operation(&op_rec);
                if let Some(ref tr) = task_rec {
                    let _ = self.store.upsert_orchestrated_task(tr);
                }
                let _ = self.store.save_orchestration_control(&ctrl_rec);
                let (cp_saved, prop_saved) = {
                    let diag = crate::orchestration::v31_hardening::diagnose_blocker_structured(
                        &reason_vi,
                        false,
                        false,
                        false,
                        false,
                        false,
                        false,
                        false,
                    );
                    let mut g = self.inner.lock().unwrap();
                    let pair = v31_ops::v31_record_step_blocker_checkpoint_locked(
                        &mut g,
                        &task.task_id,
                        &head_op.operation_id,
                        head_op.kind,
                        &diag,
                        "",
                        &reason_vi,
                        diag.deterministic_stop,
                    );
                    g.sync_orchestration_snapshot();
                    pair
                };
                let _ = self.store.upsert_v31_blocker_checkpoint(&cp_saved);
                let _ = self.store.v31_upsert_codex_proposal(&prop_saved);
                self.post_codex_da2_audit_card(
                    &task.task_id,
                    "Escalated to Product Authority (DA3)",
                    &format!(
                        "**[DA2 Post-Block Resolution · {}]** ⚠ Đề xuất Người dùng (`DA3`) quyết định trên `{}`\n- Ghi chú: {}",
                        task.task_id,
                        head_op.operation_id,
                        reason_vi
                    ),
                );
                self.emit();
                Ok(note)
            }
        }
    }
}

/// Extracts the first valid JSON object from a Markdown response (supporting ```json fences or bare `{ ... }`).
pub(crate) fn extract_json_object_from_markdown(text: &str) -> Option<Value> {
    let trimmed = text.trim();
    if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(trimmed) {
        return Some(Value::Object(map));
    }
    // Prefer fenced ```json ... ``` blocks first if present
    if let Some(fence_idx) = trimmed.find("```") {
        let after = &trimmed[fence_idx + 3..];
        if let Some(nl) = after.find('\n') {
            let body = &after[nl + 1..];
            if let Some(end_fence) = body.find("```") {
                let candidate = body[..end_fence].trim();
                if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(candidate) {
                    return Some(Value::Object(map));
                }
            }
        }
    }
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    if end <= start {
        return None;
    }
    match serde_json::from_str::<Value>(&trimmed[start..=end]) {
        Ok(Value::Object(map)) => Some(Value::Object(map)),
        _ => None,
    }
}

fn truncate_utf8_safe(input: &str, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...(truncated)", &input[..end])
}

#[allow(dead_code)]
pub const MAX_EVIDENCE_SUMMARY_BYTES: usize = DEFAULT_EVIDENCE_HANDOVER_MAX_BYTES;

/// Returns `true` when `key` refers to a strictly non-overridable mandatory architectural or security invariant (`Stage 3.10 §2.B / §3.2.5`).
pub fn is_locked_invariant_setting_key(key: &str) -> bool {
    let norm = key.trim().to_ascii_lowercase().replace('-', "_");
    matches!(
        norm.as_str(),
        "single_writer_concurrency"
            | "independent_verifier_sod"
            | "codex_final_review_mandatory"
            | "workspace_path_containment"
            | "operational_rule_file_isolation"
            | "allow_always_permissions"
            | "blind_crash_auto_replay"
            | "fixed_five_agent_roster"
            | "max_active_writers"
            | "codex_model_fallback"
            | "blind_first_verification"
            | "da4_hard_prohibitions"
            | "mobile_paired_devices_json"
            | "mobile_bind_all_interfaces"
    )
}

/// Smart multi-section `3,600`-byte default structured evidence handover builder (`Stage 3.9 §2.1.1`).
/// Delegates to `build_structured_operation_evidence_summary_with_cap(..., MAX_EVIDENCE_SUMMARY_BYTES)`.
#[allow(dead_code)]
pub fn build_structured_operation_evidence_summary(
    final_body: &str,
    op_id: &str,
    end_kind: TurnEndKind,
) -> String {
    build_structured_operation_evidence_summary_with_cap(
        final_body,
        op_id,
        end_kind,
        MAX_EVIDENCE_SUMMARY_BYTES,
    )
}

/// Smart multi-section structured evidence handover builder with durable user-configurable byte cap (`Stage 3.10 §3.2.1`):
/// - Clamps `max_bytes` into `600 ..= 24,000` bytes.
/// - Preserves full normalized multi-line Markdown up to `cap` bytes (`\r\n` -> `\n`, collapses 3+ blank lines to `\n\n`).
/// - When `normalized.len() > cap`, dynamically scales `head_cap = (cap * 62) / 100` and `tail_cap = (cap * 31) / 100`
///   on newline/UTF-8 boundaries + omitted middle `#`..`####` / numbered section heading index, guaranteeing final
///   conclusions and any trailing `VERDICT: ...` line remain 100% intact.
pub fn build_structured_operation_evidence_summary_with_cap(
    final_body: &str,
    op_id: &str,
    end_kind: TurnEndKind,
    max_bytes: usize,
) -> String {
    let cap = clamp_evidence_handover_bytes(max_bytes);
    let trimmed = final_body.trim();
    if trimmed.is_empty() {
        return format!("{} ended with {:?}.", op_id, end_kind);
    }

    // Normalize `\r\n` -> `\n` and collapse 3+ consecutive blank lines into `\n\n`
    let lf = trimmed.replace("\r\n", "\n").replace('\r', "\n");
    let mut normalized = String::with_capacity(lf.len());
    let mut consecutive_blank = 0usize;
    for (idx, line) in lf.split('\n').enumerate() {
        let is_blank = line.trim().is_empty();
        if is_blank {
            consecutive_blank += 1;
            if consecutive_blank >= 2 {
                continue;
            }
        } else {
            consecutive_blank = 0;
        }
        if idx > 0 && !normalized.is_empty() {
            normalized.push('\n');
        }
        normalized.push_str(line.trim_end());
    }
    let normalized = normalized.trim().to_string();

    if normalized.len() <= cap {
        return normalized;
    }

    // Dynamically scaled Head (~62%) and Tail (~31%) on clean UTF-8 + preferred newline boundaries
    let head_cap = ((cap * 62) / 100).max(240);
    let tail_cap = ((cap * 31) / 100).max(160);
    let min_head_nl = (head_cap * 53) / 100;
    let min_tail_keep = (tail_cap * 43) / 100;

    let mut head_end = head_cap.min(normalized.len());
    while head_end > 0 && !normalized.is_char_boundary(head_end) {
        head_end -= 1;
    }
    if let Some(nl) = normalized[..head_end].rfind('\n') {
        if nl >= min_head_nl {
            head_end = nl;
        }
    }

    let min_tail_start = normalized.len().saturating_sub(tail_cap).max(head_end);
    let mut tail_start = min_tail_start;
    while tail_start < normalized.len() && !normalized.is_char_boundary(tail_start) {
        tail_start += 1;
    }
    if let Some(rel_nl) = normalized[tail_start..].find('\n') {
        let cand = tail_start + rel_nl + 1;
        if normalized.len().saturating_sub(cand) >= min_tail_keep && cand < normalized.len() {
            tail_start = cand;
        }
    }

    // Extract up to 8 concise section headings (`<= 220` bytes total, scaled down gently for very small caps) from omitted middle slice
    let heading_budget = ((cap * 7) / 100).clamp(60, 220);
    let middle = if tail_start > head_end {
        &normalized[head_end..tail_start]
    } else {
        ""
    };
    let mut headings: Vec<String> = Vec::new();
    let mut total_heading_bytes = 0usize;
    for raw_line in middle.lines() {
        if headings.len() >= 8 {
            break;
        }
        let l = raw_line.trim();
        let is_md_heading = l.starts_with('#');
        let is_bold_numbered = l.starts_with("**")
            && l.trim_start_matches('*')
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit());
        if !is_md_heading && !is_bold_numbered {
            continue;
        }
        let clean_title = l
            .trim_start_matches('#')
            .trim()
            .trim_matches('*')
            .trim();
        if clean_title.is_empty() {
            continue;
        }
        let mut t_end = clean_title.len().min(60);
        while t_end > 0 && !clean_title.is_char_boundary(t_end) {
            t_end -= 1;
        }
        let short_title = clean_title[..t_end].trim().to_string();
        if short_title.is_empty() || headings.contains(&short_title) {
            continue;
        }
        let add_len = short_title.len() + if headings.is_empty() { 0 } else { 3 };
        if total_heading_bytes + add_len > heading_budget {
            break;
        }
        total_heading_bytes += add_len;
        headings.push(short_title);
    }

    let bridge_marker = if !headings.is_empty() {
        format!(
            "\n\n[... Đã lược bớt phần giữa để tối ưu token; các mục có trong báo cáo gốc: {} ...]\n\n",
            headings.join(" | ")
        )
    } else {
        "\n\n[... Middle detail condensed for token efficiency ...]\n\n".to_string()
    };

    let head_slice = normalized[..head_end].trim_end();
    let tail_slice = normalized[tail_start..].trim_start();
    let mut combined = format!("{}{}{}", head_slice, bridge_marker, tail_slice);

    if !combined.to_ascii_uppercase().contains("VERDICT:") {
        if let Some(verdict_line) = normalized
            .lines()
            .rev()
            .map(str::trim)
            .find(|l| l.to_ascii_uppercase().contains("VERDICT:"))
        {
            combined.push('\n');
            combined.push_str(verdict_line);
        }
    }
    combined
}

/// Pure eligibility helper for 1-Click `DA3` Fast-Track Acceptance (`Stage 3.9 Deliverable 3`).
pub fn can_fast_accept_verified_task(snap: &RuntimeSnapshot, task_id: &str) -> bool {
    if task_id.trim().is_empty() {
        return false;
    }
    let Some(task) = snap
        .orchestration
        .tasks
        .iter()
        .find(|t| t.task_id == task_id)
    else {
        return false;
    };
    if matches!(task.state, TaskState::Completed | TaskState::Cancelled) {
        return false;
    }
    if snap.active_operations() > 0
        || snap.orchestration.control.active_execution_op_id.is_some()
        || snap
            .orchestration
            .operations
            .iter()
            .any(|o| o.state.is_in_flight())
    {
        return false;
    }
    let has_unknown_or_hold = snap.orchestration.operations.iter().any(|o| {
        o.state == OperationState::Unknown
            || (o.state == OperationState::Interrupting && !o.stop_confirmed)
    }) || snap.governance.ownerships.iter().any(|own| {
        matches!(
            own.state,
            OwnershipState::UncertainReconciliationRequired | OwnershipState::Suspended
        )
    });
    if has_unknown_or_hold {
        return false;
    }
    let min_passing_ver_seq = snap
        .orchestration
        .operations
        .iter()
        .filter(|o| {
            o.task_id == task_id
                && o.kind == OperationKind::IndependentVerification
                && o.state == OperationState::Completed
                && crate::orchestration::plan::response_requests_revision(&o.evidence_summary)
                    .is_none()
        })
        .map(|o| o.sequence_order)
        .min();
    let Some(min_pass_seq) = min_passing_ver_seq else {
        return false;
    };
    let has_post_ver_revision_loop = (task.reassessment_required && !task.reassessment_completed)
        || snap.orchestration.operations.iter().any(|o| {
            o.task_id == task_id
                && o.sequence_order > min_pass_seq
                && matches!(
                    o.kind,
                    OperationKind::ReviseImplementation
                        | OperationKind::IndependentVerification
                        | OperationKind::TechnicalReview
                )
                && matches!(
                    o.state,
                    OperationState::Created
                        | OperationState::Queued
                        | OperationState::Ready
                        | OperationState::Waiting
                        | OperationState::Blocked
                )
        });
    if !has_post_ver_revision_loop {
        return false;
    }
    // Stage 4B (`AUD-06`): Zero live `std::fs` calls inside `can_fast_accept_verified_task`!
    // Read target readiness directly from `snap.cached_fs.ready_target_task_ids` (populated asynchronously & on task/step mutations).
    if !task.target_paths.is_empty()
        && !snap.cached_fs.ready_target_task_ids.contains(&task.task_id)
    {
        return false;
    }
    true
}

/// Returns `Some(warning_note)` when the latest IndependentVerification for `task_id` still has
/// unpassed test cases (e.g. `94/95`, `VERDICT: REVISE/FAIL`) OR an unresolved scope-expansion
/// blocker (`Pending`/`Approved` unconsumed), so `"Chốt Đạt"` NEVER appears as an all-PASS green button
/// and explicitly states the consequence if DA3 chooses to accept with remaining failures.
pub fn fast_accept_unpassed_cases_warning(snap: &RuntimeSnapshot, task_id: &str) -> Option<String> {
    if task_id.trim().is_empty() {
        return None;
    }
    let has_open_scope_blocker = snap.governance.approvals.iter().any(|a| {
        a.action_kind == "modify_task_target_scope"
            && a.task_id == task_id
            && matches!(
                a.status,
                ApprovalStatus::Pending | ApprovalStatus::Approved
            )
    });
    let latest_ver = snap
        .orchestration
        .operations
        .iter()
        .filter(|o| {
            o.task_id == task_id
                && o.kind == OperationKind::IndependentVerification
                && o.state == OperationState::Completed
        })
        .max_by_key(|o| o.sequence_order);

    let mut score_note: Option<String> = None;
    let mut latest_failed = false;
    if let Some(op) = latest_ver {
        if response_requests_revision(&op.evidence_summary).is_some() {
            latest_failed = true;
        }
        if let Some((passed, total)) = extract_partial_test_score(&op.evidence_summary) {
            latest_failed = true;
            score_note = Some(format!("{}/{}", passed, total));
        }
    }

    if !latest_failed && !has_open_scope_blocker {
        return None;
    }

    let detail = match (score_note, has_open_scope_blocker) {
        (Some(sc), true) => format!(
            "Vẫn còn ca kiểm thử chưa đạt ({}) và đang có yêu cầu mở rộng phạm vi chưa hoàn tất sửa.",
            sc
        ),
        (Some(sc), false) => format!(
            "Lượt kiểm chứng gần nhất vẫn còn ca kiểm thử chưa đạt ({}).",
            sc
        ),
        (None, true) => {
            "Bước đang có yêu cầu mở rộng phạm vi chưa chạy sửa và kiểm chứng lại.".to_string()
        }
        (None, false) => {
            "Lượt kiểm chứng độc lập gần nhất vẫn yêu cầu sửa lại (chưa đạt toàn bộ).".to_string()
        }
    };

    Some(format!(
        "{} Nếu bạn vẫn chọn Chốt Đạt bằng quyền DA3, task sẽ được đóng hoàn tất với ngoại lệ và bỏ qua việc sửa các ca còn lỗi.",
        detail
    ))
}

fn dir_has_non_empty_file_recursive(dir: &Path) -> Result<bool, String> {
    let entries = std::fs::read_dir(dir)
        .map_err(|e| format!("Failed reading directory '{}': {}", dir.display(), e))?;
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|de| de.path()))
        .collect();
    paths.sort();
    for p in paths {
        if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            if name.eq_ignore_ascii_case(".git") || name.eq_ignore_ascii_case("target") {
                continue;
            }
        }
        if p.is_dir() {
            if dir_has_non_empty_file_recursive(&p)? {
                return Ok(true);
            }
        } else if p.is_file() {
            let meta = std::fs::metadata(&p)
                .map_err(|e| format!("Target file '{}' unreadable: {}", p.display(), e))?;
            if meta.len() > 0 {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Sanitizes `target_paths`, checks workspace containment, verifies any existing files/dirs are
/// non-empty, and returns the subset of valid target paths actually present on disk (`>= 1` required).
pub fn verify_no_change_targets_safe_and_present(
    workspace_path: &str,
    target_paths: &[String],
) -> Result<Vec<String>, String> {
    let ws_trim = workspace_path.trim();
    let clean = crate::orchestration::plan::sanitize_workspace_target_paths(target_paths);
    if ws_trim.is_empty() || clean.is_empty() {
        return Err("Workspace path or sanitized target_paths is empty.".into());
    }
    if !crate::governance::paths_within_workspace(ws_trim, &clean) {
        return Err("One or more target_paths lie outside workspace_path.".into());
    }
    let ws = Path::new(ws_trim);
    let mut present = Vec::new();
    for t in &clean {
        let full = if Path::new(t).is_absolute() {
            PathBuf::from(t)
        } else {
            ws.join(t)
        };
        if full.is_file() {
            let meta = std::fs::metadata(&full)
                .map_err(|e| format!("Target file '{}' unreadable: {}", t, e))?;
            if meta.len() == 0 {
                return Err(format!("Target file '{}' exists on disk but is empty (0 bytes).", t));
            }
            present.push(t.clone());
        } else if full.is_dir() && dir_has_non_empty_file_recursive(&full)? {
            present.push(t.clone());
        }
    }
    if present.is_empty() {
        return Err("No valid non-empty target path exists on disk yet.".into());
    }
    Ok(present)
}

/// Deterministically verifies that `target_paths` is non-empty, stays inside `workspace_path`,
/// and EVERY target path exists on disk and has non-zero byte content (`Stage 3.6 §2.3.3 SDO17`).
pub fn verify_all_target_files_exist_non_empty(
    workspace_path: &str,
    target_paths: &[String],
) -> Result<(), String> {
    let ws_trim = workspace_path.trim();
    if ws_trim.is_empty() || target_paths.is_empty() {
        return Err("Workspace path or target_paths is empty.".into());
    }
    if !crate::governance::paths_within_workspace(ws_trim, target_paths) {
        return Err("One or more target_paths lie outside workspace_path.".into());
    }
    let ws = Path::new(ws_trim);
    for raw in target_paths {
        let t = raw.trim();
        if t.is_empty() {
            return Err("Empty target path entry.".into());
        }
        let full = if Path::new(t).is_absolute() {
            PathBuf::from(t)
        } else {
            ws.join(t)
        };
        if full.is_file() {
            let meta = std::fs::metadata(&full)
                .map_err(|e| format!("Target file '{}' unreadable: {}", t, e))?;
            if meta.len() == 0 {
                return Err(format!("Target file '{}' exists on disk but is empty (0 bytes).", t));
            }
        } else if full.is_dir() {
            let has_real_file = dir_has_non_empty_file_recursive(&full)?;
            if !has_real_file {
                return Err(format!(
                    "Target directory '{}' contains no non-empty files on disk.",
                    t
                ));
            }
        } else {
            return Err(format!("Target path '{}' does not exist on disk yet.", t));
        }
    }
    Ok(())
}

fn inspect_target_files_on_disk_for_da2(
    workspace_path: &str,
    target_paths: &[String],
) -> Vec<Value> {
    let ws = Path::new(workspace_path.trim());
    let mut out = Vec::new();
    if !ws.exists() {
        return out;
    }
    for raw in target_paths {
        let t = raw.trim();
        if t.is_empty() || !crate::governance::paths_within_workspace(workspace_path, &[t.to_string()]) || is_protected_da4_path(t) {
            continue;
        }
        let full = if Path::new(t).is_absolute() {
            PathBuf::from(t)
        } else {
            ws.join(t)
        };
        if full.is_file() {
            match std::fs::read(&full) {
                Ok(bytes) => {
                    let sha = sha256_bytes(&bytes);
                    let text = String::from_utf8_lossy(&bytes);
                    let line_count = text.lines().count();
                    let preview = truncate_utf8_safe(&text, 4096);
                    out.push(serde_json::json!({
                        "path": t,
                        "exists": true,
                        "bytes": bytes.len(),
                        "lines": line_count,
                        "sha256": sha,
                        "preview_4kb": preview,
                    }));
                }
                Err(e) => {
                    out.push(serde_json::json!({
                        "path": t,
                        "exists": true,
                        "error": e.to_string(),
                    }));
                }
            }
        } else {
            out.push(serde_json::json!({
                "path": t,
                "exists": full.exists(),
                "is_dir": full.is_dir(),
            }));
        }
    }
    out
}

fn is_stale_session_connect_error(err: &ConnectError) -> bool {
    if matches!(err, ConnectError::SessionUnavailable(_)) {
        return true;
    }
    let low = err.message().to_ascii_lowercase();
    low.contains("not found")
        || low.contains("no such session")
        || low.contains("session unavailable")
        || low.contains("thread not found")
        || low.contains("does not exist")
        || low.contains("invalid session")
        || low.contains("missing session")
}

fn apply_connect_error(
    inner: &Arc<TrackedRuntimeMutex>,
    slot_id: SlotId,
    epoch: u64,
    err: ConnectError,
) -> Option<RuntimeSnapshot> {
    let mut g = inner.lock().unwrap();
    if g.connect_epoch.get(&slot_id).copied().unwrap_or(0) != epoch {
        return None;
    }
    let state = err.to_connection_state();
    let msg = err.message().to_string();
    let s = g.snapshot.slot_mut(slot_id);
    s.connection_state = state;
    s.active_session_id.clear();
    s.error = Some(msg.clone());
    g.push_event("SLOT-ERR", slot_id.display_name(), msg, state.as_label());
    Some(g.snapshot.clone())
}

pub fn short_id(id: &str) -> String {
    let trimmed = id.trim();
    if trimmed.len() <= 14 {
        trimmed.to_string()
    } else {
        format!("{}…{}", &trimmed[..8], &trimmed[trimmed.len() - 4..])
    }
}

pub fn slot_model_badge(slot: &AgentSlotRuntimeView) -> String {
    let raw = slot
        .observed_model
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(slot.requested_model.as_str())
        .trim();
    match raw {
        "" => match slot.provider {
            ProviderKind::Codex => "Codex".to_string(),
            ProviderKind::Agy => slot.slot_id.display_name().to_string(),
        },
        "gemini-4-hydrogen" => "Gemini 4 Hydrogen".to_string(),
        "gemini-4-neon" => "Gemini 4 Neon".to_string(),
        "gemini-4-carbon" => "Gemini 4 Carbon".to_string(),
        other => other.to_string(),
    }
}

fn is_placeholder_session_title(title: &str) -> bool {
    let t = title.trim();
    t.is_empty()
        || t.starts_with("AGY Session ")
        || t.starts_with("Codex Thread ")
        || t.starts_with("Untitled (")
}

/// Builds `(slot_tag, initial_title)` when creating a brand-new session (`+ Tạo phiên mới`, `Stage 3.4 §2.2.2`).
pub fn build_new_session_slot_label(
    slot_id: SlotId,
    project_short_name: &str,
    local_stamp: &str,
) -> (String, String) {
    let proj = if project_short_name.trim().is_empty() {
        "Workspace"
    } else {
        project_short_name.trim()
    };
    match slot_id {
        SlotId::Codex => (
            "[Codex]".to_string(),
            format!("[Codex · Sol] {} · {}", proj, local_stamp),
        ),
        SlotId::Hydrogen => (
            "[Hydrogen]".to_string(),
            format!("[Hydrogen · Gemini 4] {} · {}", proj, local_stamp),
        ),
        SlotId::Neon => (
            "[Neon]".to_string(),
            format!("[Neon · Gemini 4] {} · {}", proj, local_stamp),
        ),
        SlotId::Carbon => (
            "[Carbon]".to_string(),
            format!("[Carbon · Gemini 4] {} · {}", proj, local_stamp),
        ),
        SlotId::Flexible => (
            "[Flex]".to_string(),
            format!("[Flex · AGY] {} · {}", proj, local_stamp),
        ),
        SlotId::Agent6 => (
            "[Helium]".to_string(),
            format!("[Helium · Khảo sát] {} · {}", proj, local_stamp),
        ),
        SlotId::NeonOrchestrator => (
            "[Neon Orch]".to_string(),
            format!("[Neon Orchestrator · Phục hồi] {} · {}", proj, local_stamp),
        ),
        SlotId::CarbonOrchestrator => (
            "[Carbon Orch]".to_string(),
            format!("[Carbon Orchestrator · Kiểm chứng] {} · {}", proj, local_stamp),
        ),
    }
}

/// Formats a session title combining native topic discovery with Bridge V2's durable `SessionLabelRecord` (`Stage 3.4 §2.2.3`):
/// - Before first prompt (`raw_native_title` is empty/placeholder): returns `lbl.initial_title`
///   (e.g. `"[Neon · Gemini 4] auto-vidisub · 13/12 17:20"`).
/// - Once native runtime assigns a real conversation topic (not equal to `lbl.initial_title`):
///   returns `"[Neon] <Native Topic>"` (or `nt` as-is if `nt` already starts with `'['`).
/// - Unlabeled existing sessions keep their native title or `"Untitled (<short_id>)"`.
pub fn format_session_title_with_label(
    raw_native_title: Option<&str>,
    session_id: &str,
    label: Option<&SessionLabelRecord>,
) -> String {
    let native_clean = raw_native_title
        .map(str::trim)
        .filter(|t| !t.is_empty() && !is_placeholder_session_title(t))
        .filter(|t| {
            label
                .map(|lbl| *t != lbl.initial_title.as_str())
                .unwrap_or(true)
        });
    match (native_clean, label) {
        (None, Some(lbl)) if !lbl.initial_title.trim().is_empty() => lbl.initial_title.clone(),
        (Some(nt), Some(lbl)) => {
            if nt.starts_with('[') || lbl.slot_tag.trim().is_empty() {
                nt.to_string()
            } else {
                format!("{} {}", lbl.slot_tag.trim(), nt)
            }
        }
        (Some(nt), None) => nt.to_string(),
        _ => format!("Untitled ({})", short_id(session_id)),
    }
}

fn should_upgrade_slot_session_title(
    current_title: &str,
    label: Option<&SessionLabelRecord>,
) -> bool {
    is_placeholder_session_title(current_title)
        || label.is_some_and(|lbl| current_title.trim() == lbl.initial_title.trim())
}

fn active_project_short_name(snap: &RuntimeSnapshot, fallback_cwd: &str) -> String {
    if let Some(proj) = snap
        .registered_projects
        .iter()
        .find(|p| p.is_selected)
        .or_else(|| snap.registered_projects.first())
    {
        if !proj.name.trim().is_empty() {
            return proj.name.trim().to_string();
        }
    }
    Path::new(fallback_cwd)
        .file_name()
        .and_then(|s| s.to_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Workspace")
        .to_string()
}

fn upsert_newly_created_discovered_session(
    discovered: &mut Vec<SessionSummary>,
    session_id: &str,
    initial_title: &str,
    cwd: &str,
) {
    if let Some(existing) = discovered.iter_mut().find(|s| s.id == session_id) {
        if existing
            .name
            .as_deref()
            .map(is_placeholder_session_title)
            .unwrap_or(true)
        {
            existing.name = Some(initial_title.to_string());
        }
        existing.updated_at = Some("Just now".to_string());
    } else {
        discovered.insert(
            0,
            SessionSummary {
                id: session_id.to_string(),
                name: Some(initial_title.to_string()),
                cwd: Some(cwd.to_string()),
                status: "idle".to_string(),
                availability: SessionAvailability::Available,
                archived: false,
                model: None,
                effort: None,
                available_efforts: vec![],
                updated_at: Some("Just now".to_string()),
                updated_unix: Utc::now().timestamp(),
                source: Some("bridge-new".to_string()),
                busy_in_other_client: false,
                warning: None,
            },
        );
    }
}

/// Parses an RFC3339 timestamp string or numeric Unix seconds/milliseconds string into epoch milliseconds (`Stage 3.5 §2.1`).
/// Returns `0` when empty or unparseable (e.g. legacy native history items without per-item timestamps).
pub fn parse_rfc3339_or_unix_ms(raw: &str) -> i64 {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return 0;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return dt.timestamp_millis();
    }
    if let Ok(n) = trimmed.parse::<i64>() {
        if n <= 0 {
            return 0;
        }
        // Distinguish Unix seconds (< 10^11) vs epoch milliseconds (>= 10^11)
        if n < 100_000_000_000 {
            return n.saturating_mul(1_000);
        }
        return n;
    }
    0
}

fn epoch_ms_to_rfc3339(epoch_ms: i64) -> String {
    Utc.timestamp_millis_opt(epoch_ms)
        .single()
        .unwrap_or_else(Utc::now)
        .to_rfc3339()
}

fn live_message_from_persisted(
    id: u64,
    slot_id: SlotId,
    default_model_badge: &str,
    rec: PersistedMessageRecord,
) -> LiveMessage {
    let created_at_ms = parse_rfc3339_or_unix_ms(&rec.created_at);
    let sender_kind = match rec.role.as_str() {
        "you" => "you".to_string(),
        "error" => "error".to_string(),
        "bridge" => "bridge".to_string(),
        _ => "agent".to_string(),
    };
    let effective_slot = if rec.slot_id.trim().is_empty() {
        slot_id.id_str().to_string()
    } else {
        rec.slot_id
    };
    let author = if sender_kind == "you" {
        if rec.author.trim().is_empty() {
            "You (Product Authority)".to_string()
        } else {
            rec.author
        }
    } else if rec.author.trim().is_empty() || rec.author == "AGY" || rec.author == "AGY (History)" {
        slot_id.display_name().to_string()
    } else {
        rec.author
    };
    LiveMessage {
        id,
        message_uid: rec.message_uid,
        native_turn_id: rec.native_turn_id,
        native_item_id: rec.native_item_id,
        slot_id: effective_slot,
        sender_kind: sender_kind.clone(),
        author,
        model_badge: if sender_kind == "agent" {
            default_model_badge.to_string()
        } else {
            String::new()
        },
        meta: rec.meta,
        body: rec.content_md,
        provenance: rec.provenance,
        status: rec.status,
        status_text: String::new(),
        streaming: false,
        seq_order: rec.seq_order,
        created_at_ms,
    }
}

/// Deterministic deduplicating reconciliation of native historical messages with Bridge-local messages.
/// - Matches exact `native_item_id` or `message_uid` first.
/// - Matches by `(native_turn_id, sender_kind)` when native turn IDs are non-synthetic.
/// - For replay streams without turn IDs (e.g. AGY `session/load`), performs ordered one-to-one
///   matching against existing messages so distinct repeated identical prompts (e.g. "hello" twice)
///   are NEVER falsely collapsed into one message, while already-persisted local messages are NOT duplicated.
fn reconcile_history_messages(
    slot_id: SlotId,
    provider: &str,
    session_id: &str,
    model_badge: &str,
    existing: Vec<LiveMessage>,
    native_items: Vec<HistoryMessage>,
    prepend: bool,
    next_id: &mut u64,
) -> (Vec<LiveMessage>, Vec<PersistedMessageRecord>) {
    let mut consumed = vec![false; existing.len()];
    let mut local_scan_idx: usize = 0;
    let mut native_resolved: Vec<LiveMessage> = Vec::with_capacity(native_items.len());
    let mut to_persist: Vec<PersistedMessageRecord> = Vec::with_capacity(native_items.len());

    let min_existing_seq = existing.iter().map(|m| m.seq_order).min().unwrap_or(10_000);
    let base_seq = if prepend {
        min_existing_seq - ((native_items.len() as i64 + 1) * 10)
    } else {
        10
    };
    let now_str = Utc::now().to_rfc3339();

    for (idx, hm) in native_items.into_iter().enumerate() {
        let norm_body = hm.body.trim();
        let is_machine_prompt = hm.sender_kind == "you"
            && crate::mobile_sync::dto::is_internal_bridge_machine_prompt("", "", norm_body);
        let norm_role = if is_machine_prompt {
            "bridge"
        } else if hm.sender_kind == "you" {
            "you"
        } else {
            "agent"
        };
        let norm_clean_user = if norm_role == "you" {
            crate::mobile_sync::dto::clean_visible_user_message_body(norm_body)
        } else {
            String::new()
        };
        let uid = if !hm.native_item_id.is_empty() {
            format!("nat:{}:{}:{}", provider, session_id, hm.native_item_id)
        } else {
            format!("nat:{}:{}:{}:{}", provider, session_id, hm.native_turn_id, idx)
        };

        // 1. Exact native_item_id or message_uid match
        let mut matched_idx: Option<usize> = existing.iter().enumerate().position(|(i, m)| {
            !consumed[i]
                && (m.message_uid == uid
                    || (!hm.native_item_id.is_empty() && m.native_item_id == hm.native_item_id))
        });

        // 2. Non-synthetic native_turn_id + role match
        if matched_idx.is_none()
            && !hm.native_turn_id.is_empty()
            && !hm.native_turn_id.starts_with("agy-load:")
        {
            matched_idx = existing.iter().enumerate().position(|(i, m)| {
                !consumed[i] && m.native_turn_id == hm.native_turn_id && m.sender_kind == norm_role
            });
        }

        // 3. Ordered one-to-one role + normalized body match against bridge_local records
        if matched_idx.is_none() {
            for i in local_scan_idx..existing.len() {
                if consumed[i] {
                    continue;
                }
                let m = &existing[i];
                let body_matches = m.body.trim() == norm_body
                    || (norm_role == "you"
                        && m.sender_kind == "you"
                        && crate::mobile_sync::dto::clean_visible_user_message_body(&m.body)
                            == norm_clean_user);
                if m.sender_kind == norm_role && body_matches {
                    matched_idx = Some(i);
                    local_scan_idx = i + 1;
                    break;
                }
            }
        }

        let seq_order = if let Some(mi) = matched_idx {
            consumed[mi] = true;
            existing[mi].seq_order
        } else {
            base_seq + (idx as i64 * 10)
        };

        let existing_meta = matched_idx
            .map(|mi| existing[mi].meta.clone())
            .filter(|m| !m.is_empty());
        let meta = existing_meta.unwrap_or_else(|| {
            if let Some(ts) = hm.timestamp.as_deref().filter(|s| !s.is_empty()) {
                format!("Native History · {}", ts)
            } else {
                "Native History".to_string()
            }
        });
        let author = if norm_role == "bridge" {
            "Bridge Orchestrator".to_string()
        } else if norm_role == "you" {
            "You (Product Authority)".to_string()
        } else {
            slot_id.display_name().to_string()
        };
        let preserved_uid = matched_idx
            .map(|mi| existing[mi].message_uid.clone())
            .unwrap_or(uid);

        let id = matched_idx.map(|mi| existing[mi].id).unwrap_or_else(|| {
            let v = *next_id;
            *next_id += 1;
            v
        });
        let created_at_ms = matched_idx
            .map(|mi| existing[mi].created_at_ms)
            .filter(|&ms| ms > 0)
            .unwrap_or_else(|| {
                hm.timestamp
                    .as_deref()
                    .map(parse_rfc3339_or_unix_ms)
                    .unwrap_or(0)
            });
        let preserved_provenance = matched_idx
            .filter(|&mi| existing[mi].created_at_ms > 0)
            .map(|mi| existing[mi].provenance.trim())
            .filter(|p| !p.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| "native".to_string());
        let persisted_created_at = if created_at_ms > 0 {
            epoch_ms_to_rfc3339(created_at_ms)
        } else {
            now_str.clone()
        };

        let msg = LiveMessage {
            id,
            message_uid: preserved_uid.clone(),
            native_turn_id: hm.native_turn_id.clone(),
            native_item_id: hm.native_item_id.clone(),
            slot_id: slot_id.id_str().to_string(),
            sender_kind: norm_role.to_string(),
            author: author.clone(),
            model_badge: if norm_role == "agent" {
                model_badge.to_string()
            } else {
                String::new()
            },
            meta: meta.clone(),
            body: hm.body.clone(),
            provenance: preserved_provenance.clone(),
            status: "completed".to_string(),
            status_text: String::new(),
            streaming: false,
            seq_order,
            created_at_ms,
        };

        to_persist.push(PersistedMessageRecord {
            provider: provider.to_string(),
            native_session_id: session_id.to_string(),
            slot_id: slot_id.id_str().to_string(),
            message_uid: preserved_uid,
            native_turn_id: hm.native_turn_id,
            native_item_id: hm.native_item_id,
            operation_id: String::new(),
            role: norm_role.to_string(),
            author,
            meta,
            content_md: hm.body,
            seq_order,
            status: "completed".to_string(),
            provenance: preserved_provenance,
            created_at: persisted_created_at,
        });

        native_resolved.push(msg);
    }

    let remaining: Vec<LiveMessage> = existing
        .into_iter()
        .enumerate()
        .filter_map(|(i, m)| if !consumed[i] { Some(m) } else { None })
        .collect();

    let mut merged = Vec::with_capacity(native_resolved.len() + remaining.len());
    if prepend {
        merged.extend(native_resolved);
        merged.extend(remaining);
    } else {
        // Initial live page load (`prepend == false`): keep only non-native local/unsynced records
        // after `native_resolved`, rather than appending older cached native pages AFTER newer turns
        // (which would invert chronological order and prevent `Load Older Messages` from growing the list).
        // Older native records remain preserved in SQLite and reload cleanly via `Load Older Messages`.
        merged.extend(native_resolved);
        merged.extend(remaining.into_iter().filter(|m| m.provenance != "native"));
    }

    (merged, to_persist)
}

fn resolve_safe_cwd(workspace: &str) -> String {
    if !workspace.trim().is_empty() && Path::new(workspace).exists() {
        workspace.to_string()
    } else {
        std::env::current_dir()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|_| ".".to_string())
    }
}

#[cfg(test)]
fn normalize_rel_git_path(p: &str) -> String {
    let mut s = p.trim().replace('\\', "/");
    while let Some(rest) = s.strip_prefix("./") {
        s = rest.to_string();
    }
    while s.ends_with('/') {
        s.pop();
    }
    s.to_ascii_lowercase()
}

#[cfg(test)]
fn git_rel_path_matches_targets(staged_rel: &str, target_paths: &[String]) -> bool {
    let norm_staged = normalize_rel_git_path(staged_rel);
    if norm_staged.is_empty() {
        return false;
    }
    target_paths.iter().any(|tp| {
        let norm_tp = normalize_rel_git_path(tp);
        !norm_tp.is_empty()
            && (norm_staged == norm_tp || norm_staged.starts_with(&format!("{}/", norm_tp)))
    })
}

#[cfg(test)]
fn run_git_local(workspace_path: &str, args: &[&str]) -> Result<String, String> {
    if let Some(first) = args.first().copied() {
        if matches!(
            first,
            "push" | "pull" | "fetch" | "clean" | "rebase" | "merge" | "checkout"
        ) {
            return Err(format!(
                "Prohibited Git subcommand '{}' blocked by Bridge V2 VCP handler (DEC-068).",
                first
            ));
        }
    }
    let mut cmd = std::process::Command::new("git");
    cmd.current_dir(workspace_path).args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let out = cmd
        .output()
        .map_err(|e| format!("Failed invoking local git {:?}: {}", args, e))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
        return Err(format!(
            "Local git {:?} failed: {}",
            args,
            if !stderr.is_empty() { stderr } else { stdout }
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Agent6Caller {
    #[cfg(test)]
    UserDirect,
    CodexSupervisor,
    #[cfg(test)]
    WorkflowSlot(SlotId),
}

pub fn validate_agent6_caller(caller: Agent6Caller) -> Result<(), String> {
    match caller {
        #[cfg(test)]
        Agent6Caller::UserDirect => Ok(()),
        Agent6Caller::CodexSupervisor => Ok(()),
        #[cfg(test)]
        Agent6Caller::WorkflowSlot(slot_id) => Err(format!(
            "Bị chặn: '{}' không được phép gọi Agent 6. Chỉ User hoặc Codex mới được gọi Agent 6.",
            slot_id.display_name()
        )),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum CodexPermissionKind {
    ReadWorkspace {
        workspace_path: String,
        target_paths: Vec<String>,
        allow_cross_workspace: bool,
    },
    ModifyTaskTargetScope {
        task_id: String,
        add_paths: Vec<String>,
        remove_paths: Vec<String>,
    },
    WriteWorkspaceSource {
        workspace_path: String,
        target_paths: Vec<String>,
        allow_cross_workspace: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct CodexPermissionRequest {
    pub request_id: String,
    pub requesting_slot: SlotId,
    pub target_slot: SlotId,
    pub task_id: String,
    pub approval_id: String,
    pub reason: String,
    pub kind: CodexPermissionKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexPermissionExecutionResult {
    pub summary: String,
    pub updated_target_paths: Vec<String>,
    pub approval_id: String,
}

fn path_matches_approved_prefixes(
    workspace_path: &str,
    requested_paths: &[String],
    conditions: &[ApprovalCondition],
) -> bool {
    let prefixes: Vec<String> = conditions
        .iter()
        .flat_map(|c| c.allowed_path_prefixes.iter().cloned())
        .collect();
    if prefixes.is_empty() {
        return false;
    }
    let norm_ws = crate::governance::normalize_workspace_path_canonical(workspace_path);
    crate::governance::paths_match_prefixes(workspace_path, &norm_ws, requested_paths, &prefixes)
}

impl RuntimeManager {
    /// Test-only helper verifying Agent 6 direct caller policy (Section 11 removes direct user
    /// subagent-call paths from production runtime; Codex internal orchestration remains separate).
    #[cfg(test)]
    pub fn dispatch_agent6_ad_hoc_turn(
        &self,
        caller: Agent6Caller,
        prompt: String,
        workspace: &str,
    ) -> Result<(), String> {
        validate_agent6_caller(caller)?;
        let clean = prompt.trim();
        if clean.is_empty() {
            return Err("Nội dung gửi cho Agent 6 không được để trống.".into());
        }
        {
            let mut g = self.inner.lock().unwrap();
            let caller_tag = match caller {
                Agent6Caller::UserDirect => "User".to_string(),
                Agent6Caller::CodexSupervisor => "Codex".to_string(),
                Agent6Caller::WorkflowSlot(s) => s.display_name().to_string(),
            };
            let s6 = g.snapshot.slot_mut(SlotId::Agent6);
            s6.current_assignment = format!("Ad-hoc ({})", caller_tag);
            g.push_event(
                "AGENT6-CALL",
                "Agent 6",
                format!("{} dispatched ad-hoc turn to Agent 6 (read-only Hydrogen helper outside workflow).", caller_tag),
                "Active",
            );
        }
        self.send_message(SlotId::Agent6, clean.to_string(), workspace)
    }

    /// Creates a pending DA3 Product Authority approval request submitted structurally by Codex -> Bridge.
    #[cfg(test)]
    pub fn request_codex_bridge_permission(
        &self,
        req: &CodexPermissionRequest,
        workspace: &str,
    ) -> Result<ApprovalRecord, String> {
        if req.requesting_slot != SlotId::Codex {
            return Err(format!(
                "Bị chặn: Chỉ Codex mới được gửi yêu cầu quyền tới Bridge (nhận '{}').",
                req.requesting_slot.display_name()
            ));
        }
        if !req.target_slot.is_workflow_slot() && req.target_slot == SlotId::Agent6 {
            validate_agent6_caller(Agent6Caller::CodexSupervisor)?;
        }

        let (action_kind, target_ws_opt, combined_paths, task_id) = match &req.kind {
            CodexPermissionKind::ReadWorkspace {
                workspace_path,
                target_paths,
                ..
            } => (
                "read_workspace",
                Some(workspace_path.clone()),
                target_paths.clone(),
                req.task_id.clone(),
            ),
            CodexPermissionKind::ModifyTaskTargetScope {
                task_id,
                add_paths,
                remove_paths,
            } => {
                let mut union_paths = add_paths.clone();
                for rp in remove_paths {
                    if !union_paths.contains(rp) {
                        union_paths.push(rp.clone());
                    }
                }
                (
                    "modify_task_target_scope",
                    None,
                    union_paths,
                    task_id.clone(),
                )
            }
            CodexPermissionKind::WriteWorkspaceSource {
                workspace_path,
                target_paths,
                allow_cross_workspace,
            } => (
                if *allow_cross_workspace {
                    "scoped_cross_workspace_write"
                } else {
                    "write_workspace_source"
                },
                Some(workspace_path.clone()),
                target_paths.clone(),
                req.task_id.clone(),
            ),
        };

        let mut g = self.inner.lock().unwrap();
        let target_ws = match target_ws_opt {
            Some(ws_str) => ws_str,
            None => g
                .orchestration
                .task(task_id.trim())
                .map(|t| t.workspace_path.clone())
                .unwrap_or_else(|| workspace.to_string()),
        };
        let proj_id = g
            .snapshot
            .registered_projects
            .iter()
            .find(|p| p.is_selected)
            .or_else(|| g.snapshot.registered_projects.first())
            .map(|p| p.project_id.clone())
            .unwrap_or_else(|| "bridge-v2".into());
        let session_gen = g.snapshot.slot(req.target_slot).session_generation;
        let cond = ApprovalCondition {
            condition_id: format!("cond-{}", &Uuid::new_v4().to_string()[..8]),
            description: if req.reason.trim().is_empty() {
                format!("Codex->Bridge permission: {}", action_kind)
            } else {
                req.reason.trim().to_string()
            },
            allowed_path_prefixes: combined_paths,
            requires_independent_verification: false,
            satisfied: true,
        };
        let target_slot_for_record = match &req.kind {
            CodexPermissionKind::ModifyTaskTargetScope { .. } => SlotId::Codex,
            _ => req.target_slot,
        };
        let rec = g.governance.create_approval_request(
            action_kind,
            target_slot_for_record,
            &proj_id,
            &target_ws,
            &task_id,
            session_gen,
            ApprovalScope::Once,
            req.reason.trim(),
            vec![cond],
        );
        g.sync_governance_snapshot();
        g.push_event(
            "GOV-REQ",
            "Codex -> Bridge",
            format!("Pending User approval '{}' for '{}' ({})", rec.approval_id, action_kind, target_ws),
            "Waiting",
        );
        let rec_clone = rec.clone();
        drop(g);
        let _ = self.store.upsert_governance_approval(&rec_clone);
        self.emit();
        Ok(rec_clone)
    }

    /// Executes a structured Codex -> Bridge permission request ONLY after verifying explicit User (DA3)
    /// approval, exact task/path allowlist, workspace boundaries, and zero active in-flight op conflicts.
    #[cfg(test)]
    pub fn execute_codex_bridge_permission(
        &self,
        req: &CodexPermissionRequest,
        active_workspace: &str,
    ) -> Result<CodexPermissionExecutionResult, String> {
        execute_codex_bridge_permission_with_parts(
            &self.inner,
            &self.store,
            &self.on_update,
            req,
            active_workspace,
        )
    }

    #[cfg(test)]
    pub fn process_codex_delegation_reply_for_test(
        &self,
        op_id: &str,
        msg_uid: &str,
        reply_md: &str,
        workspace: &str,
    ) {
        let ddh = self.direct_dispatch_handles();
        handle_codex_delegation_after_turn(&ddh, op_id, msg_uid, reply_md, workspace);
    }
}

fn execute_codex_bridge_permission_with_parts(
    inner: &Arc<TrackedRuntimeMutex>,
    store: &StateStore,
    on_update: &SnapshotCallback,
    req: &CodexPermissionRequest,
    active_workspace: &str,
) -> Result<CodexPermissionExecutionResult, String> {
        if req.requesting_slot != SlotId::Codex {
            return Err(format!(
                "Bị chặn: Chỉ Codex mới được thực thi yêu cầu quyền có cấu trúc tới Bridge (nhận '{}').",
                req.requesting_slot.display_name()
            ));
        }

        let approval_id = req.approval_id.trim();
        let mut g = inner.lock().unwrap();
        let proj_id = g
            .snapshot
            .registered_projects
            .iter()
            .find(|p| p.is_selected)
            .or_else(|| g.snapshot.registered_projects.first())
            .map(|p| p.project_id.clone())
            .unwrap_or_else(|| "bridge-v2".into());

        // Find matching active User (DA3) approval by ID; NEVER accept Codex/AI self-approval!
        let matched_ap = if !approval_id.is_empty() {
            g.governance
                .snapshot()
                .approvals
                .into_iter()
                .find(|a| a.approval_id == approval_id)
        } else {
            None
        };

        let verify_da3_approval = |expected_action: &str,
                                   expected_slot: SlotId,
                                   expected_ws: &str,
                                   expected_task: &str,
                                   requested_paths: &[String],
                                   require_prefix_allowlist: bool|
         -> Result<ApprovalRecord, String> {
            let ap = matched_ap.as_ref().ok_or_else(|| {
                format!(
                    "Bị chặn: Yêu cầu '{}' chưa được User (DA3) phê duyệt.",
                    expected_action
                )
            })?;
            if !ap.is_active_grant() {
                return Err(format!(
                    "Bị chặn: Quyền '{}' đang ở trạng thái '{}', chưa được User (DA3) duyệt hiệu lực.",
                    ap.approval_id,
                    ap.status.label()
                ));
            }
            let actor = ApprovalActor::from_str(&ap.granted_by);
            if !actor.is_product_authority() {
                return Err(format!(
                    "Bị chặn (DA3): Chỉ User mới có thể duyệt '{}' (từ chối tự duyệt '{}').",
                    expected_action, ap.granted_by
                ));
            }
            if ap.action_kind != expected_action {
                return Err(format!(
                    "Bị chặn: Loại quyền '{}' không khớp yêu cầu '{}'.",
                    ap.action_kind, expected_action
                ));
            }
            if ap.target_slot_id != expected_slot.id_str() {
                return Err(format!(
                    "Bị chặn: Quyền '{}' cấp cho slot '{}', không phải '{}'.",
                    ap.approval_id,
                    ap.target_slot_id,
                    expected_slot.id_str()
                ));
            }
            if !ap.task_id.trim().is_empty() && ap.task_id.trim() != expected_task.trim() {
                return Err(format!(
                    "Bị chặn: Quyền '{}' gắn với task '{}', không khớp '{}'.",
                    ap.approval_id, ap.task_id, expected_task
                ));
            }
            if !ap.project_id.trim().is_empty() && !ap.project_id.eq_ignore_ascii_case(&proj_id) {
                return Err(format!(
                    "Bị chặn: Quyền '{}' gắn với dự án '{}', không khớp '{}'.",
                    ap.approval_id, ap.project_id, proj_id
                ));
            }
            if expected_slot == SlotId::Flexible
                && ap.session_generation != g.snapshot.slot(expected_slot).session_generation
            {
                return Err(format!(
                    "Bị chặn: Quyền '{}' thuộc thế hệ phiên Flexible cũ ({} != {}).",
                    ap.approval_id,
                    ap.session_generation,
                    g.snapshot.slot(expected_slot).session_generation
                ));
            }
            if !ap.workspace_path.is_empty()
                && crate::governance::normalize_workspace_path_canonical(&ap.workspace_path)
                    != crate::governance::normalize_workspace_path_canonical(expected_ws)
            {
                return Err(format!(
                    "Bị chặn: Quyền '{}' cấp cho workspace '{}', không khớp '{}'.",
                    ap.approval_id, ap.workspace_path, expected_ws
                ));
            }
            if require_prefix_allowlist
                && !path_matches_approved_prefixes(expected_ws, requested_paths, &ap.conditions)
            {
                return Err(format!(
                    "Bị chặn: Đường dẫn yêu cầu nằm ngoài danh sách tệp được User duyệt trong '{}'.",
                    ap.approval_id
                ));
            }
            Ok(ap.clone())
        };

        match &req.kind {
            CodexPermissionKind::ReadWorkspace {
                workspace_path,
                target_paths,
                allow_cross_workspace,
            } => {
                if target_paths.is_empty() {
                    return Err("Bị chặn: Danh sách đường dẫn đọc/khảo sát không được rỗng.".into());
                }
                let norm_req_ws = crate::governance::normalize_workspace_path_canonical(workspace_path);
                let norm_active_ws =
                    crate::governance::normalize_workspace_path_canonical(active_workspace);
                let is_cross_ws = *allow_cross_workspace
                    || (!norm_active_ws.is_empty() && norm_req_ws != norm_active_ws)
                    || !crate::governance::paths_within_workspace(active_workspace, target_paths);

                if is_cross_ws {
                    if !*allow_cross_workspace {
                        return Err(
                            "Bị chặn: Đọc ngoài workspace đang chọn bị từ chối khi chưa bật cờ và chưa được User duyệt rõ.".into(),
                        );
                    }
                    let ap = verify_da3_approval(
                        "read_workspace",
                        req.target_slot,
                        workspace_path,
                        &req.task_id,
                        target_paths,
                        true,
                    )?;
                    if !crate::governance::paths_within_workspace(workspace_path, target_paths) {
                        return Err(
                            "Bị chặn: Đường dẫn đọc vượt khỏi boundary của target workspace được duyệt.".into(),
                        );
                    }
                    let s = g.snapshot.slot(req.target_slot).clone();
                    let eval_req = EvaluationRequest {
                        acting_slot: req.target_slot,
                        assigned_role: s.assigned_role,
                        action: GovernanceAction::ReadWorkspace {
                            target_paths: target_paths.clone(),
                        },
                        project_id: proj_id,
                        workspace_path: workspace_path.clone(),
                        task_id: req.task_id.clone(),
                        session_id: s.active_session_id,
                        session_generation: s.session_generation,
                        slot_operation_state: s.operation_state,
                        is_slot_connected: true,
                        vcp_evidence: None,
                        has_independent_verification_evidence: false,
                        has_active_orchestrated_assignment: false,
                    };
                    let eval = g.governance.evaluate(&eval_req);
                    if eval.outcome != PermissionOutcome::Allowed {
                        return Err(eval.explanation);
                    }
                    let consumed_ap = g.governance.consume_if_once_with_prev(&ap.approval_id);
                    g.sync_governance_snapshot();
                    let snap_done = g.snapshot.clone();
                    drop(g);
                    if let Some((ref cap, _)) = consumed_ap {
                        let _ = store.upsert_governance_approval(cap);
                    }
                    (on_update)(snap_done);
                    return Ok(CodexPermissionExecutionResult {
                        summary: format!(
                            "Đã duyệt đọc/khảo sát ngoài workspace '{}' ({} đường dẫn).",
                            workspace_path,
                            target_paths.len()
                        ),
                        updated_target_paths: vec![],
                        approval_id: ap.approval_id,
                    });
                }

                let ap = verify_da3_approval(
                    "read_workspace",
                    req.target_slot,
                    active_workspace,
                    &req.task_id,
                    target_paths,
                    true,
                )?;
                let s = g.snapshot.slot(req.target_slot).clone();
                let eval_req = EvaluationRequest {
                    acting_slot: req.target_slot,
                    assigned_role: s.assigned_role,
                    action: GovernanceAction::ReadWorkspace {
                        target_paths: target_paths.clone(),
                    },
                    project_id: proj_id,
                    workspace_path: active_workspace.to_string(),
                    task_id: req.task_id.clone(),
                    session_id: s.active_session_id,
                    session_generation: s.session_generation,
                    slot_operation_state: s.operation_state,
                    is_slot_connected: true,
                    vcp_evidence: None,
                    has_independent_verification_evidence: false,
                    has_active_orchestrated_assignment: false,
                };
                let eval = g.governance.evaluate(&eval_req);
                if eval.outcome != PermissionOutcome::Allowed {
                    return Err(eval.explanation);
                }
                let consumed_ap = g.governance.consume_if_once_with_prev(&ap.approval_id);
                g.sync_governance_snapshot();
                let snap_done = g.snapshot.clone();
                drop(g);
                if let Some((ref cap, _)) = consumed_ap {
                    let _ = store.upsert_governance_approval(cap);
                }
                (on_update)(snap_done);
                Ok(CodexPermissionExecutionResult {
                    summary: format!(
                        "Đã cho phép đọc/khảo sát {} đường dẫn trong workspace.",
                        target_paths.len()
                    ),
                    updated_target_paths: vec![],
                    approval_id: ap.approval_id,
                })
            }

            CodexPermissionKind::ModifyTaskTargetScope {
                task_id,
                add_paths,
                remove_paths,
            } => {
                if add_paths.is_empty() && remove_paths.is_empty() {
                    return Err("Bị chặn: Không có đường dẫn nào để cập nhật cho task.".into());
                }
                let task_snap = g
                    .orchestration
                    .task(task_id.trim())
                    .cloned()
                    .ok_or_else(|| format!("Bị chặn: Không tìm thấy task '{}'.", task_id))?;

                if g.orchestration.control.active_execution_op_id.is_some()
                    || g.orchestration.operations.iter().any(|o| o.state.is_in_flight())
                    || g.any_slot_turn_active().is_some()
                {
                    return Err(format!(
                        "Bị chặn: Đang có bước quy trình hoặc lượt Agent đang chạy; không được sửa target_paths của '{}'.",
                        task_id
                    ));
                }

                // Verify every added file resolves within task.workspace_path and is a non-dir existing file (`thiếu tệp`).
                for raw in add_paths {
                    let clean = raw.trim();
                    if clean.is_empty() || clean == "." {
                        return Err("Bị chặn: Đường dẫn tệp bổ sung không hợp lệ hoặc bị rỗng.".into());
                    }
                    let joined = if Path::new(clean).is_absolute() {
                        PathBuf::from(clean)
                    } else {
                        Path::new(&task_snap.workspace_path).join(clean)
                    };
                    if !joined.exists() || joined.is_dir() {
                        return Err(format!(
                            "Bị chặn: Tệp mục tiêu '{}' không tồn tại trên đĩa hoặc là thư mục.",
                            clean
                        ));
                    }
                }

                let mut check_paths = add_paths.clone();
                for rp in remove_paths {
                    let clean_rp = rp.trim().to_string();
                    if clean_rp.is_empty() {
                        return Err("Bị chặn: Đường dẫn tệp cần gỡ không được rỗng.".into());
                    }
                    if !check_paths.contains(&clean_rp) {
                        check_paths.push(clean_rp);
                    }
                }
                let ap = verify_da3_approval(
                    "modify_task_target_scope",
                    SlotId::Codex,
                    &task_snap.workspace_path,
                    &task_snap.task_id,
                    &check_paths,
                    true,
                )?;

                let codex_slot = g.snapshot.slot(SlotId::Codex).clone();
                let eval_req = EvaluationRequest {
                    acting_slot: SlotId::Codex,
                    assigned_role: codex_slot.assigned_role,
                    action: GovernanceAction::ModifyTaskTargetScope {
                        task_id: task_snap.task_id.clone(),
                        target_paths: check_paths.clone(),
                    },
                    project_id: task_snap.project_id.clone(),
                    workspace_path: task_snap.workspace_path.clone(),
                    task_id: task_snap.task_id.clone(),
                    session_id: codex_slot.active_session_id,
                    session_generation: codex_slot.session_generation,
                    slot_operation_state: codex_slot.operation_state,
                    is_slot_connected: true,
                    vcp_evidence: None,
                    has_independent_verification_evidence: false,
                    has_active_orchestrated_assignment: false,
                };
                let eval = g.governance.evaluate(&eval_req);
                if eval.outcome != PermissionOutcome::Allowed {
                    return Err(eval.explanation);
                }

                let updated_task = g.orchestration.modify_task_target_paths(
                    &task_snap.task_id,
                    add_paths,
                    remove_paths,
                )?;
                let consumed_ap = g.governance.consume_if_once_with_prev(&ap.approval_id);
                g.sync_governance_snapshot();
                g.sync_orchestration_snapshot();
                g.push_event(
                    "GOV-SCOPE",
                    "Codex -> Bridge",
                    format!(
                        "Updated {} target_paths to {} file(s) under approval '{}'",
                        updated_task.task_id,
                        updated_task.target_paths.len(),
                        ap.approval_id
                    ),
                    "Updated",
                );
                let snap_done = g.snapshot.clone();
                drop(g);
                let _ = store.upsert_orchestrated_task(&updated_task);
                if let Some((ref cap, _)) = consumed_ap {
                    let _ = store.upsert_governance_approval(cap);
                }
                (on_update)(snap_done);
                Ok(CodexPermissionExecutionResult {
                    summary: format!(
                        "Đã cập nhật phạm vi {} thành {} tệp (duyệt '{}').",
                        updated_task.task_id,
                        updated_task.target_paths.len(),
                        ap.approval_id
                    ),
                    updated_target_paths: updated_task.target_paths,
                    approval_id: ap.approval_id,
                })
            }

            CodexPermissionKind::WriteWorkspaceSource {
                workspace_path,
                target_paths,
                allow_cross_workspace,
            } => {
                if target_paths.is_empty() {
                    return Err("Bị chặn: Danh sách đường dẫn ghi không được rỗng.".into());
                }
                let norm_req_ws = crate::governance::normalize_workspace_path_canonical(workspace_path);
                let norm_active_ws =
                    crate::governance::normalize_workspace_path_canonical(active_workspace);
                let is_cross_ws = *allow_cross_workspace
                    || (!norm_active_ws.is_empty() && norm_req_ws != norm_active_ws)
                    || !crate::governance::paths_within_workspace(active_workspace, target_paths);

                if is_cross_ws {
                    if !*allow_cross_workspace {
                        return Err(
                            "Bị chặn: Ghi ngoài workspace đang chọn khi chưa có yêu cầu và duyệt rõ cho workspace đích.".into(),
                        );
                    }
                    let ap = verify_da3_approval(
                        "scoped_cross_workspace_write",
                        req.target_slot,
                        workspace_path,
                        &req.task_id,
                        target_paths,
                        true,
                    )?;
                    let s = g.snapshot.slot(req.target_slot).clone();
                    let effective_role = if req.target_slot == SlotId::Agent6 {
                        AgentRole::JuniorExecutor
                    } else {
                        s.assigned_role
                    };
                    let eval_req = EvaluationRequest {
                        acting_slot: req.target_slot,
                        assigned_role: effective_role,
                        action: GovernanceAction::ScopedCrossWorkspaceWrite {
                            target_workspace: workspace_path.clone(),
                            target_paths: target_paths.clone(),
                        },
                        project_id: proj_id,
                        workspace_path: workspace_path.clone(),
                        task_id: req.task_id.clone(),
                        session_id: s.active_session_id,
                        session_generation: s.session_generation,
                        slot_operation_state: s.operation_state,
                        is_slot_connected: true,
                        vcp_evidence: None,
                        has_independent_verification_evidence: false,
                        has_active_orchestrated_assignment: false,
                    };
                    let eval = g.governance.evaluate(&eval_req);
                    if eval.outcome != PermissionOutcome::Allowed {
                        return Err(eval.explanation);
                    }
                    let consumed_ap = g.governance.consume_if_once_with_prev(&ap.approval_id);
                    g.sync_governance_snapshot();
                    let snap_done = g.snapshot.clone();
                    drop(g);
                    if let Some((ref cap, _)) = consumed_ap {
                        let _ = store.upsert_governance_approval(cap);
                    }
                    (on_update)(snap_done);
                    return Ok(CodexPermissionExecutionResult {
                        summary: format!(
                            "Đã cho phép ghi có phạm vi ngoài workspace '{}' ({} tệp, duyệt '{}').",
                            workspace_path,
                            target_paths.len(),
                            ap.approval_id
                        ),
                        updated_target_paths: target_paths.clone(),
                        approval_id: ap.approval_id,
                    });
                }

                // In-workspace scoped write: verify explicit DA3 approval, exact allowlist, AND full GovernanceEngine evaluation (Single-Writer ExclusiveWriter, Suspended/Uncertain holds, read-only role checks)!
                let ap = verify_da3_approval(
                    "write_workspace_source",
                    req.target_slot,
                    active_workspace,
                    &req.task_id,
                    target_paths,
                    true,
                )?;
                let s = g.snapshot.slot(req.target_slot).clone();
                let effective_role = if req.target_slot == SlotId::Agent6 {
                    AgentRole::JuniorExecutor
                } else {
                    s.assigned_role
                };
                let eval_req = EvaluationRequest {
                    acting_slot: req.target_slot,
                    assigned_role: effective_role,
                    action: GovernanceAction::WriteWorkspaceSource {
                        target_paths: target_paths.clone(),
                    },
                    project_id: proj_id,
                    workspace_path: active_workspace.to_string(),
                    task_id: req.task_id.clone(),
                    session_id: s.active_session_id,
                    session_generation: s.session_generation,
                    slot_operation_state: s.operation_state,
                    is_slot_connected: true,
                    vcp_evidence: None,
                    has_independent_verification_evidence: false,
                    has_active_orchestrated_assignment: false,
                };
                let eval = g.governance.evaluate(&eval_req);
                if eval.outcome != PermissionOutcome::Allowed {
                    return Err(eval.explanation);
                }
                let consumed_ap = g.governance.consume_if_once_with_prev(&ap.approval_id);
                g.sync_governance_snapshot();
                let snap_done = g.snapshot.clone();
                drop(g);
                if let Some((ref cap, _)) = consumed_ap {
                    let _ = store.upsert_governance_approval(cap);
                }
                (on_update)(snap_done);
                Ok(CodexPermissionExecutionResult {
                    summary: format!(
                        "Đã cho phép ghi có phạm vi {} tệp cho {} (duyệt '{}').",
                        target_paths.len(),
                        req.target_slot.display_name(),
                        ap.approval_id
                    ),
                    updated_target_paths: target_paths.clone(),
                    approval_id: ap.approval_id,
                })
            }
        }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub struct BridgeDelegationBlock {
    #[serde(default)]
    pub delegation_id: String,
    #[serde(default)]
    pub target_slot: String,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub ambiguous_candidates: Vec<String>,
    #[serde(default)]
    pub requires_user_approval: bool,
    #[serde(default)]
    pub permission_kind: String,
    #[serde(default)]
    pub task_id: String,
    #[serde(default)]
    pub target_paths: Vec<String>,
    #[serde(default)]
    pub workspace_path: String,
    #[serde(default)]
    pub approval_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedBridgeDelegation {
    pub delegation_id: String,
    pub target_slot: SlotId,
    pub prompt: String,
    pub requires_user_approval: bool,
    pub permission_kind: String,
    pub task_id: String,
    pub target_paths: Vec<String>,
    pub workspace_path: String,
    pub approval_id: String,
}

pub fn parse_and_validate_bridge_delegation(
    raw_md: &str,
) -> Result<ValidatedBridgeDelegation, String> {
    let mut blocks: Vec<String> = Vec::new();
    let mut rest = raw_md;
    while let Some(start_idx) = rest.find("```bridge-delegate") {
        let after_tag = &rest[start_idx + "```bridge-delegate".len()..];
        let body_start = after_tag
            .find('\n')
            .map(|i| i + 1)
            .unwrap_or(after_tag.len());
        let body_slice = &after_tag[body_start..];
        let Some(end_idx) = body_slice.find("```") else {
            return Err(
                "Bị chặn: Khối `bridge-delegate` chưa đóng hợp lệ, không thể điều phối agent con."
                    .into(),
            );
        };
        blocks.push(body_slice[..end_idx].trim().to_string());
        rest = &body_slice[end_idx + 3..];
    }

    if blocks.is_empty() {
        return Err(
            "Không tìm thấy khối `bridge-delegate` có cấu trúc trong phản hồi của Codex; không tự đoán agent con."
                .into(),
        );
    }
    if blocks.len() > 1 {
        return Err(
            "Bị chặn: Phản hồi chứa nhiều khối `bridge-delegate` mơ hồ (tối đa 1 lượt tới 1 agent)."
                .into(),
        );
    }

    let parsed: BridgeDelegationBlock = serde_json::from_str(&blocks[0]).map_err(|e| {
        format!(
            "Bị chặn: JSON trong khối `bridge-delegate` không hợp lệ ({}).",
            e
        )
    })?;

    if parsed.ambiguous_candidates.len() > 1 {
        return Err(format!(
            "Bị chặn: Yêu cầu mơ hồ giữa nhiều Agent đích ({}). Vui lòng chỉ rõ 1 Agent.",
            parsed.ambiguous_candidates.join(", ")
        ));
    }

    let raw_target = parsed.target_slot.trim().to_ascii_lowercase();
    if raw_target.is_empty() || raw_target == "codex" || raw_target == "group" {
        return Err(format!(
            "Bị chặn: Agent đích '{}' không hợp lệ để gọi agent con.",
            parsed.target_slot.trim()
        ));
    }
    let target_slot = match raw_target.as_str() {
        "hydrogen" | "agent2" | "agent 2" => SlotId::Hydrogen,
        "neon" | "agent3" | "agent 3" => SlotId::Neon,
        "carbon" | "agent4" | "agent 4" => SlotId::Carbon,
        "flexible" | "flex" | "agent5" | "agent 5" => SlotId::Flexible,
        "agent6" | "agent_6" | "agent-6" | "agent 6" | "helium" | "slot6" | "slot 6" => {
            SlotId::Agent6
        }
        _ => {
            return Err(format!(
                "Bị chặn: Không nhận diện được Agent con '{}'.",
                parsed.target_slot.trim()
            ));
        }
    };

    if parsed.prompt.trim().is_empty() {
        return Err("Bị chặn: Nội dung chỉ dẫn gửi agent con bị rỗng.".into());
    }

    Ok(ValidatedBridgeDelegation {
        delegation_id: parsed.delegation_id.trim().to_string(),
        target_slot,
        prompt: parsed.prompt.trim().to_string(),
        requires_user_approval: parsed.requires_user_approval,
        permission_kind: parsed.permission_kind.trim().to_ascii_lowercase(),
        task_id: parsed.task_id.trim().to_string(),
        target_paths: parsed
            .target_paths
            .into_iter()
            .map(|p| p.trim().to_string())
            .filter(|p| !p.is_empty())
            .collect(),
        workspace_path: parsed.workspace_path.trim().to_string(),
        approval_id: parsed.approval_id.trim().to_string(),
    })
}

fn post_delegation_notice(
    ddh: &DirectDispatchHandles,
    title: &str,
    body: String,
    is_error: bool,
) {
    let (snap, msg_rec) = {
        let mut g = ddh.inner.lock().unwrap();
        let codex = g.snapshot.slot(SlotId::Codex).clone();
        let sid = if !codex.active_session_id.is_empty() {
            codex.active_session_id.clone()
        } else {
            codex.selected_session_id.clone()
        };
        let seq = if sid.is_empty() {
            0
        } else {
            g.alloc_session_seq(SlotId::Codex, codex.provider.as_str(), &sid, 1, None)
        };
        let uid = format!("del-notice-{}", Uuid::new_v4());
        let sender_kind = if is_error { "error" } else { "agent" };
        let (_, created_ms) = g.push_message(
            SlotId::Codex,
            uid.clone(),
            sender_kind,
            title,
            "Codex -> Bridge".to_string(),
            "Subagent Delegation",
            body.clone(),
            "bridge_local",
            "completed",
            false,
            seq,
        );
        g.push_event(
            if is_error { "DEL-BLOCKED" } else { "DEL-WAIT" },
            "Subagent",
            body.clone(),
            if is_error { "Blocked" } else { "Waiting" },
        );
        let rec = if !sid.is_empty() {
            Some(PersistedMessageRecord {
                provider: codex.provider.as_str().to_string(),
                native_session_id: sid,
                slot_id: "codex".into(),
                message_uid: uid,
                native_turn_id: String::new(),
                native_item_id: String::new(),
                operation_id: String::new(),
                role: sender_kind.into(),
                author: title.into(),
                meta: "Subagent Delegation".into(),
                content_md: body,
                seq_order: seq,
                status: "completed".into(),
                provenance: "bridge_local".into(),
                created_at: epoch_ms_to_rfc3339(created_ms),
            })
        } else {
            None
        };
        (g.snapshot.clone(), rec)
    };
    if let Some(rec) = msg_rec {
        let _ = ddh.store.upsert_conversation_message(&rec);
    }
    (ddh.on_update)(snap);
}

fn handle_codex_delegation_after_turn(
    ddh: &DirectDispatchHandles,
    codex_op_id: &str,
    codex_msg_uid: &str,
    codex_reply_md: &str,
    active_workspace: &str,
) {
    let parsed = match parse_and_validate_bridge_delegation(codex_reply_md) {
        Ok(v) => v,
        Err(reason) => {
            post_delegation_notice(ddh, "Bridge · Gọi agent con", reason, true);
            return;
        }
    };

    let dedup_key = if !parsed.delegation_id.is_empty() {
        format!("id:{}", parsed.delegation_id)
    } else {
        format!("turn:{}::{}", codex_op_id, codex_msg_uid)
    };

    let mut target_ws_resolved = if parsed.workspace_path.is_empty() {
        active_workspace.to_string()
    } else {
        parsed.workspace_path.clone()
    };

    enum PrepOutcome {
        Duplicate,
        Blocked {
            message: String,
            pending_approval: Option<ApprovalRecord>,
        },
        Ready {
            perm_req: Option<CodexPermissionRequest>,
        },
    }

    let prep = {
        let mut g = ddh.inner.lock().unwrap();
        if g.dispatched_delegation_keys.contains(&dedup_key) {
            PrepOutcome::Duplicate
        } else {
            let pk = parsed.permission_kind.as_str();
            let norm_active = crate::governance::normalize_workspace_path_canonical(active_workspace);
            let norm_req =
                crate::governance::normalize_workspace_path_canonical(&target_ws_resolved);
            let explicit_other_ws =
                !norm_req.is_empty() && !norm_active.is_empty() && norm_req != norm_active;
            let paths_escape_active_ws = !parsed.target_paths.is_empty()
                && !crate::governance::paths_within_workspace(active_workspace, &parsed.target_paths);
            let is_cross_ws = explicit_other_ws || paths_escape_active_ws;

            let needs_gov_gate = parsed.requires_user_approval
                || !matches!(pk, "" | "none" | "ad_hoc_chat")
                || !parsed.target_paths.is_empty()
                || !parsed.task_id.trim().is_empty()
                || is_cross_ws;

            if parsed.target_slot == SlotId::Agent6
                && validate_agent6_caller(Agent6Caller::CodexSupervisor).is_err()
            {
                PrepOutcome::Blocked {
                    message: "Bị chặn: Không đủ thẩm quyền gọi Agent 6.".into(),
                    pending_approval: None,
                }
            } else if pk == "modify_task_target_scope"
                && (parsed.task_id.trim().is_empty()
                    || g.orchestration.task(parsed.task_id.trim()).is_none())
            {
                g.dispatched_delegation_keys.insert(dedup_key.clone());
                PrepOutcome::Blocked {
                    message: format!(
                        "Bị chặn: Không tìm thấy task '{}' để đổi phạm vi.",
                        parsed.task_id.trim()
                    ),
                    pending_approval: None,
                }
            } else {
                if let Some(t) = (!parsed.task_id.trim().is_empty())
                    .then(|| g.orchestration.task(parsed.task_id.trim()))
                    .flatten()
                {
                    if pk == "modify_task_target_scope" {
                        target_ws_resolved = t.workspace_path.clone();
                    }
                }

                let perm_req_opt = if needs_gov_gate {
                    let kind = match pk {
                        "read_workspace" => CodexPermissionKind::ReadWorkspace {
                            workspace_path: target_ws_resolved.clone(),
                            target_paths: parsed.target_paths.clone(),
                            allow_cross_workspace: is_cross_ws,
                        },
                        "modify_task_target_scope" => CodexPermissionKind::ModifyTaskTargetScope {
                            task_id: parsed.task_id.clone(),
                            add_paths: parsed.target_paths.clone(),
                            remove_paths: vec![],
                        },
                        _ => CodexPermissionKind::WriteWorkspaceSource {
                            workspace_path: target_ws_resolved.clone(),
                            target_paths: parsed.target_paths.clone(),
                            allow_cross_workspace: is_cross_ws,
                        },
                    };
                    Some(CodexPermissionRequest {
                        request_id: dedup_key.clone(),
                        requesting_slot: SlotId::Codex,
                        target_slot: if matches!(kind, CodexPermissionKind::ModifyTaskTargetScope { .. }) {
                            SlotId::Codex
                        } else {
                            parsed.target_slot
                        },
                        task_id: parsed.task_id.clone(),
                        approval_id: parsed.approval_id.clone(),
                        reason: parsed.prompt.clone(),
                        kind,
                    })
                } else {
                    None
                };

                if perm_req_opt
                    .as_ref()
                    .is_some_and(|preq| preq.approval_id.trim().is_empty())
                {
                    let preq = perm_req_opt.as_ref().unwrap();
                    let effective_action = match &preq.kind {
                        CodexPermissionKind::ReadWorkspace { .. } => "read_workspace",
                        CodexPermissionKind::ModifyTaskTargetScope { .. } => "modify_task_target_scope",
                        CodexPermissionKind::WriteWorkspaceSource { allow_cross_workspace, .. } => {
                            if *allow_cross_workspace {
                                "scoped_cross_workspace_write"
                            } else {
                                "write_workspace_source"
                            }
                        }
                    };
                    let proj_id = g
                        .snapshot
                        .registered_projects
                        .iter()
                        .find(|p| p.is_selected)
                        .or_else(|| g.snapshot.registered_projects.first())
                        .map(|p| p.project_id.clone())
                        .unwrap_or_else(|| "bridge-v2".into());
                    let sgen = g.snapshot.slot(parsed.target_slot).session_generation;
                    let cond = ApprovalCondition {
                        condition_id: format!("cond-{}", &Uuid::new_v4().to_string()[..8]),
                        description: format!("Subagent delegation permission ({})", effective_action),
                        allowed_path_prefixes: parsed.target_paths.clone(),
                        requires_independent_verification: false,
                        satisfied: true,
                    };
                    let pending = g.governance.create_approval_request(
                        effective_action,
                        preq.target_slot,
                        &proj_id,
                        &target_ws_resolved,
                        &parsed.task_id,
                        sgen,
                        ApprovalScope::Once,
                        &parsed.prompt,
                        vec![cond],
                    );
                    g.sync_governance_snapshot();
                    g.dispatched_delegation_keys.insert(dedup_key.clone());
                    PrepOutcome::Blocked {
                        message: format!(
                            "Bị chặn: Gọi {} kèm yêu cầu quyền/phạm vi '{}' chưa có User (DA3) duyệt. Đã tạo yêu cầu chờ duyệt '{}'.",
                            parsed.target_slot.display_name(),
                            effective_action,
                            pending.approval_id
                        ),
                        pending_approval: Some(pending),
                    }
                } else {
                    let (conn_state, op_state) = {
                        let target_view = g.snapshot.slot(parsed.target_slot);
                        (target_view.connection_state, target_view.operation_state)
                    };
                    let busy = g.orchestration.control.active_execution_op_id.is_some()
                        || g.orchestration.operations.iter().any(|o| o.state.is_in_flight())
                        || g.any_slot_turn_active().is_some();
                    if busy {
                        PrepOutcome::Blocked {
                            message: format!(
                                "Bị chặn: Không thể gọi {} lúc này vì đang có tác vụ/lượt Agent khác đang chạy.",
                                parsed.target_slot.display_name()
                            ),
                            pending_approval: None,
                        }
                    } else if conn_state != SlotConnectionState::Connected
                        || op_state != SlotOperationState::Idle
                    {
                        g.dispatched_delegation_keys.insert(dedup_key.clone());
                        PrepOutcome::Blocked {
                            message: format!(
                                "Bị chặn: {} chưa kết nối hoặc chưa sẵn sàng ({:?} / {}).",
                                parsed.target_slot.display_name(),
                                conn_state,
                                op_state.as_label()
                            ),
                            pending_approval: None,
                        }
                    } else {
                        PrepOutcome::Ready {
                            perm_req: perm_req_opt,
                        }
                    }
                }
            }
        }
    };

    match prep {
        PrepOutcome::Duplicate => {}
        PrepOutcome::Blocked {
            message,
            pending_approval,
        } => {
            if let Some(ap) = pending_approval {
                let _ = ddh.store.upsert_governance_approval(&ap);
            }
            post_delegation_notice(ddh, "Bridge · Gọi agent con", message, true);
        }
        PrepOutcome::Ready { perm_req } => {
            if let Some(ref preq) = perm_req {
                if let Err(err) = execute_codex_bridge_permission_with_parts(
                    &ddh.inner,
                    &ddh.store,
                    &ddh.on_update,
                    preq,
                    active_workspace,
                ) {
                    ddh.inner
                        .lock()
                        .unwrap()
                        .dispatched_delegation_keys
                        .insert(dedup_key);
                    post_delegation_notice(ddh, "Bridge · Gọi agent con", err, true);
                    return;
                }
            }
            {
                let mut g = ddh.inner.lock().unwrap();
                g.dispatched_delegation_keys.insert(dedup_key);
                if parsed.target_slot == SlotId::Agent6 {
                    g.snapshot.slot_mut(SlotId::Agent6).current_assignment =
                        "Ad-hoc (Codex Subagent)".into();
                }
            }
            let prompt_with_tag = parsed.prompt.clone();
            if let Err(err) = dispatch_direct_turn_with_handles(
                ddh.clone(),
                parsed.target_slot,
                prompt_with_tag,
                None,
                &target_ws_resolved,
                false,
                None,
            ) {
                post_delegation_notice(ddh, "Bridge · Gọi agent con", err, true);
            }
        }
    }
}

fn restore_governance_from_snapshot(gov: &mut GovernanceEngine, snap: GovernanceSnapshot) {
    *gov = GovernanceEngine::new(
        snap.rules,
        snap.approvals,
        snap.ownerships,
        snap.recent_decisions,
        snap.verification_refs,
    );
}

/// Result returned after DA3 approves or rejects a flowcard `modify_task_target_scope` request.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ScopeExpansionDecisionResult {
    pub approval: ApprovalRecord,
    pub task_id: String,
    pub approved: bool,
    pub saved_target_paths: Vec<String>,
    pub summary: String,
}

/// Result returned after the user explicitly clicks `Chạy bước sửa` to dispatch strictly ONE
/// `ReviseImplementation` repair turn following a DA3-approved scope expansion.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct RepairStepDispatchResult {
    pub task_id: String,
    pub operation_id: String,
    pub reused_existing_queued: bool,
    pub replaced_stale_op_id: Option<String>,
    pub target_paths: Vec<String>,
    pub summary: String,
}

pub fn normalize_scope_path_list(paths: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for raw in paths {
        let clean = raw
            .trim()
            .replace('\\', "/")
            .trim_start_matches("./")
            .to_string();
        if !clean.is_empty() && !out.iter().any(|e: &String| e.eq_ignore_ascii_case(&clean)) {
            out.push(clean);
        }
    }
    out
}

/// Validates proposed scope-expansion paths:
/// - non-empty, no traversal (`..`), no forbidden sensitive regions (`.git`, `.env`, `session.enc`,
///   `bridge-v2.sqlite`, or DA4 protected paths),
/// - canonically contained inside `workspace` (even across symlinks),
/// - existing non-directory file on disk.
pub fn validate_scope_expansion_paths(
    workspace: &str,
    raw_paths: &[String],
) -> Result<Vec<String>, String> {
    if raw_paths.is_empty() {
        return Err("Bị chặn: Danh sách tệp đề nghị bổ sung không được rỗng.".into());
    }
    let ws_trim = workspace.trim();
    if ws_trim.is_empty() {
        return Err("Bị chặn: Workspace của task không xác định.".into());
    }
    let ws_path = Path::new(ws_trim);
    let ws_canon = std::fs::canonicalize(ws_path).unwrap_or_else(|_| ws_path.to_path_buf());
    let mut validated: Vec<String> = Vec::new();

    for raw in raw_paths {
        let (clean_raw, _) = split_scope_path_and_line(raw);
        let trimmed = clean_raw.trim();
        if trimmed.is_empty() || trimmed == "." {
            return Err("Bị chặn: Đường dẫn tệp đề nghị không hợp lệ hoặc rỗng.".into());
        }
        let norm = trimmed.replace('\\', "/").trim_start_matches("./").to_string();
        let lower = norm.to_ascii_lowercase();
        let segments: Vec<&str> = lower.split('/').filter(|s| !s.is_empty()).collect();
        if segments.iter().any(|s| *s == "..") {
            return Err(format!(
                "Bị chặn: Đường dẫn '{}' chứa thành phần thoát thư mục ('..').",
                trimmed
            ));
        }
        let is_forbidden_region = segments.iter().any(|seg| {
            *seg == ".git"
                || *seg == ".env"
                || seg.starts_with(".env.")
                || seg.ends_with(".env")
                || *seg == "session.enc"
                || *seg == "bridge-v2.sqlite"
                || *seg == "bridge-v2.sqlite-wal"
                || *seg == "bridge-v2.sqlite-shm"
        }) || is_protected_da4_path(&norm);
        if is_forbidden_region {
            return Err(format!(
                "Bị chặn (vùng cấm): Không được thêm tệp '{}' vào phạm vi sửa của task.",
                trimmed
            ));
        }
        if !crate::governance::paths_within_workspace(ws_trim, &[norm.clone()]) {
            return Err(format!(
                "Bị chặn: Đường dẫn '{}' nằm ngoài phạm vi workspace '{}'.",
                trimmed, ws_trim
            ));
        }
        let joined = if Path::new(trimmed).is_absolute() {
            PathBuf::from(trimmed)
        } else {
            ws_path.join(&norm)
        };
        if !joined.exists() || joined.is_dir() {
            return Err(format!(
                "Bị chặn: Tệp '{}' không tồn tại trên đĩa hoặc là thư mục.",
                trimmed
            ));
        }
        if let Ok(file_canon) = std::fs::canonicalize(&joined) {
            if !file_canon.starts_with(&ws_canon) {
                return Err(format!(
                    "Bị chặn: Đường dẫn thực tế của '{}' vượt ra ngoài workspace '{}'.",
                    trimmed, ws_trim
                ));
            }
            if let Ok(canon_rel) = file_canon.strip_prefix(&ws_canon) {
                let canon_rel_str = canon_rel.to_string_lossy().replace('\\', "/");
                let canon_lower = canon_rel_str.to_ascii_lowercase();
                let canon_segs: Vec<&str> =
                    canon_lower.split('/').filter(|s| !s.is_empty()).collect();
                let canon_forbidden = canon_segs.iter().any(|seg| {
                    *seg == ".git"
                        || *seg == ".env"
                        || seg.starts_with(".env.")
                        || seg.ends_with(".env")
                        || *seg == "session.enc"
                        || *seg == "bridge-v2.sqlite"
                        || *seg == "bridge-v2.sqlite-wal"
                        || *seg == "bridge-v2.sqlite-shm"
                }) || is_protected_da4_path(&canon_rel_str);
                if canon_forbidden {
                    return Err(format!(
                        "Bị chặn (vùng cấm sau canonicalize): Tệp '{}' trỏ tới đường dẫn bị cấm '{}'.",
                        trimmed, canon_rel_str
                    ));
                }
            }
        }
        // Store workspace-relative path with forward slashes
        let rel_clean = if Path::new(trimmed).is_absolute() {
            let file_canon = std::fs::canonicalize(&joined).unwrap_or(joined);
            file_canon
                .strip_prefix(&ws_canon)
                .map(|p| p.to_string_lossy().replace('\\', "/"))
                .unwrap_or(norm)
        } else {
            norm
        };
        if !validated
            .iter()
            .any(|e| e.eq_ignore_ascii_case(&rel_clean))
        {
            validated.push(rel_clean);
        }
    }
    if validated.is_empty() {
        return Err("Bị chặn: Không có tệp hợp lệ nào để bổ sung.".into());
    }
    Ok(validated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn temp_store(tag: &str) -> (StateStore, PathBuf) {
        let p = std::env::temp_dir().join(format!(
            "bridge_v2_rt_test_{}_{}.sqlite",
            tag,
            Uuid::new_v4()
        ));
        let store = StateStore::open_at(p.clone()).expect("open temp store");
        (store, p)
    }

    #[test]
    fn duplicate_message_dispatch_is_blocked_while_turn_in_flight() {
        let (store, p) = temp_store("dup_msg");
        let mut inner = RuntimeInner::from_store(&store);
        assert!(inner.try_begin_turn(SlotId::Codex, "hello", None).is_err());

        {
            let s = inner.snapshot.slot_mut(SlotId::Codex);
            s.connection_state = SlotConnectionState::Connected;
            s.active_session_id = "thr-123".into();
        }

        let first = inner.try_begin_turn(SlotId::Codex, "hello", None);
        assert!(first.is_ok());

        let duplicate = inner.try_begin_turn(SlotId::Codex, "hello again", None);
        assert!(duplicate.is_err());
        assert!(duplicate.unwrap_err().contains("active turn in flight"));

        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn duplicate_session_ownership_across_agy_slots_is_prevented() {
        let (store, p) = temp_store("dup_owner");
        let mut inner = RuntimeInner::from_store(&store);
        inner.snapshot.slot_mut(SlotId::Hydrogen).selected_session_id = "agy-sess-777".into();

        // Neon must NOT be allowed to bind the exact same AGY session
        let err = inner.check_duplicate_session_owner(SlotId::Neon, ProviderKind::Agy, "agy-sess-777");
        assert!(err.is_err());
        assert!(err.unwrap_err().contains("Slot 2 · Hydrogen"));

        // Hydrogen itself can still reconnect to its own session
        assert!(inner
            .check_duplicate_session_owner(SlotId::Hydrogen, ProviderKind::Agy, "agy-sess-777")
            .is_ok());

        // Codex provider with identical ID string does not collide with AGY
        assert!(inner
            .check_duplicate_session_owner(SlotId::Codex, ProviderKind::Codex, "agy-sess-777")
            .is_ok());

        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn reconnect_never_self_deadlocks_and_reaches_terminal_state() {
        let (store, p) = temp_store("reconn_no_hang");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("create manager");

        // Bind a bogus Codex thread ID and trigger reconnect_slot — must NOT hang in Reconnecting!
        let cwd = std::env::current_dir().unwrap().to_string_lossy().to_string();
        let bind_res = rt.bind_and_connect_existing_session(
            SlotId::Codex,
            cwd.clone(),
            "00000000-0000-0000-0000-000000000000".into(),
            "Bogus Thread".into(),
        );
        assert!(bind_res.is_ok());

        // Wait up to 20s for terminal state (must leave Connecting!)
        let mut terminal = SlotConnectionState::Connecting;
        for _ in 0..80 {
            std::thread::sleep(std::time::Duration::from_millis(250));
            terminal = rt.snapshot().slot(SlotId::Codex).connection_state;
            if !matches!(
                terminal,
                SlotConnectionState::Connecting | SlotConnectionState::Reconnecting
            ) {
                break;
            }
        }
        assert!(
            matches!(
                terminal,
                SlotConnectionState::SessionUnavailable
                    | SlotConnectionState::ConnectionFailed
                    | SlotConnectionState::RuntimeUnavailable
            ),
            "Expected terminal failure state, got {:?}",
            terminal
        );

        // Now explicitly invoke reconnect_slot — previously this self-deadlocked forever in Reconnecting!
        assert!(rt.reconnect_slot(SlotId::Codex, cwd).is_ok());
        let mut reconn_terminal = SlotConnectionState::Reconnecting;
        for _ in 0..80 {
            std::thread::sleep(std::time::Duration::from_millis(250));
            reconn_terminal = rt.snapshot().slot(SlotId::Codex).connection_state;
            if reconn_terminal != SlotConnectionState::Reconnecting {
                break;
            }
        }
        assert_ne!(
            reconn_terminal,
            SlotConnectionState::Reconnecting,
            "Reconnect must NEVER remain stuck in Reconnecting"
        );

        rt.shutdown_all();
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn flexible_clear_preserves_shared_budgets_and_unbinds_context() {
        let (store, p) = temp_store("flex_clear");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("create manager");
        {
            let mut g = rt.inner.lock().unwrap();
            let f = g.snapshot.slot_mut(SlotId::Flexible);
            f.selected_session_id = "flex-old-1".into();
            f.session_generation = 1;
        }
        let budgets_before = rt.snapshot().budgets.clone();
        rt.clear_flexible_assignment_context(".").expect("clear flexible");
        let snap = rt.snapshot();
        assert!(snap.slot(SlotId::Flexible).selected_session_id.is_empty());
        assert_eq!(snap.slot(SlotId::Flexible).session_generation, 2);
        assert_eq!(snap.budgets, budgets_before);
        rt.shutdown_all();
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn empty_prompt_is_rejected() {
        let (store, p) = temp_store("empty_prompt");
        let mut inner = RuntimeInner::from_store(&store);
        let s = inner.snapshot.slot_mut(SlotId::Codex);
        s.connection_state = SlotConnectionState::Connected;
        s.active_session_id = "thr-1".into();
        assert!(inner.try_begin_turn(SlotId::Codex, "   \n ", None).is_err());
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn fixed_slots_enforce_model_identity_preventing_hydrogen_carbon_cross_assignment() {
        let (store, p) = temp_store("fixed_models");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("create manager");

        assert!(rt
            .set_slot_model(SlotId::Hydrogen, "gemini-4-carbon".into(), ".")
            .is_err());
        assert!(rt
            .set_slot_model(SlotId::Carbon, "gemini-4-hydrogen".into(), ".")
            .is_err());
        assert!(rt
            .set_slot_model(SlotId::Hydrogen, "gemini-4-hydrogen".into(), ".")
            .is_ok());
        assert!(rt
            .set_slot_model(SlotId::Carbon, "gemini-4-carbon".into(), ".")
            .is_ok());
        assert!(rt
            .set_slot_model(SlotId::Flexible, "gemini-4-carbon".into(), ".")
            .is_ok());

        rt.shutdown_all();
        let _ = std::fs::remove_file(p);
    }

    #[test]
    fn history_reconciliation_deduplicates_without_collapsing_repeated_user_prompts() {
        let existing = vec![
            LiveMessage {
                id: 1,
                message_uid: "u:op1:10".into(),
                native_turn_id: String::new(),
                native_item_id: String::new(),
                slot_id: "carbon".into(),
                sender_kind: "you".into(),
                author: "You (Product Authority)".into(),
                model_badge: String::new(),
                meta: "To Carbon · c8ac".into(),
                body: "ping".into(),
                provenance: "bridge_local".into(),
                status: "completed".into(),
                status_text: String::new(),
                streaming: false,
                seq_order: 10,
                created_at_ms: 1_700_000_000_000,
            },
            LiveMessage {
                id: 2,
                message_uid: "a:op1:20".into(),
                native_turn_id: String::new(),
                native_item_id: String::new(),
                slot_id: "carbon".into(),
                sender_kind: "agent".into(),
                author: "Carbon".into(),
                model_badge: "Gemini 4 Carbon".into(),
                meta: "Turn #1 · Completed".into(),
                body: "pong 1".into(),
                provenance: "bridge_local".into(),
                status: "completed".into(),
                status_text: String::new(),
                streaming: false,
                seq_order: 20,
                created_at_ms: 1_700_000_000_500,
            },
        ];

        // Native replay contains BOTH the original "ping" turn AND a second distinct "ping" turn!
        let native_replay = vec![
            HistoryMessage {
                native_turn_id: "agy-load:0".into(),
                native_item_id: "agy-replay:s1:0".into(),
                sender_kind: "you".into(),
                author: "You".into(),
                body: "ping".into(),
                timestamp: None,
                provenance: "native".into(),
            },
            HistoryMessage {
                native_turn_id: "agy-load:1".into(),
                native_item_id: "agy-replay:s1:1".into(),
                sender_kind: "agy".into(),
                author: "AGY".into(),
                body: "pong 1".into(),
                timestamp: None,
                provenance: "native".into(),
            },
            HistoryMessage {
                native_turn_id: "agy-load:2".into(),
                native_item_id: "agy-replay:s1:2".into(),
                sender_kind: "you".into(),
                author: "You".into(),
                body: "ping".into(),
                timestamp: None,
                provenance: "native".into(),
            },
            HistoryMessage {
                native_turn_id: "agy-load:3".into(),
                native_item_id: "agy-replay:s1:3".into(),
                sender_kind: "agy".into(),
                author: "AGY".into(),
                body: "pong 2".into(),
                timestamp: None,
                provenance: "native".into(),
            },
        ];

        let mut next_id = 100;
        let (merged, persisted) = reconcile_history_messages(
            SlotId::Carbon,
            "agy",
            "s1",
            "Gemini 4 Carbon",
            existing,
            native_replay,
            false,
            &mut next_id,
        );
        assert_eq!(merged.len(), 4, "Must deduplicate turn 1 while keeping turn 2's identical 'ping'!");
        assert_eq!(merged[0].body, "ping");
        assert_eq!(merged[1].body, "pong 1");
        assert_eq!(merged[2].body, "ping");
        assert_eq!(merged[3].body, "pong 2");
        assert_eq!(merged[1].slot_id, "carbon");
        assert_eq!(merged[3].author, "Carbon");
        // Phần 5: matched bridge_local message with real created_at_ms > 0 MUST keep provenance (not overwrite with "native")
        assert_eq!(merged[0].provenance, "bridge_local");
        assert_eq!(merged[1].provenance, "bridge_local");
        assert_eq!(merged[2].provenance, "native");
        assert_eq!(persisted[0].provenance, "bridge_local");
        assert_eq!(persisted[2].provenance, "native");
    }

    #[tokio::test]
    #[ignore = "Live integration test against installed Codex & AGY CLIs"]
    async fn live_phase3_codex_and_multi_agy_slots_verification() {
        let cwd = std::env::current_dir()
            .unwrap()
            .to_string_lossy()
            .to_string();

        // 1. Codex environment probe (auth, models, quota + reset, paginated threads)
        let codex_probe = probe_codex_environment(&cwd).await;
        println!(
            "CODEX_PROBE avail={} exe={} ver={:?} auth={:?} models={} threads={} quota={:?}",
            codex_probe.availability.available,
            codex_probe.availability.executable,
            codex_probe.availability.version,
            codex_probe.availability.auth_summary,
            codex_probe.availability.available_models.len(),
            codex_probe.threads.len(),
            codex_probe.quota.as_ref().map(|q| q.summary_line())
        );
        assert!(codex_probe.availability.available);
        assert!(!codex_probe.availability.available_models.is_empty());
        assert!(!codex_probe.threads.is_empty());

        // Test resuming an existing idle Codex thread READ-ONLY (no turn sent!) + paginated `thread/turns/list`
        if let Some(idle_thr) = codex_probe
            .threads
            .iter()
            .find(|t| !t.busy_in_other_client && !t.archived)
        {
            let mut c_resumed = CodexConnection::connect(&cwd, Some(&idle_thr.id))
                .await
                .expect("Resuming existing idle Codex thread should succeed");
            let page = c_resumed
                .fetch_turns_page(None, 10)
                .await
                .expect("Codex thread/turns/list should return historical turns");
            println!(
                "CODEX_RESUME_EXISTING_OK thread_id={} title={:?} model={:?} effort={:?} page_msgs={} has_more={}",
                c_resumed.thread_id(),
                c_resumed.thread_title(),
                c_resumed.model_observed(),
                c_resumed.effort_observed(),
                page.messages.len(),
                page.has_more
            );
            assert_eq!(c_resumed.thread_id(), idle_thr.id);
            assert!(!page.messages.is_empty(), "Existing Codex thread must return historical turns");
            c_resumed.shutdown().await;
        }

        // 2. AGY environment probe
        let agy_probe = probe_agy_environment(&cwd).await;
        println!(
            "AGY_PROBE avail={} exe={} ver={:?} auth={:?} caps={:?} sessions={}",
            agy_probe.availability.available,
            agy_probe.availability.executable,
            agy_probe.availability.version,
            agy_probe.availability.auth_summary,
            agy_probe.availability.capabilities_summary,
            agy_probe.sessions.len()
        );
        assert!(agy_probe.availability.available);

        // 3. TWO INDEPENDENT AGY SLOT CONNECTIONS SIMULTANEOUSLY (Hydrogen + Carbon)
        let mut h_conn = AgyConnection::connect(
            &cwd,
            None,
            Some("gemini-4-hydrogen"),
            Some("high"),
        )
        .await
        .expect("Hydrogen AGY slot connect should succeed");
        let h_sid = h_conn.session_id().to_string();
        println!(
            "HYDROGEN_CONNECTED sid={} pid={:?} model={:?} effort={:?} warn={:?}",
            h_sid,
            h_conn.pid(),
            h_conn.model_observed(),
            h_conn.effort_observed(),
            h_conn.config_warning()
        );
        assert_eq!(h_conn.model_observed(), Some("gemini-4-hydrogen"));
        assert_eq!(h_conn.effort_observed(), Some("high"));

        let mut c_conn = AgyConnection::connect(
            &cwd,
            None,
            Some("gemini-4-carbon"),
            Some("low"),
        )
        .await
        .expect("Carbon AGY slot connect should succeed alongside Hydrogen");
        let c_sid = c_conn.session_id().to_string();
        println!(
            "CARBON_CONNECTED sid={} pid={:?} model={:?} effort={:?} warn={:?}",
            c_sid,
            c_conn.pid(),
            c_conn.model_observed(),
            c_conn.effort_observed(),
            c_conn.config_warning()
        );
        assert_ne!(h_sid, c_sid, "Hydrogen and Carbon MUST have independent session IDs");
        assert_eq!(c_conn.model_observed(), Some("gemini-4-carbon"));
        assert_eq!(c_conn.effort_observed(), Some("low"));

        // Sequential harmless message round-trips (no unnecessary parallel AI execution!)
        let ro_policy = crate::adapters::agy::NativeTurnPermissionPolicy::read_only_in_workspace(
            &cwd,
            "LiveAgySmokeTest",
            false,
        );
        let (tx_h1, _rx_h1) = tokio::sync::mpsc::channel(32);
        let (_ch1, crx_h1) = tokio::sync::oneshot::channel();
        let h_out1 = h_conn
            .send_message(
                "Reply with exactly HYDROGEN_OK and nothing else. Do not run tools.",
                None,
                &ro_policy,
                None,
                tx_h1,
                crx_h1,
            )
            .await;
        println!(
            "HYDROGEN_TURN1 end={:?} reused={} text={:?}",
            h_out1.end_kind, h_out1.reused_connection, h_out1.final_text
        );
        assert_eq!(h_out1.end_kind, TurnEndKind::Completed);
        assert!(h_out1.final_text.contains("HYDROGEN_OK"));

        let (tx_c1, _rx_c1) = tokio::sync::mpsc::channel(32);
        let (_cc1, crx_c1) = tokio::sync::oneshot::channel();
        let c_out1 = c_conn
            .send_message(
                "Reply with exactly CARBON_OK and nothing else. Do not run tools.",
                None,
                &ro_policy,
                None,
                tx_c1,
                crx_c1,
            )
            .await;
        println!(
            "CARBON_TURN1 end={:?} reused={} text={:?}",
            c_out1.end_kind, c_out1.reused_connection, c_out1.final_text
        );
        assert_eq!(c_out1.end_kind, TurnEndKind::Completed);
        assert!(c_out1.final_text.contains("CARBON_OK"));

        // Verify Hydrogen Turn 2 remembers HYDROGEN_OK (no cross-slot mixing with CARBON_OK!)
        let (tx_h2, _rx_h2) = tokio::sync::mpsc::channel(32);
        let (_ch2, crx_h2) = tokio::sync::oneshot::channel();
        let h_out2 = h_conn
            .send_message(
                "What exact token did you reply in your previous turn? Reply with that single token only.",
                None,
                &ro_policy,
                None,
                tx_h2,
                crx_h2,
            )
            .await;
        println!(
            "HYDROGEN_TURN2 end={:?} reused={} text={:?}",
            h_out2.end_kind, h_out2.reused_connection, h_out2.final_text
        );
        assert_eq!(h_out2.end_kind, TurnEndKind::Completed);
        assert!(h_out2.reused_connection);
        assert!(h_out2.final_text.contains("HYDROGEN_OK"));
        assert!(!h_out2.final_text.contains("CARBON_OK"));

        // Disconnect both, verify resume on Hydrogen, then cleanly delete BOTH throwaway sessions
        h_conn.shutdown().await;
        c_conn.shutdown().await;

        let mut h_resumed = AgyConnection::connect(
            &cwd,
            Some(&h_sid),
            Some("gemini-4-hydrogen"),
            Some("high"),
        )
        .await
        .expect("Hydrogen existing-session load should succeed");
        assert_eq!(h_resumed.session_id(), h_sid);
        assert_eq!(h_resumed.model_observed(), Some("gemini-4-hydrogen"));
        let h_history = h_resumed.take_initial_history();
        println!(
            "HYDROGEN_RECONNECTED sid={} model={:?} replayed={} history_msgs={}",
            h_resumed.session_id(),
            h_resumed.model_observed(),
            h_resumed.history_replayed(),
            h_history.len()
        );
        assert!(h_resumed.history_replayed(), "AGY should use session/load");
        assert!(
            h_history.len() >= 4,
            "AGY session/load should replay both user & agent turns (got {})",
            h_history.len()
        );
        assert!(h_history.iter().any(|m| m.body.contains("HYDROGEN_OK")));
        h_resumed.shutdown().await;

        let del_h = crate::adapters::agy::delete_session(&h_sid).await;
        let del_c = crate::adapters::agy::delete_session(&c_sid).await;
        println!("AGY_CLEANUP hydrogen={:?} carbon={:?}", del_h, del_c);
    }

    #[test]
    fn item2a_verify_all_target_files_dir_branch_metadata_only() {
        let ws = std::env::temp_dir().join(format!(
            "bridge_item2a_dir_check_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&ws);
        std::fs::create_dir_all(&ws).unwrap();
        let ws_str = ws.to_string_lossy().to_string();

        // 1. Empty directory -> Err
        let empty_dir = ws.join("empty_dir");
        std::fs::create_dir_all(&empty_dir).unwrap();
        assert!(verify_all_target_files_exist_non_empty(&ws_str, &["empty_dir/".into()]).is_err());

        // 2. Directory with only 0-byte file -> Err
        let zero_dir = ws.join("zero_dir");
        std::fs::create_dir_all(&zero_dir).unwrap();
        std::fs::write(zero_dir.join("empty.txt"), b"").unwrap();
        assert!(verify_all_target_files_exist_non_empty(&ws_str, &["zero_dir/".into()]).is_err());

        // 3. Directory with non-empty file only inside excluded `.git` / `target` -> Err
        let excl_dir = ws.join("excl_dir");
        std::fs::create_dir_all(excl_dir.join(".git")).unwrap();
        std::fs::create_dir_all(excl_dir.join("target")).unwrap();
        std::fs::write(excl_dir.join(".git").join("HEAD"), b"ref: refs/heads/main\n").unwrap();
        std::fs::write(excl_dir.join("target").join("out.bin"), b"binary").unwrap();
        assert!(verify_all_target_files_exist_non_empty(&ws_str, &["excl_dir/".into()]).is_err());

        // 4. Directory with valid non-empty file in nested subdirectory -> Ok
        let nested_dir = ws.join("nested_dir");
        std::fs::create_dir_all(nested_dir.join("sub").join("deep")).unwrap();
        std::fs::write(nested_dir.join("sub").join("deep").join("ok.txt"), b"hello").unwrap();
        assert!(verify_all_target_files_exist_non_empty(&ws_str, &["nested_dir/".into()]).is_ok());

        // 5. Missing directory -> Err
        assert!(verify_all_target_files_exist_non_empty(&ws_str, &["does_not_exist/".into()]).is_err());

        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn part1_agent6_slot_isolation_caller_gate_and_non_workflow() {
        let (store, db_path) = temp_store("part1_agent6_isolation");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");

        let snap = rt.snapshot();
        assert_eq!(SlotId::ALL.len(), 8);
        assert_eq!(SlotId::WORKFLOW_SLOTS.len(), 5);
        assert!(!SlotId::WORKFLOW_SLOTS.contains(&SlotId::Agent6));
        assert!(!SlotId::Agent6.is_workflow_slot());
        assert!(SlotId::NeonOrchestrator.is_orchestrator_slot());
        assert!(SlotId::CarbonOrchestrator.is_orchestrator_slot());
        assert!(SlotId::NeonOrchestrator.allows_model("gemini-pro-orchestrator-neon"));
        assert!(!SlotId::NeonOrchestrator.allows_model("gemini-4-neon"));
        assert!(SlotId::CarbonOrchestrator.allows_model("gemini-pro-orchestrator"));
        assert!(!SlotId::Neon.allows_model("gemini-pro-orchestrator-neon"));

        let s6 = snap.slot(SlotId::Agent6);
        assert_eq!(s6.provider, ProviderKind::Agy);
        assert_eq!(s6.requested_model, "gemini-helium");
        assert!(
            s6.assigned_role.is_read_only_role(),
            "Agent 6 MUST default to read-only role"
        );

        // Agent 6 cannot participate in workflow tasks
        {
            let mut g = rt.inner.lock().unwrap();
            let err = g
                .orchestration
                .create_bounded_task(
                    "Invalid Agent 6 Task".into(),
                    "Should fail".into(),
                    "vidisub".into(),
                    ".".into(),
                    vec!["a.rs".into()],
                    vec![],
                    SlotId::Agent6,
                    SlotId::Carbon,
                    false,
                )
                .expect_err("Agent 6 MUST NOT be assignable to workflow executor slot");
            assert!(err.contains("Agent 6"));
        }

        // Default read-only Agent 6 cannot write workspace source in GovernanceEngine
        {
            let mut g = rt.inner.lock().unwrap();
            let write_req = EvaluationRequest {
                acting_slot: SlotId::Agent6,
                assigned_role: g.snapshot.slot(SlotId::Agent6).assigned_role,
                action: GovernanceAction::WriteWorkspaceSource {
                    target_paths: vec!["src/main.rs".into()],
                },
                project_id: "vidisub".into(),
                workspace_path: ".".into(),
                task_id: String::new(),
                session_id: "a6-s".into(),
                session_generation: 1,
                slot_operation_state: SlotOperationState::Idle,
                is_slot_connected: true,
                vcp_evidence: None,
                has_independent_verification_evidence: false,
                has_active_orchestrated_assignment: false,
            };
            assert_eq!(
                g.governance.evaluate(&write_req).outcome,
                PermissionOutcome::Denied
            );
        }

        // Other workflow slots CANNOT call Agent 6
        for blocked_slot in [
            SlotId::Hydrogen,
            SlotId::Neon,
            SlotId::Carbon,
            SlotId::Flexible,
        ] {
            let err = rt
                .dispatch_agent6_ad_hoc_turn(
                    Agent6Caller::WorkflowSlot(blocked_slot),
                    "Read file".into(),
                    ".",
                )
                .expect_err("Non-User/Non-Codex slot MUST NOT call Agent 6");
            assert!(err.contains("Agent 6"));
        }

        // Connect Hydrogen and Agent 6 to separate sessions, verify User/Codex ad-hoc turn stays separate
        rt.set_slot_connected_for_test(SlotId::Hydrogen, "hydrogen-main-sess");
        rt.set_slot_connected_for_test(SlotId::Agent6, "agent6-separate-sess");
        rt.set_test_live_turn_fn(Arc::new(|slot, _op_id, _prompt, _ev_tx| {
            crate::adapters::TurnOutcome {
                turn_id: format!("turn-{}", slot.id_str()),
                end_kind: crate::adapters::TurnEndKind::Completed,
                final_text: format!("Reply from {}", slot.display_name()),
                model_observed: Some("gemini-4-hydrogen".into()),
                effort_observed: Some("medium".into()),
                quota_snapshot: None,
                error_detail: None,
                uncertain_dispatch: false,
                process_exited: false,
                reused_connection: true,
            }
        }));

        rt.dispatch_agent6_ad_hoc_turn(
            Agent6Caller::UserDirect,
            "User ad-hoc question".into(),
            ".",
        )
        .expect("User must be able to call Agent 6");
        let deadline_u = std::time::Instant::now() + Duration::from_secs(3);
        while std::time::Instant::now() < deadline_u {
            if rt.snapshot().slot(SlotId::Agent6).operation_state == SlotOperationState::Idle
                && rt.snapshot().slot(SlotId::Agent6).messages.len() >= 2
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }

        rt.dispatch_agent6_ad_hoc_turn(
            Agent6Caller::CodexSupervisor,
            "Survey helper check".into(),
            ".",
        )
        .expect("Codex must be able to call Agent 6");

        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while std::time::Instant::now() < deadline {
            if rt.snapshot().slot(SlotId::Agent6).operation_state == SlotOperationState::Idle
                && rt.snapshot().slot(SlotId::Agent6).messages.len() >= 4
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        let after = rt.snapshot();
        assert_eq!(after.slot(SlotId::Agent6).messages.len(), 4);
        assert!(
            after.slot(SlotId::Hydrogen).messages.is_empty(),
            "Calling Agent 6 MUST NOT overwrite Hydrogen slot messages"
        );
        assert!(after.orchestration.tasks.is_empty());

        let _ = std::fs::remove_file(&db_path);
    }

    #[test]
    fn part1_codex_bridge_task_56e23a_target_scope_and_all_failure_gates() {
        let ws = std::env::temp_dir().join(format!(
            "bridge_part1_task56e23a_{}",
            Uuid::new_v4()
        ));
        std::fs::create_dir_all(&ws).unwrap();
        let mut initial_files = Vec::new();
        for idx in 1..=5 {
            let name = format!("file_{}.rs", idx);
            std::fs::write(ws.join(&name), format!("// file {}\n", idx)).unwrap();
            initial_files.push(name);
        }
        let sixth_file = "file_6_added.rs".to_string();
        std::fs::write(ws.join(&sixth_file), "// file 6\n").unwrap();
        let ws_str = ws.to_string_lossy().to_string();

        let (store, db_path) = temp_store("part1_task_56e23a");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");

        // Create TASK-56E23A-style 5-file task + queued operations
        let task_id = {
            let mut g = rt.inner.lock().unwrap();
            let (mut task, mut ops) = g
                .orchestration
                .create_bounded_task(
                    "TASK-56E23A test".into(),
                    "5 files + 1 added".into(),
                    "vidisub".into(),
                    ws_str.clone(),
                    initial_files.clone(),
                    vec![],
                    SlotId::Neon,
                    SlotId::Carbon,
                    true,
                )
                .expect("create 5-file task");
            task.task_id = "TASK-56E23A".into();
            for op in &mut ops {
                op.task_id = "TASK-56E23A".into();
                op.state = OperationState::Queued;
            }
            let t_clone = task.clone();
            if let Some(last) = g.orchestration.tasks.last_mut() {
                *last = task;
            }
            for o in g.orchestration.operations.iter_mut() {
                o.task_id = "TASK-56E23A".into();
                o.state = OperationState::Queued;
            }
            g.sync_orchestration_snapshot();
            t_clone.task_id
        };

        let mut req = CodexPermissionRequest {
            request_id: "req-scope-1".into(),
            requesting_slot: SlotId::Codex,
            target_slot: SlotId::Codex,
            task_id: task_id.clone(),
            approval_id: String::new(),
            reason: "Add approved 6th file".into(),
            kind: CodexPermissionKind::ModifyTaskTargetScope {
                task_id: task_id.clone(),
                add_paths: vec![sixth_file.clone()],
                remove_paths: vec![],
            },
        };

        // 1. Before approval -> blocked
        assert!(rt.execute_codex_bridge_permission(&req, &ws_str).is_err());

        // Create pending request
        let ap = rt
            .request_codex_bridge_permission(&req, &ws_str)
            .expect("pending approval created");
        req.approval_id = ap.approval_id.clone();

        // Still Pending -> blocked
        assert!(rt.execute_codex_bridge_permission(&req, &ws_str).is_err());

        // 2. Self-approve by Codex or AI prose MUST fail!
        {
            let mut g = rt.inner.lock().unwrap();
            assert!(g
                .governance
                .decide_approval(
                    &ap.approval_id,
                    ApprovalActor::CodexBoundedMediation,
                    ApprovalStatus::Approved,
                    None,
                    "codex self-approve attempt"
                )
                .is_err());
            assert!(g
                .governance
                .decide_approval(
                    &ap.approval_id,
                    ApprovalActor::AiModelProseUnverified,
                    ApprovalStatus::Approved,
                    None,
                    "prose attempt"
                )
                .is_err());
        }

        // 3. Wrong slot calling permission request -> blocked
        let mut wrong_caller = req.clone();
        wrong_caller.requesting_slot = SlotId::Neon;
        assert!(rt
            .request_codex_bridge_permission(&wrong_caller, &ws_str)
            .is_err());

        // User (DA3) approves
        {
            let mut g = rt.inner.lock().unwrap();
            let decided = g
                .governance
                .decide_approval(
                    &ap.approval_id,
                    ApprovalActor::ProductAuthorityUi,
                    ApprovalStatus::Approved,
                    None,
                    "User approved adding 6th file",
                )
                .expect("user DA3 approve");
            let _ = rt.store.upsert_governance_approval(&decided);
        }

        // 4. Wrong task ID -> blocked
        let mut wrong_task = req.clone();
        wrong_task.kind = CodexPermissionKind::ModifyTaskTargetScope {
            task_id: "TASK-NONEXISTENT".into(),
            add_paths: vec![sixth_file.clone()],
            remove_paths: vec![],
        };
        assert!(rt
            .execute_codex_bridge_permission(&wrong_task, &ws_str)
            .is_err());

        // 5. Missing file on disk -> blocked
        let mut missing_file_req = req.clone();
        missing_file_req.kind = CodexPermissionKind::ModifyTaskTargetScope {
            task_id: task_id.clone(),
            add_paths: vec!["does_not_exist.rs".into()],
            remove_paths: vec![],
        };
        assert!(rt
            .execute_codex_bridge_permission(&missing_file_req, &ws_str)
            .is_err());

        // 5b. Unapproved remove_paths or directory `"."` -> blocked
        let mut unapproved_remove = req.clone();
        unapproved_remove.kind = CodexPermissionKind::ModifyTaskTargetScope {
            task_id: task_id.clone(),
            add_paths: vec![sixth_file.clone()],
            remove_paths: vec!["file_1.rs".into()],
        };
        assert!(rt
            .execute_codex_bridge_permission(&unapproved_remove, &ws_str)
            .is_err());

        let mut dir_dot_req = req.clone();
        dir_dot_req.kind = CodexPermissionKind::ModifyTaskTargetScope {
            task_id: task_id.clone(),
            add_paths: vec![".".into()],
            remove_paths: vec![],
        };
        assert!(rt
            .execute_codex_bridge_permission(&dir_dot_req, &ws_str)
            .is_err());

        // 6. Active op in flight -> blocked (approval stays unconsumed!)
        {
            let mut g = rt.inner.lock().unwrap();
            if let Some(op0) = g.orchestration.operations.first_mut() {
                op0.state = OperationState::Running;
            }
        }
        assert!(rt.execute_codex_bridge_permission(&req, &ws_str).is_err());
        {
            let mut g = rt.inner.lock().unwrap();
            if let Some(op0) = g.orchestration.operations.first_mut() {
                op0.state = OperationState::Queued;
            }
        }

        // 7. Valid User-approved update when idle -> TASK-56E23A now has 6 files & queued ops remain queued!
        let res = rt
            .execute_codex_bridge_permission(&req, &ws_str)
            .expect("valid approved 6th file addition succeeds");
        assert_eq!(res.updated_target_paths.len(), 6);
        assert_eq!(
            rt.snapshot()
                .orchestration
                .tasks
                .iter()
                .find(|t| t.task_id == "TASK-56E23A")
                .unwrap()
                .target_paths
                .len(),
            6
        );
        assert!(rt
            .snapshot()
            .orchestration
            .operations
            .iter()
            .all(|o| o.state == OperationState::Queued));

        // Next queued op prompt/readiness uses all 6 files from updated task.target_paths
        {
            let g = rt.inner.lock().unwrap();
            let op0_id = g.orchestration.operations[0].operation_id.clone();
            let (_, prompt_text) = g
                .orchestration
                .assemble_operation_dispatch_prompt(
                    &op0_id,
                    &g.governance,
                    AgentRole::Researcher,
                    "",
                    1,
                    &std::collections::BTreeMap::new(),
                    "vi",
                )
                .expect("assemble prompt for queued op");
            assert!(
                prompt_text.contains(&sixth_file),
                "Queued op dispatch prompt MUST include user-approved 6th file"
            );
        }

        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_dir_all(&ws);
    }

    #[test]
    fn part1_codex_bridge_read_and_scoped_write_cross_workspace_and_allowlist() {
        let ws_a = std::env::temp_dir().join(format!("bridge_p1_wsa_{}", Uuid::new_v4()));
        let ws_b = std::env::temp_dir().join(format!("bridge_p1_wsb_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&ws_a).unwrap();
        std::fs::create_dir_all(&ws_b).unwrap();
        std::fs::write(ws_a.join("allowed.rs"), "// a").unwrap();
        std::fs::write(ws_a.join("outside.rs"), "// out").unwrap();
        std::fs::write(ws_b.join("cross.rs"), "// cross").unwrap();
        let ws_a_str = ws_a.to_string_lossy().to_string();
        let ws_b_str = ws_b.to_string_lossy().to_string();

        let (store, db_path) = temp_store("part1_cross_ws");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");

        // 1. ReadWorkspace with User approval
        let read_req_base = CodexPermissionRequest {
            request_id: "req-read-1".into(),
            requesting_slot: SlotId::Codex,
            target_slot: SlotId::Agent6,
            task_id: String::new(),
            approval_id: String::new(),
            reason: "Survey allowed.rs".into(),
            kind: CodexPermissionKind::ReadWorkspace {
                workspace_path: ws_a_str.clone(),
                target_paths: vec!["allowed.rs".into()],
                allow_cross_workspace: false,
            },
        };
        let ap_read = rt
            .request_codex_bridge_permission(&read_req_base, &ws_a_str)
            .unwrap();
        {
            let mut g = rt.inner.lock().unwrap();
            g.governance
                .decide_approval(
                    &ap_read.approval_id,
                    ApprovalActor::ProductAuthorityUi,
                    ApprovalStatus::Approved,
                    None,
                    "allow read",
                )
                .unwrap();
        }
        let mut read_ok = read_req_base.clone();
        read_ok.approval_id = ap_read.approval_id.clone();
        assert!(rt.execute_codex_bridge_permission(&read_ok, &ws_a_str).is_ok());
        // Once-scoped read approval must be consumed after first use!
        assert!(rt.execute_codex_bridge_permission(&read_ok, &ws_a_str).is_err());

        // Read outside allowlist -> blocked
        let mut read_outside = read_ok.clone();
        read_outside.kind = CodexPermissionKind::ReadWorkspace {
            workspace_path: ws_a_str.clone(),
            target_paths: vec!["outside.rs".into()],
            allow_cross_workspace: false,
        };
        assert!(rt.execute_codex_bridge_permission(&read_outside, &ws_a_str).is_err());

        // 2. Scoped in-workspace write: Neon approved ONLY for `allowed.rs`, fails for `outside.rs`
        let write_req_base = CodexPermissionRequest {
            request_id: "req-write-1".into(),
            requesting_slot: SlotId::Codex,
            target_slot: SlotId::Neon,
            task_id: String::new(),
            approval_id: String::new(),
            reason: "Write allowed.rs".into(),
            kind: CodexPermissionKind::WriteWorkspaceSource {
                workspace_path: ws_a_str.clone(),
                target_paths: vec!["allowed.rs".into()],
                allow_cross_workspace: false,
            },
        };
        let ap_write = rt
            .request_codex_bridge_permission(&write_req_base, &ws_a_str)
            .unwrap();
        {
            let mut g = rt.inner.lock().unwrap();
            g.governance
                .decide_approval(
                    &ap_write.approval_id,
                    ApprovalActor::ProductAuthorityUi,
                    ApprovalStatus::Approved,
                    None,
                    "allow write allowed.rs",
                )
                .unwrap();
        }
        // Attempt write outside approved file list (`outside.rs`) -> DENIED!
        let mut write_out = write_req_base.clone();
        write_out.approval_id = ap_write.approval_id.clone();
        write_out.kind = CodexPermissionKind::WriteWorkspaceSource {
            workspace_path: ws_a_str.clone(),
            target_paths: vec!["outside.rs".into()],
            allow_cross_workspace: false,
        };
        assert!(rt.execute_codex_bridge_permission(&write_out, &ws_a_str).is_err());

        // Cross-workspace write without explicit flag & approval for ws_b -> DENIED!
        let mut cross_unapproved = write_out.clone();
        cross_unapproved.kind = CodexPermissionKind::WriteWorkspaceSource {
            workspace_path: ws_b_str.clone(),
            target_paths: vec![ws_b.join("cross.rs").to_string_lossy().to_string()],
            allow_cross_workspace: false,
        };
        assert!(rt
            .execute_codex_bridge_permission(&cross_unapproved, &ws_a_str)
            .is_err());

        // Cross-workspace write WITH explicit User DA3 approval for `ws_b/cross.rs` -> ALLOWED!
        let cross_req_base = CodexPermissionRequest {
            request_id: "req-cross-1".into(),
            requesting_slot: SlotId::Codex,
            target_slot: SlotId::Neon,
            task_id: String::new(),
            approval_id: String::new(),
            reason: "Explicit cross-ws edit".into(),
            kind: CodexPermissionKind::WriteWorkspaceSource {
                workspace_path: ws_b_str.clone(),
                target_paths: vec!["cross.rs".into()],
                allow_cross_workspace: true,
            },
        };
        let ap_cross = rt
            .request_codex_bridge_permission(&cross_req_base, &ws_a_str)
            .unwrap();
        {
            let mut g = rt.inner.lock().unwrap();
            g.governance
                .decide_approval(
                    &ap_cross.approval_id,
                    ApprovalActor::ProductAuthorityUi,
                    ApprovalStatus::Approved,
                    None,
                    "explicit user DA3 cross-ws grant",
                )
                .unwrap();
        }
        let mut cross_ok = cross_req_base.clone();
        cross_ok.approval_id = ap_cross.approval_id.clone();

        // Single-Writer conflict: if Hydrogen holds ExclusiveWriter on ws_a or ws_b, Neon write is blocked!
        {
            let mut g = rt.inner.lock().unwrap();
            g.governance
                .acquire_ownership(
                    &ws_a_str,
                    vec!["allowed.rs".into()],
                    SlotId::Hydrogen,
                    AgentRole::JuniorExecutor,
                    1,
                    "TASK-LOCK-A",
                    OwnershipMode::ExclusiveWriter,
                )
                .expect("acquire ws_a lock");
            g.governance
                .acquire_ownership(
                    &ws_b_str,
                    vec!["cross.rs".into()],
                    SlotId::Hydrogen,
                    AgentRole::JuniorExecutor,
                    1,
                    "TASK-LOCK-B",
                    OwnershipMode::ExclusiveWriter,
                )
                .expect("acquire ws_b lock");
        }
        let mut write_ok = write_req_base.clone();
        write_ok.approval_id = ap_write.approval_id.clone();
        assert!(
            rt.execute_codex_bridge_permission(&write_ok, &ws_a_str).is_err(),
            "In-workspace write MUST respect Single-Writer ExclusiveWriter hold"
        );
        assert!(
            rt.execute_codex_bridge_permission(&cross_ok, &ws_a_str).is_err(),
            "Cross-workspace write MUST respect Single-Writer ExclusiveWriter hold"
        );
        {
            let mut g = rt.inner.lock().unwrap();
            let _ = g.governance.release_slot_ownerships(SlotId::Hydrogen);
        }
        assert!(rt.execute_codex_bridge_permission(&write_ok, &ws_a_str).is_ok());
        assert!(rt.execute_codex_bridge_permission(&cross_ok, &ws_a_str).is_ok());

        // 3. Git destructive & Self-Certification DA4 hard blocks remain Denied
        {
            let mut g = rt.inner.lock().unwrap();
            for act in [
                GovernanceAction::GitPushOrPull,
                GovernanceAction::GitResetOrClean,
                GovernanceAction::GitRewriteHistory,
                GovernanceAction::SelfCertifyOwnWork,
            ] {
                let eval = g.governance.evaluate(&EvaluationRequest {
                    acting_slot: SlotId::Codex,
                    assigned_role: AgentRole::ChiefSupervisor,
                    action: act,
                    project_id: "vidisub".into(),
                    workspace_path: ws_a_str.clone(),
                    task_id: String::new(),
                    session_id: "c1".into(),
                    session_generation: 1,
                    slot_operation_state: SlotOperationState::Idle,
                    is_slot_connected: true,
                    vcp_evidence: None,
                    has_independent_verification_evidence: false,
                    has_active_orchestrated_assignment: false,
                });
                assert_eq!(eval.outcome, PermissionOutcome::Denied);
            }
        }

        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_dir_all(&ws_a);
        let _ = std::fs::remove_dir_all(&ws_b);
    }

    #[test]
    fn part2_off_normal_chat_and_mutex_and_group_only() {
        let (store, db_path) = temp_store("part2_off_mutex");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        rt.set_slot_connected_for_test(SlotId::Codex, "codex-p2-1");
        rt.set_slot_connected_for_test(SlotId::Hydrogen, "hydro-p2-1");
        rt.set_slot_connected_for_test(SlotId::Agent6, "agent6-p2-1");

        let dispatched_slots: Arc<Mutex<Vec<SlotId>>> = Arc::new(Mutex::new(Vec::new()));
        let ds_clone = Arc::clone(&dispatched_slots);
        rt.set_test_live_turn_fn(Arc::new(move |slot, _op_id, _prompt, _ev_tx| {
            ds_clone.lock().unwrap().push(slot);
            TurnOutcome {
                turn_id: format!("t-{}", slot.id_str()),
                end_kind: TurnEndKind::Completed,
                final_text: if slot == SlotId::Codex {
                    "```bridge-delegate\n{\"delegation_id\":\"del-should-not-run\",\"target_slot\":\"agent6\",\"prompt\":\"Read logs\"}\n```".into()
                } else {
                    "OK".into()
                },
                model_observed: None,
                effort_observed: None,
                quota_snapshot: None,
                error_detail: None,
                uncertain_dispatch: false,
                process_exited: false,
                reused_connection: true,
            }
        }));

        // 1. call_subagent OUTSIDE Kênh Chung -> blocked
        assert!(rt
            .send_group_interaction_message(false, true, None, "Gọi agent6".into(), ".")
            .is_err());

        // 2. Mutual exclusion: call_subagent AND ask_plan together -> blocked
        assert!(rt
            .send_group_interaction_message(
                true,
                true,
                Some("Plan instruction".into()),
                "Lập kế hoạch và gọi agent con".into(),
                "."
            )
            .is_err());

        // 3. Toggle OFF: mentioning Hydrogen and Agent 6 runs ONLY Codex plain chat, ZERO delegation!
        rt.send_group_interaction_message(
            true,
            false,
            None,
            "Hãy bảo Hydrogen và Agent 6 đọc tệp README.md nhé".into(),
            ".",
        )
        .expect("normal plain chat with toggle OFF");

        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while std::time::Instant::now() < deadline {
            if rt.snapshot().slot(SlotId::Codex).operation_state == SlotOperationState::Idle
                && dispatched_slots.lock().unwrap().len() >= 1
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        std::thread::sleep(Duration::from_millis(120));
        assert_eq!(*dispatched_slots.lock().unwrap(), vec![SlotId::Codex]);
        assert!(rt.snapshot().slot(SlotId::Agent6).messages.is_empty());
        assert!(rt.snapshot().slot(SlotId::Hydrogen).messages.is_empty());

        let _ = std::fs::remove_file(&db_path);
    }

    #[test]
    fn part2_on_structured_delegation_to_agent6_one_turn_and_dedup() {
        let (store, db_path) = temp_store("part2_agent6_del");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        rt.set_slot_connected_for_test(SlotId::Codex, "codex-p2-2");
        rt.set_slot_connected_for_test(SlotId::Hydrogen, "hydro-p2-2");
        rt.set_slot_connected_for_test(SlotId::Agent6, "agent6-p2-2");

        let call_log: Arc<Mutex<Vec<SlotId>>> = Arc::new(Mutex::new(Vec::new()));
        let cl_clone = Arc::clone(&call_log);
        rt.set_test_live_turn_fn(Arc::new(move |slot, _op_id, _prompt, _ev_tx| {
            cl_clone.lock().unwrap().push(slot);
            TurnOutcome {
                turn_id: format!("t-{}", slot.id_str()),
                end_kind: TurnEndKind::Completed,
                final_text: if slot == SlotId::Codex {
                    "Đã chuyển yêu cầu sang Agent 6:\n```bridge-delegate\n{\"delegation_id\":\"del-unique-a6-1\",\"target_slot\":\"agent6\",\"prompt\":\"Khảo sát Cargo.toml chỉ đọc\"}\n```".into()
                } else {
                    "Agent 6 đã khảo sát xong (chỉ đọc).".into()
                },
                model_observed: None,
                effort_observed: None,
                quota_snapshot: None,
                error_detail: None,
                uncertain_dispatch: false,
                process_exited: false,
                reused_connection: true,
            }
        }));

        let err = rt
            .send_group_interaction_message(
                true,
                true,
                None,
                "Nhờ Agent 6 khảo sát Cargo.toml".into(),
                ".",
            )
            .expect_err("V3.1 Decision 2.1 MUST reject direct subagent calls");
        assert!(err.contains("đã bị loại bỏ theo V3.1"));

        std::thread::sleep(Duration::from_millis(120));
        assert!(
            call_log.lock().unwrap().is_empty(),
            "Rejected call_subagent MUST dispatch 0 turns"
        );
        let snap = rt.snapshot();
        assert!(snap.orchestration.tasks.is_empty());
        assert!(snap.orchestration.operations.is_empty());
        assert!(snap.slot(SlotId::Agent6).messages.is_empty());
        assert!(snap.slot(SlotId::Hydrogen).messages.is_empty());

        let _ = std::fs::remove_file(&db_path);
    }

    #[test]
    fn part2_ambiguous_unready_and_unapproved_agent6_permissions_blocked() {
        let (store, db_path) = temp_store("part2_guards");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        rt.set_slot_connected_for_test(SlotId::Codex, "codex-p2-3");
        rt.set_slot_connected_for_test(SlotId::Agent6, "agent6-p2-3");
        // Leave Neon disconnected intentionally!

        let child_calls: Arc<Mutex<Vec<SlotId>>> = Arc::new(Mutex::new(Vec::new()));
        let cc_clone = Arc::clone(&child_calls);
        rt.set_test_live_turn_fn(Arc::new(move |slot, _op_id, _prompt, _ev_tx| {
            cc_clone.lock().unwrap().push(slot);
            TurnOutcome {
                turn_id: format!("t-{}", slot.id_str()),
                end_kind: TurnEndKind::Completed,
                final_text: "OK".into(),
                model_observed: None,
                effort_observed: None,
                quota_snapshot: None,
                error_detail: None,
                uncertain_dispatch: false,
                process_exited: false,
                reused_connection: true,
            }
        }));

        // 1. Ambiguous candidates -> blocked, 0 dispatches
        rt.process_codex_delegation_reply_for_test(
            "op-amb",
            "m-amb",
            "```bridge-delegate\n{\"delegation_id\":\"del-amb-1\",\"target_slot\":\"hydrogen\",\"ambiguous_candidates\":[\"hydrogen\",\"neon\"],\"prompt\":\"Check\"}\n```",
            ".",
        );
        // 2. Multiple bridge-delegate blocks -> blocked
        rt.process_codex_delegation_reply_for_test(
            "op-multi",
            "m-multi",
            "```bridge-delegate\n{\"delegation_id\":\"del-m1\",\"target_slot\":\"agent6\",\"prompt\":\"A\"}\n```\n```bridge-delegate\n{\"delegation_id\":\"del-m2\",\"target_slot\":\"hydrogen\",\"prompt\":\"B\"}\n```",
            ".",
        );
        // 3. Disconnected target (Neon) -> blocked
        rt.process_codex_delegation_reply_for_test(
            "op-disc",
            "m-disc",
            "```bridge-delegate\n{\"delegation_id\":\"del-disc-1\",\"target_slot\":\"neon\",\"prompt\":\"Run\"}\n```",
            ".",
        );
        // 4. Unapproved Agent 6 permission/scope request -> blocked + creates pending DA3 approval!
        let ws_perm = std::env::temp_dir().join(format!("bridge_p2_perm_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&ws_perm).unwrap();
        let ws_perm_str = ws_perm.to_string_lossy().to_string();
        rt.process_codex_delegation_reply_for_test(
            "op-perm",
            "m-perm",
            "```bridge-delegate\n{\"delegation_id\":\"del-perm-1\",\"target_slot\":\"agent6\",\"prompt\":\"Sửa file a.rs\",\"requires_user_approval\":true,\"permission_kind\":\"write_workspace_source\",\"target_paths\":[\"a.rs\"]}\n```",
            &ws_perm_str,
        );
        std::thread::sleep(Duration::from_millis(120));

        assert!(
            child_calls.lock().unwrap().is_empty(),
            "All ambiguous/unready/unapproved delegations MUST block dispatch"
        );
        let snap = rt.snapshot();
        assert!(
            snap.governance
                .approvals
                .iter()
                .any(|a| a.target_slot_id == "agent6"
                    && a.action_kind == "write_workspace_source"
                    && a.status == ApprovalStatus::Pending),
            "Unapproved Agent 6 write request MUST create pending User DA3 approval instead of executing; approvals={:?}, notices={:?}",
            snap.governance.approvals,
            snap.slot(SlotId::Codex)
                .messages
                .iter()
                .filter(|m| m.author == "Bridge · Gọi agent con")
                .map(|m| m.body.as_str())
                .collect::<Vec<_>>()
        );
        let notices: Vec<&LiveMessage> = snap
            .slot(SlotId::Codex)
            .messages
            .iter()
            .filter(|m| m.author == "Bridge · Gọi agent con")
            .collect();
        assert_eq!(notices.len(), 4);

        let _ = std::fs::remove_dir_all(&ws_perm);
        let _ = std::fs::remove_file(&db_path);
    }

    #[test]
    fn part2_approval_scope_mismatch_once_and_escape_hatch_blocked() {
        let ws_a = std::env::temp_dir().join(format!("bridge_p2_sec_a_{}", Uuid::new_v4()));
        let ws_b = std::env::temp_dir().join(format!("bridge_p2_sec_b_{}", Uuid::new_v4()));
        std::fs::create_dir_all(&ws_a).unwrap();
        std::fs::create_dir_all(&ws_b).unwrap();
        std::fs::write(ws_a.join("allowed.rs"), "// a").unwrap();
        std::fs::write(ws_a.join("secret.rs"), "// secret").unwrap();
        std::fs::write(ws_b.join("other.rs"), "// other").unwrap();
        let ws_a_str = ws_a.to_string_lossy().to_string();
        let ws_b_str = ws_b.to_string_lossy().to_string();

        let (store, db_path) = temp_store("part2_sec");
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        rt.set_slot_connected_for_test(SlotId::Codex, "codex-p2-sec");
        rt.set_slot_connected_for_test(SlotId::Agent6, "agent6-p2-sec");

        let child_calls: Arc<Mutex<Vec<(SlotId, String)>>> = Arc::new(Mutex::new(Vec::new()));
        let cc = Arc::clone(&child_calls);
        rt.set_test_live_turn_fn(Arc::new(move |slot, _op_id, prompt, _ev_tx| {
            cc.lock().unwrap().push((slot, prompt.to_string()));
            TurnOutcome {
                turn_id: format!("t-{}", slot.id_str()),
                end_kind: TurnEndKind::Completed,
                final_text: "OK".into(),
                model_observed: None,
                effort_observed: None,
                quota_snapshot: None,
                error_detail: None,
                uncertain_dispatch: false,
                process_exited: false,
                reused_connection: true,
            }
        }));

        // 1. Escape hatch: `requires_user_approval: false`, `permission_kind: "ad_hoc_chat"`, but `target_paths` escapes workspace -> MUST BLOCK!
        rt.process_codex_delegation_reply_for_test(
            "op-esc",
            "m-esc",
            "```bridge-delegate\n{\"delegation_id\":\"del-esc-1\",\"target_slot\":\"agent6\",\"prompt\":\"Read secret\",\"requires_user_approval\":false,\"permission_kind\":\"ad_hoc_chat\",\"target_paths\":[\"../ngoai_ws/secret.txt\"]}\n```",
            &ws_a_str,
        );

        // 2. Missing task_id on modify_task_target_scope -> MUST BLOCK immediately without creating approval!
        rt.process_codex_delegation_reply_for_test(
            "op-mt",
            "m-mt",
            "```bridge-delegate\n{\"delegation_id\":\"del-mt-1\",\"target_slot\":\"agent6\",\"prompt\":\"Change scope\",\"permission_kind\":\"modify_task_target_scope\",\"task_id\":\"TASK-NOPE\",\"target_paths\":[\"allowed.rs\"]}\n```",
            &ws_a_str,
        );
        std::thread::sleep(Duration::from_millis(80));
        assert!(child_calls.lock().unwrap().is_empty());

        // 3. Create valid DA3 Once approval for Agent 6 on ws_a / TASK-A / allowed.rs
        let perm_req = CodexPermissionRequest {
            request_id: "req-a6-once".into(),
            requesting_slot: SlotId::Codex,
            target_slot: SlotId::Agent6,
            task_id: "TASK-A".into(),
            approval_id: String::new(),
            reason: "Scoped write allowed.rs".into(),
            kind: CodexPermissionKind::WriteWorkspaceSource {
                workspace_path: ws_a_str.clone(),
                target_paths: vec!["allowed.rs".into()],
                allow_cross_workspace: false,
            },
        };
        let ap = rt
            .request_codex_bridge_permission(&perm_req, &ws_a_str)
            .unwrap();
        {
            let mut g = rt.inner.lock().unwrap();
            let decided = g
                .governance
                .decide_approval(
                    &ap.approval_id,
                    ApprovalActor::ProductAuthorityUi,
                    ApprovalStatus::Approved,
                    None,
                    "DA3 Once approve for TASK-A/allowed.rs",
                )
                .unwrap();
            let _ = rt.store.upsert_governance_approval(&decided);
        }

        // 3a. Reuse approval with wrong target_paths (`secret.rs`), wrong task (`TASK-B`), or wrong workspace (`ws_b`) -> ALL BLOCKED (and Once stays unconsumed)!
        rt.process_codex_delegation_reply_for_test(
            "op-m1",
            "m-m1",
            &format!(
                "```bridge-delegate\n{{\"delegation_id\":\"del-mis-path\",\"target_slot\":\"agent6\",\"prompt\":\"Edit secret\",\"permission_kind\":\"write_workspace_source\",\"task_id\":\"TASK-A\",\"target_paths\":[\"secret.rs\"],\"approval_id\":\"{}\"}}\n```",
                ap.approval_id
            ),
            &ws_a_str,
        );
        rt.process_codex_delegation_reply_for_test(
            "op-m2",
            "m-m2",
            &format!(
                "```bridge-delegate\n{{\"delegation_id\":\"del-mis-task\",\"target_slot\":\"agent6\",\"prompt\":\"Edit TASK-B\",\"permission_kind\":\"write_workspace_source\",\"task_id\":\"TASK-B\",\"target_paths\":[\"allowed.rs\"],\"approval_id\":\"{}\"}}\n```",
                ap.approval_id
            ),
            &ws_a_str,
        );
        rt.process_codex_delegation_reply_for_test(
            "op-m3",
            "m-m3",
            &format!(
                "```bridge-delegate\n{{\"delegation_id\":\"del-mis-ws\",\"target_slot\":\"agent6\",\"prompt\":\"Edit ws_b\",\"permission_kind\":\"write_workspace_source\",\"task_id\":\"TASK-A\",\"workspace_path\":{},\"target_paths\":[\"allowed.rs\"],\"approval_id\":\"{}\"}}\n```",
                serde_json::to_string(&ws_b_str).unwrap(),
                ap.approval_id
            ),
            &ws_a_str,
        );
        std::thread::sleep(Duration::from_millis(80));
        assert!(
            child_calls.lock().unwrap().is_empty(),
            "Mismatched path/task/workspace MUST block delegation"
        );

        // 3b. V4.0 R04: Even with a matching DA3 Once approval, Helium (`Agent6`) is strictly
        // read-only for product source and MUST NEVER execute `Junior Executor` writes (`child_calls == 0`).
        rt.process_codex_delegation_reply_for_test(
            "op-ok1",
            "m-ok1",
            &format!(
                "```bridge-delegate\n{{\"delegation_id\":\"del-ok-1\",\"target_slot\":\"agent6\",\"prompt\":\"Write allowed.rs\",\"permission_kind\":\"write_workspace_source\",\"task_id\":\"TASK-A\",\"target_paths\":[\"allowed.rs\"],\"approval_id\":\"{}\"}}\n```",
                ap.approval_id
            ),
            &ws_a_str,
        );
        std::thread::sleep(Duration::from_millis(80));
        assert_eq!(
            child_calls.lock().unwrap().len(),
            0,
            "V4.0 R04: Helium MUST be hard-denied Junior Executor product writes even with DA3 approval; notices={:?}",
            rt.snapshot()
                .slot(SlotId::Codex)
                .messages
                .iter()
                .filter(|m| m.author == "Bridge · Gọi agent con")
                .map(|m| m.body.as_str())
                .collect::<Vec<_>>()
        );
        assert!(
            rt.snapshot()
                .slot(SlotId::Codex)
                .messages
                .iter()
                .any(|m| m.body.contains("Helium") || m.body.contains("prohibited") || m.body.contains("Junior Executor")),
            "Denial message must explain Helium role separation"
        );

        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_dir_all(&ws_a);
        let _ = std::fs::remove_dir_all(&ws_b);
    }

    #[test]
    fn zero_change_gate_sanitizes_target_paths_prevents_cross_task_leak_and_supports_carbon_da2() {
        use crate::orchestration::plan::{
            extract_plan_from_markdown, is_valid_workspace_target_path_token,
            resolve_effective_step_mode, sanitize_workspace_target_paths,
        };

        // 1. Validator & sanitizer scrub poisoned gate/tool tokens while keeping valid paths
        assert!(!is_valid_workspace_target_path_token("zero_change_gate"));
        assert!(!is_valid_workspace_target_path_token("session/request_permission"));
        assert!(!is_valid_workspace_target_path_token("changed_targets=[src-tauri/Cargo.toml"));
        assert!(is_valid_workspace_target_path_token("src/app.ts"));
        let cleaned = sanitize_workspace_target_paths(&[
            "./src\\app.ts".into(),
            "zero_change_gate".into(),
            "session/request_permission".into(),
            "changed_targets=[foo".into(),
            "src/app.ts".into(),
            "package.json".into(),
        ]);
        assert_eq!(cleaned, vec!["src/app.ts", "package.json"]);

        // 2. Step mode resolution & plan parsing
        assert_eq!(
            resolve_effective_step_mode("diagnostic", "Any", "Any"),
            "diagnostic"
        );
        assert_eq!(
            resolve_effective_step_mode("", "Đóng gói bộ cài Windows", "Chạy dist:win với SHA-256"),
            "package"
        );
        assert_eq!(
            resolve_effective_step_mode("", "Tái hiện lỗi xác thực chỉ đọc", "Lập báo cáo chẩn đoán"),
            "diagnostic"
        );
        assert_eq!(
            resolve_effective_step_mode("", "Sửa lỗi xác thực và cập nhật UI", "Sửa src/auth.ts"),
            "implement"
        );

        let tmp_ws = std::env::temp_dir().join(format!("bridge_zcg_fix_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join("src")).unwrap();
        std::fs::write(tmp_ws.join("src/app.ts"), "export const ok = true;\n").unwrap();
        let ws_str = tmp_ws.to_string_lossy().to_string();

        // Seed poisoned task directly into SQLite before RuntimeManager::new to verify startup auto-heal
        let (store, db_path) = temp_store("zcg_fix_heal");
        let poisoned_task = OrchestratedTask {
            task_id: "TASK-POISON-01".into(),
            title: "Poisoned Task".into(),
            objective: "Verify startup target_paths auto-heal".into(),
            project_id: "HealProj".into(),
            workspace_path: ws_str.clone(),
            target_paths: vec![
                "src/app.ts".into(),
                "zero_change_gate".into(),
                "session/request_permission".into(),
                "changed_targets=[src/app.ts".into(),
            ],
            depends_on: vec![],
            supervisor_slot: SlotId::Codex,
            executor_slot: SlotId::Neon,
            verifier_slot: SlotId::Carbon,
            state: TaskState::Blocked,
            technical_accepted: false,
            user_accepted: false,
            consecutive_revision_failures: 0,
            reassessment_required: false,
            reassessment_completed: false,
            blocker_reason: "Chưa ghi nhận thay đổi".into(),
            verified_digest_json: String::new(),
            created_at: Utc::now().to_rfc3339(),
            updated_at: Utc::now().to_rfc3339(),
        };
        store.upsert_orchestrated_task(&poisoned_task).unwrap();

        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt init");
        let healed = rt
            .snapshot()
            .orchestration
            .tasks
            .into_iter()
            .find(|t| t.task_id == "TASK-POISON-01")
            .expect("healed task present");
        assert_eq!(healed.target_paths, vec!["src/app.ts"]);

        // 3. Diagnostic plan creates SurveyOrResearch instead of ImplementChange; package sets assembly_mode
        let diag_md = "```bridge-plan\n{\"title\":\"Kiểm tra live\",\"objective\":\"Chẩn đoán endpoint live\",\"target_paths\":[\"src/app.ts\"],\"step_mode\":\"diagnostic\",\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\"}\n```";
        let (_, diag_prop) = extract_plan_from_markdown(diag_md, &ws_str);
        let diag_prop = diag_prop.expect("diag plan parsed");
        assert_eq!(diag_prop.step_mode, "diagnostic");
        let (diag_task, diag_ops, _) = rt
            .create_task_from_plan_proposal(&diag_prop, "HealProj", &ws_str, false, false)
            .expect("create diag task");
        assert_eq!(diag_ops[0].kind, OperationKind::SurveyOrResearch);
        assert_eq!(diag_ops[0].assembly_mode, "step_mode:diagnostic");

        // 4. Verify DA2 packet does NOT leak unrelated operation messages, works with Carbon coordinator,
        //    and `ask_user` removes bogus `zero_change_gate` blocked tool record + updates task.blocker_reason
        let captured_prompt = Arc::new(Mutex::new(String::new()));
        let cap_clone = Arc::clone(&captured_prompt);
        let (pkg_task, pkg_ops) = rt
            .create_orchestrated_task(
                "Kiểm tra và sửa lỗi VidiAdmin".into(),
                "Kiểm tra live deployment và cập nhật nếu cần".into(),
                "HealProj".into(),
                ws_str.clone(),
                vec!["src/app.ts".into()],
                vec![],
                SlotId::Neon,
                SlotId::Carbon,
                false,
            )
            .expect("create task");
        let op_id = pkg_ops
            .iter()
            .find(|o| o.kind == OperationKind::ImplementChange)
            .map(|o| o.operation_id.clone())
            .unwrap();
        {
            let mut g = rt.inner.lock().unwrap();
            g.snapshot.app_settings.coordinator_agent = "carbon".into();
            g.snapshot.app_settings.language = "vi".into();
            // Inject unrelated old message from another task on Neon
            g.snapshot.slot_mut(SlotId::Neon).messages.push(LiveMessage {
                id: 999,
                message_uid: "old-other".into(),
                native_turn_id: String::new(),
                native_item_id: String::new(),
                slot_id: "neon".into(),
                sender_kind: "agent".into(),
                author: "Neon".into(),
                model_badge: String::new(),
                meta: "OP-OLD-CLONE-VOICE · Completed".into(),
                body: "BÁO CÁO CLONE VOICE CŨ KHÔNG LIÊN QUAN".into(),
                provenance: "bridge_local".into(),
                status: "completed".into(),
                status_text: String::new(),
                streaming: false,
                seq_order: 1,
                created_at_ms: 0,
            });
            for op in &pkg_ops {
                if op.operation_id != op_id
                    && matches!(
                        op.kind,
                        OperationKind::FrameTaskPrompt | OperationKind::SurveyOrResearch
                    )
                {
                    if let Some(m) = g.orchestration.operation_mut(&op.operation_id) {
                        m.state = OperationState::Completed;
                    }
                }
            }
            g.orchestration.control.active_task_id = pkg_task.task_id.clone();
            g.orchestration.operation_mut(&op_id).unwrap().state = OperationState::Blocked;
            g.orchestration.operation_mut(&op_id).unwrap().blocker_reason =
                "Chưa ghi nhận thay đổi nào trên tệp mục tiêu (src/app.ts) sau lượt Thực thi".into();
            g.orchestration.task_mut(&pkg_task.task_id).unwrap().state = TaskState::Blocked;
            g.record_blocked_tool_request(
                &op_id,
                BlockedToolRequestRecord {
                    request_id: String::new(),
                    tool_label: "zero_change_gate".into(),
                    action_class: "zero_change_gate".into(),
                    command_line: String::new(),
                    cwd: ws_str.clone(),
                    extracted_paths: vec!["src/app.ts".into()],
                    reason: "Chưa ghi nhận thay đổi".into(),
                    hard_da4: false,
                },
            );
            // Simulate 1 prior tool-grant auto-DA2 attempt already consumed
            g.auto_da2_postblock_attempts.insert(op_id.clone(), 1);
            g.sync_orchestration_snapshot();
        }
        let tid_for_mock = pkg_task.task_id.clone();
        *rt.test_codex_da2_fn.lock().unwrap() = Some(Arc::new(move |prompt: &str| {
            *cap_clone.lock().unwrap() = prompt.to_string();
            let parsed = extract_json_object_from_markdown(prompt).expect("packet json");
            let req_id = parsed
                .get("request_id")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("postblk-missing");
            Ok(format!(
                "```json\n{{\"bridge_post_block_verdict_v1\":true,\"request_id\":\"{}\",\"task_id\":\"{}\",\"decision\":\"ask_user\",\"extra_write_paths\":[],\"allow_commands\":[],\"reason_vi\":\"Live Vercel đang chạy bản cũ; cần DA3 duyệt deploy hoặc kiểm tra Supabase.\"}}\n```",
                req_id, tid_for_mock
            ))
        }));
        let res_msg = rt
            .resolve_blocked_step_via_codex_and_rerun(&ws_str)
            .expect("DA2 ask_user ok");
        assert!(res_msg.contains("Vercel"));
        let prompt_seen = captured_prompt.lock().unwrap().clone();
        assert!(
            !prompt_seen.contains("CLONE VOICE"),
            "DA2 packet must NEVER leak another operation's message"
        );
        let snap_after = rt.snapshot();
        assert!(
            snap_after.blocked_tool_requests.get(&op_id).is_none(),
            "Synthetic zero_change_gate blocked tool request must be cleared after DA2 ask_user"
        );
        let task_after = snap_after
            .orchestration
            .tasks
            .iter()
            .find(|t| t.task_id == pkg_task.task_id)
            .unwrap();
        assert!(task_after.blocker_reason.contains("Vercel"));
        let _ = diag_task;

        // 5. Existing partial target paths pass verify_no_change_targets_safe_and_present
        let present = verify_no_change_targets_safe_and_present(
            &ws_str,
            &[
                "src/app.ts".into(),
                "zero_change_gate".into(),
                "src/optional_new_file.ts".into(),
            ],
        )
        .expect("partial valid targets ok");
        assert_eq!(present, vec!["src/app.ts"]);

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(&db_path);
    }

    #[test]
    fn v4_final_sol_luna_isolation_and_carbon_orch_readonly() {
        // 1. Coordinator (`SlotId::Codex`) strictly rejects `gpt-6-luna` commit model.
        assert!(!SlotId::Codex.allows_model(crate::orchestration::v4_department::LUNA_COMMIT_MODEL_ID));
        assert!(SlotId::Codex.allows_model(crate::orchestration::v4_department::SOL_MODEL_ID));

        // 2. Legacy persisted `gpt-6-luna` on Codex slot is upgraded/locked to `gpt-6.2-sol` (`low`).
        let legacy_codex = PersistedSlotRecord {
            slot_id: "codex".into(),
            provider: "codex".into(),
            selected_session_id: "01a2c134-legacy".into(),
            selected_session_title: "Legacy".into(),
            requested_model: "gpt-6-luna".into(),
            requested_effort: String::new(),
            observed_model: "gpt-6-luna".into(),
            observed_effort: "high".into(),
            workspace_path: ".".into(),
            assigned_role: "chief_supervisor".into(),
            operation_state: "idle".into(),
            session_generation: 1,
            current_assignment: String::new(),
            last_operation_id: String::new(),
            updated_at: Utc::now().to_rfc3339(),
        };
        let view = AgentSlotRuntimeView::from_persisted(SlotId::Codex, Some(&legacy_codex));
        assert_eq!(view.requested_model, crate::orchestration::v4_department::SOL_MODEL_ID);
        assert_eq!(view.requested_effort, crate::orchestration::v4_department::SOL_DEFAULT_EFFORT);

        // 3. `CarbonOrchestrator` is strictly read-only everywhere (legacy write role sanitized!).
        assert!(!AgentRole::SeniorExecutor.is_allowed_for_slot(SlotId::CarbonOrchestrator));
        assert!(!AgentRole::JuniorExecutor.is_allowed_for_slot(SlotId::CarbonOrchestrator));
        assert!(AgentRole::IndependentReviewer.is_allowed_for_slot(SlotId::CarbonOrchestrator));
        assert!(AgentRole::Tester.is_allowed_for_slot(SlotId::CarbonOrchestrator));
        assert!(AgentRole::Debugger.is_allowed_for_slot(SlotId::CarbonOrchestrator));
        let legacy_carbon_orch = PersistedSlotRecord {
            slot_id: "carbon_orchestrator".into(),
            provider: "agy".into(),
            selected_session_id: "c-orch-1".into(),
            selected_session_title: "CarbonOrch".into(),
            requested_model: "gemini-pro-orchestrator".into(),
            requested_effort: String::new(),
            observed_model: String::new(),
            observed_effort: String::new(),
            workspace_path: ".".into(),
            assigned_role: "senior_executor".into(),
            operation_state: "idle".into(),
            session_generation: 1,
            current_assignment: String::new(),
            last_operation_id: String::new(),
            updated_at: Utc::now().to_rfc3339(),
        };
        let cview = AgentSlotRuntimeView::from_persisted(SlotId::CarbonOrchestrator, Some(&legacy_carbon_orch));
        assert!(cview.assigned_role.is_read_only_role());
    }

    #[test]
    fn v4_final_dynamic_helium_post_edit_1to1_and_live_req_change() {
        let tmp_ws = std::env::temp_dir().join(format!("bridge_v4_final_dyn_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join("src")).unwrap();
        std::fs::write(tmp_ws.join("src/a.js"), "export const a = 1;\n").unwrap();
        std::fs::write(tmp_ws.join("src/b.js"), "export const b = 1;\n").unwrap();
        let ws_str = tmp_ws.to_string_lossy().to_string();
        let db_path = tmp_ws.join("test.sqlite");
        let rt = RuntimeManager::new(
            StateStore::open_at(db_path.clone()).expect("open store"),
            Arc::new(|_| {}),
        )
        .expect("runtime new");

        let tid = "TASK-V4F-DYN-01".to_string();
        let op_impl = "OP-V4F-IMPL-01".to_string();
        let now = Utc::now().to_rfc3339();
        let pre_snap = capture_workspace_snapshot(&ws_str, &["src/a.js".into(), "src/b.js".into()]);
        let pre_json = serde_json::to_string(&pre_snap).unwrap();

        {
            let mut g = rt.inner.lock().unwrap();
            let task = OrchestratedTask {
                task_id: tid.clone(),
                project_id: "proj-v4f".into(),
                workspace_path: ws_str.clone(),
                title: "Implement promo pricing".into(),
                objective: "Initial requirement A".into(),
                state: TaskState::InProgress,
                supervisor_slot: SlotId::Codex,
                executor_slot: SlotId::Neon,
                verifier_slot: SlotId::Carbon,
                target_paths: vec!["src/a.js".into(), "src/b.js".into()],
                depends_on: vec![],
                technical_accepted: false,
                user_accepted: false,
                reassessment_required: false,
                reassessment_completed: false,
                consecutive_revision_failures: 0,
                blocker_reason: String::new(),
                verified_digest_json: String::new(),
                created_at: now.clone(),
                updated_at: now.clone(),
            };
            g.orchestration.tasks.push(task.clone());
            let _ = rt.store.upsert_orchestrated_task(&task);
            let op = RuntimeOperation {
                operation_id: op_impl.clone(),
                task_id: tid.clone(),
                assignment_id: String::new(),
                kind: OperationKind::ImplementChange,
                slot_id: SlotId::Neon,
                role: AgentRole::SeniorExecutor,
                state: OperationState::Running,
                waiting_reason: None,
                depends_on_ops: vec![],
                sequence_order: 1,
                transport_retries_used: 0,
                transport_retry_limit: 3,
                quota_reset_at: String::new(),
                blocker_reason: String::new(),
                evidence_summary: String::new(),
                pre_snapshot_json: pre_json,
                post_snapshot_json: String::new(),
                stop_confirmed: false,
                complexity_level: "medium".into(),
                target_model: "gemini-4-neon".into(),
                target_effort: "medium".into(),
                routing_rationale: String::new(),
                assembly_mode: String::new(),
                dispatched_prompt: String::new(),
                candidate_fingerprint_json: String::new(),
                step_objective: "Implement pricing".into(),
                created_at: now.clone(),
                updated_at: now.clone(),
            };
            g.orchestration.operations.push(op.clone());
            let _ = rt.store.upsert_orchestration_operation(&op);
            v4_router::create_delegation_and_initial_context_locked(
                &mut g,
                &rt.store,
                "proj-v4f",
                &ws_str,
                &tid,
                "Initial requirement A",
                "Initial requirement A",
                vec!["Passes tests".into()],
                false,
                vec![],
            );
            g.sync_v4_snapshot();
        }

        // Simulate executor modifying BOTH files on disk THEN requesting TWO Helium surveys (A and B)!
        std::fs::write(tmp_ws.join("src/a.js"), "export const a = 2;\n").unwrap();
        std::fs::write(tmp_ws.join("src/b.js"), "export const b = 2;\n").unwrap();
        let evidence = concat!(
            "Updated src/a.js and src/b.js partially, need API spec clarifications.\n",
            "[BRIDGE_V4_DIRECTIVE] {\"kind\":\"research_request\",\"summary\":\"Check discount cap\",\"body\":\"Does Z8X4K2 cap at 100?\",\"paths\":[\"docs/api_spec.md\"]}\n",
            "[BRIDGE_V4_DIRECTIVE] {\"kind\":\"research_request\",\"summary\":\"Check rounding rule\",\"body\":\"Round half up or floor?\",\"paths\":[\"docs/api_spec.md\"]}\n",
            "[BRIDGE_V4_DIRECTIVE] {\"kind\":\"research_request\",\"summary\":\"Check discount cap\",\"body\":\"Does Z8X4K2 cap at 100?\",\"paths\":[\"docs/api_spec.md\"]}\n"
        );
        let st = rt
            .finalize_orchestrated_operation_with_zero_change_gate(
                &op_impl,
                "att-1",
                TurnEndKind::Completed,
                evidence.to_string(),
                None,
                None,
                true,
                None,
            )
            .expect("finalize post-edit research request");
        // Must re-queue executor behind Helium ops (NOT Blocked by zero_change_gate, NOT Completed)!
        assert_eq!(st, OperationState::Queued);

        let (h_ops, req_msgs, cp_dirty) = {
            let g = rt.inner.lock().unwrap();
            let hops: Vec<RuntimeOperation> = g
                .orchestration
                .operations
                .iter()
                .filter(|o| o.operation_id.starts_with("OP-V4F-IMPL-01-HREQ-"))
                .cloned()
                .collect();
            let reqs: Vec<_> = g
                .v4
                .agent_messages
                .iter()
                .filter(|m| {
                    m.task_id == tid
                        && m.kind == crate::orchestration::v4_department::AgentMessageKind::ResearchRequest
                })
                .cloned()
                .collect();
            let dirty = g
                .v4
                .checkpoints
                .get(&tid)
                .map(|c| c.dirty_files.clone())
                .unwrap_or_default();
            (hops, reqs, dirty)
        };
        // Deduplication ensures exactly 2 unique Helium ops (3rd directive duplicated #1)!
        assert_eq!(h_ops.len(), 2, "expected 2 deduped Helium ops, got {:?}", h_ops.iter().map(|o| &o.operation_id).collect::<Vec<_>>());
        assert_eq!(cp_dirty.len(), 2, "checkpoint must preserve both dirty modified files");
        assert!(req_msgs.len() >= 2);

        // Complete ONLY request B (out-of-order!) -> request A MUST stay open (`Queued`)!
        let op_b = &h_ops[1];
        let req_b_id = op_b.assembly_mode.strip_prefix("helium_req:").unwrap().to_string();
        let req_a_id = h_ops[0].assembly_mode.strip_prefix("helium_req:").unwrap().to_string();
        let _ = rt
            .finalize_orchestrated_operation_with_zero_change_gate(
                &op_b.operation_id,
                "att-hb",
                TurnEndKind::Completed,
                "Rounding rule: Math.round(val * 100) / 100".into(),
                None,
                None,
                true,
                None,
            )
            .expect("finalize helium B");
        {
            let g = rt.inner.lock().unwrap();
            let ma = g.v4.agent_messages.iter().find(|m| m.message_id == req_a_id).unwrap();
            let mb = g.v4.agent_messages.iter().find(|m| m.message_id == req_b_id).unwrap();
            assert_eq!(mb.delivery_state, crate::orchestration::v4_department::MessageDeliveryState::Handled);
            assert_ne!(ma.delivery_state, crate::orchestration::v4_department::MessageDeliveryState::Handled, "Completing B must NOT mark A Handled!");
            let res_b = g.v4.agent_messages.iter().find(|m| {
                m.kind == crate::orchestration::v4_department::AgentMessageKind::ResearchResult
                    && m.reply_to == req_b_id
                    && m.correlation_id == req_b_id
            });
            assert!(res_b.is_some(), "ResearchResult must carry exact reply_to & correlation_id");
        }

        // Now apply a live requirement change (`LIVE-07`) -> request A becomes `Stale` & queued op A is `Cancelled`!
        let (req_v, ctx_r, stale_n, cancelled_n) = rt
            .v4_apply_live_requirement_change(&tid, "Updated requirement B: subtotal >= 100", vec!["New criterion B".into()])
            .expect("live req change");
        assert_eq!(req_v, 2);
        assert!(ctx_r >= 2);
        assert!(stale_n >= 1);
        assert_eq!(cancelled_n, 1);
        {
            let g = rt.inner.lock().unwrap();
            let ma = g.v4.agent_messages.iter().find(|m| m.message_id == req_a_id).unwrap();
            assert_eq!(ma.delivery_state, crate::orchestration::v4_department::MessageDeliveryState::Stale);
            let oa = g.orchestration.operation(&h_ops[0].operation_id).unwrap();
            assert_eq!(oa.state, OperationState::Cancelled);
            // P1-1 regression: parent op must NOT keep cancelled stale helium_req op in `depends_on_ops`!
            let parent_op = g.orchestration.operation(&op_impl).unwrap();
            assert!(
                !parent_op.depends_on_ops.contains(&h_ops[0].operation_id),
                "Cancelled stale helium_req op must be stripped from parent depends_on_ops to prevent deadlock!"
            );
            let t = g.orchestration.task(&tid).unwrap();
            assert_eq!(t.objective, "Updated requirement B: subtotal >= 100");
        }

        // P1-2 regression: `v4_apply_live_requirement_change` must NEVER clear an existing `Blocked` gate!
        {
            let mut g = rt.inner.lock().unwrap();
            if let Some(op_m) = g.orchestration.operation_mut(&op_impl) {
                op_m.state = OperationState::Blocked;
                op_m.blocker_reason = "Unresolved DA3 permission hold".into();
            }
            if let Some(t_m) = g.orchestration.task_mut(&tid) {
                t_m.state = TaskState::Blocked;
                t_m.blocker_reason = "Unresolved DA3 permission hold".into();
            }
        }
        let _ = rt
            .v4_apply_live_requirement_change(&tid, "Updated requirement C: keep blocked hold", vec!["C".into()])
            .expect("req change while blocked");
        {
            let g = rt.inner.lock().unwrap();
            assert_eq!(g.orchestration.operation(&op_impl).unwrap().state, OperationState::Blocked, "Blocked op must NOT auto-clear on requirement edit");
            assert_eq!(g.orchestration.task(&tid).unwrap().state, TaskState::Blocked, "Blocked task must NOT auto-clear on requirement edit");
            assert_eq!(g.orchestration.task(&tid).unwrap().blocker_reason, "Unresolved DA3 permission hold");
        }

        // Verify LIVE-07 in-flight `[REQ_CHANGE_REQUEUE]` cancellation re-queues (NOT `Cancelled`)
        // and keeps `task.state == TaskState::InProgress`!
        {
            let mut g = rt.inner.lock().unwrap();
            if let Some(op_m) = g.orchestration.operation_mut(&op_impl) {
                op_m.state = OperationState::Running;
                op_m.blocker_reason = "[REQ_CHANGE_REQUEUE] Đang dừng an toàn để cập nhật theo REQ v2.".into();
            }
            if let Some(t_m) = g.orchestration.task_mut(&tid) {
                t_m.state = TaskState::InProgress;
            }
        }
        let st_requeue = rt
            .finalize_orchestrated_operation_with_zero_change_gate(
                &op_impl,
                "att-cancel-req",
                TurnEndKind::Cancelled,
                String::new(),
                None,
                None,
                true,
                None,
            )
            .expect("finalize req-change cancelled turn");
        assert_eq!(st_requeue, OperationState::Queued, "REQ_CHANGE_REQUEUE must transition Cancelled -> Queued");
        {
            let g = rt.inner.lock().unwrap();
            let op_m = g.orchestration.operation(&op_impl).unwrap();
            assert!(!op_m.blocker_reason.starts_with("[REQ_CHANGE_REQUEUE]"), "sentinel prefix must be stripped after requeue");
            let t_m = g.orchestration.task(&tid).unwrap();
            assert_eq!(t_m.state, TaskState::InProgress);
        }

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(&tmp_ws);
        let _ = std::fs::remove_file(&db_path);
    }
}
